//! Local keyboard and member-owned profile catalog; never fed by remote output.
use crate::{Terminal, profile};
use faction_files::invalid;
use faction_terminal::{Decoder, Key};
use std::{
    collections::BTreeSet,
    io::{self, Read},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
const BYTES: usize = 16384;
const LIMIT: usize = 16;
const PAGE: usize = 4;
pub(super) struct Board {
    pub label: String,
    pub id: String,
    pub profile: PathBuf,
}
#[cfg(feature = "network-mail")]
pub(super) struct HomeMail {
    pub store: PathBuf,
    pub config: PathBuf,
}
pub(super) struct Catalog {
    pub boards: Vec<Board>,
    pub mail_store: Option<PathBuf>,
    pub passport_store: Option<PathBuf>,
    #[cfg(feature = "network-mail")]
    pub home_mail: Option<HomeMail>,
}
impl Catalog {
    pub fn load(path: &Path) -> io::Result<Self> {
        let mut text = String::new();
        profile::regular(path, BYTES as u64, true)?
            .take(BYTES as u64 + 1)
            .read_to_string(&mut text)?;
        Self::parse(&text)
    }
    fn home_mail_configured(&self) -> bool {
        #[cfg(feature = "network-mail")]
        {
            self.home_mail.is_some()
        }
        #[cfg(not(feature = "network-mail"))]
        {
            false
        }
    }
    fn parse(text: &str) -> io::Result<Self> {
        if text.len() > BYTES || text.bytes().filter(|b| *b == b'[').count() > 128 {
            return Err(invalid());
        }
        let mut t = text.parse::<toml::Table>().map_err(|_| invalid())?;
        if t.remove("version").and_then(|v| v.as_integer()) != Some(1) {
            return Err(invalid());
        }
        #[cfg(not(feature = "network-mail"))]
        if t.contains_key("home_mail") {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "home_mail requires a network-mail build",
            ));
        }
        #[cfg(feature = "network-mail")]
        let home_mail = match t.remove("home_mail") {
            None => None,
            Some(toml::Value::Table(mut entry)) => {
                let mut path = |key: &str| {
                    profile::path(
                        entry
                            .remove(key)
                            .and_then(|v| v.as_str().map(str::to_owned))
                            .ok_or_else(invalid)?,
                    )
                };
                let store = path("store")?;
                let config = path("config")?;
                if !entry.is_empty() {
                    return Err(invalid());
                }
                Some(HomeMail { store, config })
            }
            _ => return Err(invalid()),
        };
        let mail_store = match t.remove("mail_store") {
            None => None,
            Some(toml::Value::String(path)) => Some(profile::path(path)?),
            _ => return Err(invalid()),
        };
        let passport_store = match t.remove("passport_store") {
            None => None,
            Some(toml::Value::String(path)) => Some(profile::path(path)?),
            _ => return Err(invalid()),
        };
        let Some(toml::Value::Array(entries)) = t.remove("boards") else {
            return Err(invalid());
        };
        if !t.is_empty() || entries.is_empty() || entries.len() > LIMIT {
            return Err(invalid());
        }
        let (mut ids, mut labels, mut paths) = (BTreeSet::new(), BTreeSet::new(), BTreeSet::new());
        let mut boards = Vec::new();
        for entry in entries {
            let toml::Value::Table(mut e) = entry else {
                return Err(invalid());
            };
            let mut string = |key: &str| {
                e.remove(key)
                    .and_then(|v| v.as_str().map(str::to_owned))
                    .ok_or_else(invalid)
            };
            let id = string("id")?;
            let label = string("label")?;
            let profile = profile::path(string("profile")?)?;
            if !e.is_empty()
                || id.is_empty()
                || id.len() > 32
                || !id
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
                || label.is_empty()
                || label.len() > 26
                || !label.bytes().all(|b| b.is_ascii_graphic() || b == b' ')
                || !ids.insert(id.clone())
                || !labels.insert(label.clone())
                || !paths.insert(profile.clone())
            {
                return Err(invalid());
            }
            boards.push(Board { id, label, profile });
        }
        Ok(Self {
            boards,
            mail_store,
            passport_store,
            #[cfg(feature = "network-mail")]
            home_mail,
        })
    }
}
#[derive(Default)]
struct View {
    selected: usize,
}
enum Choice {
    Stay,
    Open(usize),
    Quit,
    Mail,
    HomeMail,
    Travel,
    Inspect,
    Passport,
}
pub(super) enum Destination {
    Board(usize),
    Mail(usize),
    HomeMail(usize),
    Travel(usize),
    Inspect(usize),
    Passport(usize),
    Quit,
}
impl View {
    fn feed(&mut self, key: Key, count: usize, mail: bool, passport: bool, home: bool) -> Choice {
        match key {
            Key::Cancel | Key::Hotkey(b'Q') => Choice::Quit,
            Key::Enter => Choice::Open(self.selected),
            Key::Hotkey(b'M') if mail => Choice::Mail,
            Key::Hotkey(b'E') if home && cfg!(feature = "network-mail") => Choice::HomeMail,
            Key::Hotkey(b'T') => Choice::Travel,
            Key::Hotkey(b'I') => Choice::Inspect,
            Key::Hotkey(b'J') if passport => Choice::Passport,
            Key::Hotkey(k @ b'A'..=b'D') => {
                let i = self.selected / PAGE * PAGE + usize::from(k - b'A');
                if i < count {
                    Choice::Open(i)
                } else {
                    Choice::Stay
                }
            }
            Key::Up => {
                self.selected = (self.selected + count - 1) % count;
                Choice::Stay
            }
            Key::Down | Key::Next => {
                self.selected = (self.selected + 1) % count;
                Choice::Stay
            }
            Key::Right | Key::Hotkey(b'N') => {
                self.selected = if self.selected / PAGE + 1 < count.div_ceil(PAGE) {
                    (self.selected / PAGE + 1) * PAGE
                } else {
                    0
                };
                Choice::Stay
            }
            Key::Left | Key::Hotkey(b'P') => {
                self.selected = if self.selected >= PAGE {
                    (self.selected / PAGE - 1) * PAGE
                } else {
                    (count - 1) / PAGE * PAGE
                };
                Choice::Stay
            }
            _ => Choice::Stay,
        }
    }
    fn render(&self, catalog: &Catalog) -> String {
        let start = self.selected / PAGE * PAGE;
        let mut out = format!(
            "\x1b[2J\x1b[H\x1b[1;36mFaction // Boards on your device\x1b[0m\r\nMember-owned profiles; no auto-connect.\r\nPage {} / {}\r\n\r\n",
            start / PAGE + 1,
            catalog.boards.len().div_ceil(PAGE)
        );
        for (i, b) in catalog.boards.iter().enumerate().skip(start).take(PAGE) {
            out.push_str(&format!(
                "{} [{}] {}\r\n    {}\r\n",
                if i == self.selected { ">" } else { " " },
                char::from(b'A' + (i - start) as u8),
                b.label,
                b.id
            ));
        }
        out.push_str("\r\nArrows/Tab: select  N/P: page\r\nA-D/Enter: choose  Q: quit\r\n");
        out.push_str(if catalog.passport_store.is_some() {
            "T:travel I:check J:passport\r\n"
        } else {
            "T: travel  I: connection desk\r\n"
        });
        out.push_str(if catalog.home_mail_configured() {
            if catalog.mail_store.is_some() {
                "M:v1 vault E:home mail (local; no SSH)\r\n"
            } else {
                "E:home mail (local; manual network)\r\n"
            }
        } else if catalog.mail_store.is_some() {
            "M: local offline vault (no SSH)\r\n"
        } else {
            "Each board needs its own approval.\r\n"
        });
        out
    }
}
pub(super) fn choose(t: &mut Terminal, catalog: &Catalog, last: usize) -> io::Result<Destination> {
    let mut view = View {
        selected: last.min(catalog.boards.len() - 1),
    };
    let mut decoder = Decoder::new();
    // Drop old session typeahead; no remote frame or queued key selects a board.
    rustix::termios::tcflush(&t.input, rustix::termios::QueueSelector::IFlush)?;
    loop {
        t.print(&view.render(catalog))?;
        loop {
            decoder.expire(Instant::now());
            if !t.ready(100)? {
                continue;
            }
            let Some(key) = decoder.feed(t.byte()?, Instant::now()) else {
                continue;
            };
            match view.feed(
                key,
                catalog.boards.len(),
                catalog.mail_store.is_some(),
                catalog.passport_store.is_some(),
                catalog.home_mail_configured(),
            ) {
                Choice::Quit => return Ok(Destination::Quit),
                Choice::Open(i) => return Ok(Destination::Board(i)),
                Choice::Mail => return Ok(Destination::Mail(view.selected)),
                Choice::HomeMail => return Ok(Destination::HomeMail(view.selected)),
                Choice::Travel => return Ok(Destination::Travel(view.selected)),
                Choice::Inspect => return Ok(Destination::Inspect(view.selected)),
                Choice::Passport => return Ok(Destination::Passport(view.selected)),
                Choice::Stay => break,
            }
        }
    }
}
/// Only terminal keyboard bytes pass here. Server stream/filter has no reference.
#[derive(Default)]
pub(super) struct Keys {
    pending: Option<Instant>,
}
impl Keys {
    pub fn expired(&mut self, now: Instant) -> Option<u8> {
        if self
            .pending
            .is_some_and(|at| now.saturating_duration_since(at) >= Duration::from_secs(1))
        {
            self.pending = None;
            Some(29)
        } else {
            None
        }
    }
    /// Forward bytes plus a local-boards request. Trailing typeahead is discarded.
    pub fn feed(&mut self, bytes: &[u8], now: Instant) -> (Vec<u8>, bool) {
        let (forward, boards, _) = self.feed_with_stop(bytes, now, false);
        (forward, boards)
    }
    pub fn feed_with_stop(
        &mut self,
        bytes: &[u8],
        now: Instant,
        alive: bool,
    ) -> (Vec<u8>, bool, bool) {
        let mut forward = Vec::new();
        let mut stop = false;
        if let Some(b) = self.expired(now) {
            forward.push(b);
        }
        for &b in bytes {
            if self.pending.take().is_some() {
                match b {
                    b'b' | b'B' => return (forward, true, stop),
                    b'n' | b'N' if alive => stop = true,
                    29 => forward.push(29),
                    _ => forward.extend([29, b]),
                }
            } else if b == 29 {
                self.pending = Some(now);
            } else {
                forward.push(b);
            }
        }
        (forward, false, stop)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fresh_stop_chord_is_silent_only_while_worker_alive_and_preserves_other_keys() {
        let now = Instant::now();
        let mut keys = Keys::default();
        assert_eq!(
            keys.feed_with_stop(b"game\x1dNtail", now, false),
            (b"game\x1dNtail".to_vec(), false, false)
        );
        assert_eq!(
            keys.feed_with_stop(b"game\x1dntail", now, true),
            (b"gametail".to_vec(), false, true)
        );
        assert_eq!(
            keys.feed_with_stop(b"\x1d\x1d\x1dX", now, true),
            (b"\x1d\x1dX".to_vec(), false, false)
        );
        assert_eq!(
            keys.feed_with_stop(b"x\x1dBdiscard", now, true),
            (b"x".to_vec(), true, false)
        );
        assert_eq!(
            keys.feed_with_stop(b"\x1d", now, true),
            (vec![], false, false)
        );
        assert_eq!(keys.expired(now + Duration::from_secs(1)), Some(29));
        assert_eq!(
            keys.feed_with_stop(b"N", now + Duration::from_secs(1), true),
            (b"N".to_vec(), false, false)
        );
    }
    const ONE: &str =
        "version=1\n[[boards]]\nid='radio'\nlabel='Night Radio'\nprofile='/private/radio.toml'\n";
    const HOME: &str = "home_mail={store='/private/checkpoint',config='/private/home.toml'}\n";
    #[test]
    fn home_mail_catalog_requires_supported_complete_private_references() {
        let configured = ONE.replace("version=1\n", &format!("version=1\n{HOME}"));
        #[cfg(feature = "network-mail")]
        assert!(Catalog::parse(&configured).is_ok());
        #[cfg(not(feature = "network-mail"))]
        assert_eq!(
            Catalog::parse(&configured).err().unwrap().kind(),
            io::ErrorKind::Unsupported
        );
        for entry in [
            "home_mail={store='/private/checkpoint'}\n",
            "home_mail={config='/private/home.toml'}\n",
            "home_mail={store='/private/checkpoint',config='/private/home.toml',password='forbidden'}\n",
            "home_mail={store='relative',config='/private/home.toml'}\n",
            "home_mail={store='/private/checkpoint',config='/a/../home.toml'}\n",
            "home_mail={store=12,config='/private/home.toml'}\n",
            "home_mail=[]\n",
        ] {
            assert!(
                Catalog::parse(&ONE.replace("version=1\n", &format!("version=1\n{entry}")))
                    .is_err()
            );
        }
    }
    #[cfg(feature = "network-mail")]
    #[test]
    fn home_mail_is_visible_local_explicit_and_fits_with_existing_entries() {
        let source = ONE.replace(
            "version=1\n",
            &format!(
                "version=1\n{HOME}mail_store='/private/v1'\npassport_store='/private/passport'\n"
            ),
        );
        let c = Catalog::parse(&source).unwrap();
        let frame = View::default().render(&c);
        assert!(frame.contains("E:home mail"));
        assert!(frame.contains("M:"));
        assert!(frame.lines().count() <= 18);
        assert!(
            frame
                .lines()
                .all(|line| line.len() <= 40 || line.starts_with("\x1b"))
        );
        assert!(
            !View::default()
                .render(&Catalog::parse(ONE).unwrap())
                .contains("E:")
        );
    }
    #[test]
    fn home_mail_key_is_explicit_and_preserves_existing_picker_keys() {
        let mut v = View::default();
        assert!(matches!(
            v.feed(Key::Hotkey(b'E'), 16, true, true, false),
            Choice::Stay
        ));
        #[cfg(feature = "network-mail")]
        assert!(matches!(
            v.feed(Key::Hotkey(b'E'), 16, true, true, true),
            Choice::HomeMail
        ));
        #[cfg(not(feature = "network-mail"))]
        assert!(matches!(
            v.feed(Key::Hotkey(b'E'), 16, true, true, true),
            Choice::Stay
        ));
        assert!(matches!(
            v.feed(Key::Hotkey(b'M'), 16, true, true, true),
            Choice::Mail
        ));
        for (key, index) in [(b'A', 0), (b'B', 1), (b'C', 2), (b'D', 3)] {
            assert!(
                matches!(v.feed(Key::Hotkey(key), 16, true, true, true), Choice::Open(i) if i == index)
            );
        }
        assert!(matches!(
            v.feed(Key::Down, 16, true, true, true),
            Choice::Stay
        ));
        assert_eq!(v.selected, 1);
        assert!(matches!(
            v.feed(Key::Up, 16, true, true, true),
            Choice::Stay
        ));
        assert_eq!(v.selected, 0);
        assert!(matches!(
            v.feed(Key::Hotkey(b'N'), 16, true, true, true),
            Choice::Stay
        ));
        assert_eq!(v.selected, 4);
        assert!(matches!(
            v.feed(Key::Hotkey(b'P'), 16, true, true, true),
            Choice::Stay
        ));
        assert_eq!(v.selected, 0);
        assert!(matches!(
            v.feed(Key::Hotkey(b'T'), 16, true, true, true),
            Choice::Travel
        ));
        assert!(matches!(
            v.feed(Key::Hotkey(b'I'), 16, true, true, true),
            Choice::Inspect
        ));
        assert!(matches!(
            v.feed(Key::Hotkey(b'J'), 16, true, true, true),
            Choice::Passport
        ));
        assert!(matches!(
            v.feed(Key::Hotkey(b'Q'), 16, true, true, true),
            Choice::Quit
        ));
        assert!(matches!(
            v.feed(Key::Cancel, 16, true, true, true),
            Choice::Quit
        ));
    }
    #[test]
    fn catalog_is_private_bounded_and_never_contains_remote_endpoint_options() {
        assert_eq!(Catalog::parse(ONE).unwrap().boards.len(), 1);
        for bad in [
            ONE.replace("/private/radio.toml", "../radio.toml"),
            ONE.replace("Night Radio", "Bad\u{1b}"),
            format!("{ONE}host='remote.example'\n"),
            format!("{ONE}[[boards]]{}", ONE.split_once("[[boards]]").unwrap().1),
            "version=1\nboards=[]".into(),
        ] {
            assert!(Catalog::parse(&bad).is_err());
        }
        let p = std::env::temp_dir().join(format!("faction-launcher-{}", std::process::id()));
        std::fs::write(&p, ONE).unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o600)).unwrap();
        assert!(Catalog::load(&p).is_ok());
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert!(Catalog::load(&p).is_err());
        std::fs::remove_file(p).unwrap();
    }
    #[test]
    fn maximum_catalog_keyboard_pages_and_frame_fit_compact_geometry() {
        let body = ONE.split_once("[[boards]]").unwrap().1;
        let mut source = "version=1\n".to_owned();
        for i in 0..16 {
            source.push_str(&format!(
                "[[boards]]{}",
                body.replace("radio", &format!("radio{i}"))
                    .replace("Night Radio", &format!("Night Radio {i}"))
            ));
        }
        let c = Catalog::parse(&source).unwrap();
        let mut v = View::default();
        assert!(matches!(
            v.feed(Key::Right, 16, false, false, false),
            Choice::Stay
        ));
        assert!(v.render(&c).contains("Page 2 / 4"));
        assert!(matches!(
            v.feed(Key::Enter, 16, false, false, false),
            Choice::Open(4)
        ));
        assert!(matches!(
            v.feed(Key::Hotkey(b'D'), 16, false, false, false),
            Choice::Open(7)
        ));
        assert!(matches!(
            v.feed(Key::Hotkey(b'T'), 16, false, false, false),
            Choice::Travel
        ));
        assert_eq!(v.selected, 4);
        assert!(v.render(&c).lines().count() <= 18);
        assert!(Catalog::parse(&(source + "[[boards]]" + body)).is_err());
    }
    #[test]
    fn optional_local_store_is_explicit_bounded_and_not_a_remote_profile() {
        let source = ONE.replace("version=1\n", "version=1\nmail_store='/private/mail'\n");
        let c = Catalog::parse(&source).unwrap();
        assert_eq!(c.mail_store.as_deref(), Some(Path::new("/private/mail")));
        let mut view = View::default();
        assert!(matches!(
            view.feed(Key::Hotkey(b'M'), 1, false, false, false),
            Choice::Stay
        ));
        assert!(matches!(
            view.feed(Key::Hotkey(b'M'), 1, true, false, false),
            Choice::Mail
        ));
        assert!(view.render(&c).contains("M: local offline vault (no SSH)"));
        assert!(view.render(&c).lines().count() <= 18);
        for value in ["'../mail'", "12", "[]", "'/a/../mail'"] {
            assert!(Catalog::parse(&source.replace("'/private/mail'", value)).is_err());
        }
    }
    #[test]
    fn passport_catalog_is_local_optional_and_does_not_replace_navigation() {
        let c = Catalog::parse(&ONE.replace(
            "version=1\n",
            "version=1\npassport_store='/private/passport'\n",
        ))
        .unwrap();
        assert_eq!(
            c.passport_store.as_deref(),
            Some(Path::new("/private/passport"))
        );
        let mut v = View::default();
        assert!(matches!(
            v.feed(Key::Hotkey(b'J'), 1, false, false, false),
            Choice::Stay
        ));
        assert!(matches!(
            v.feed(Key::Hotkey(b'J'), 1, false, true, false),
            Choice::Passport
        ));
        assert!(matches!(
            v.feed(Key::Hotkey(b'P'), 1, false, true, false),
            Choice::Stay
        ));
        assert!(v.render(&c).contains("J:passport"));
        for value in ["12", "'/a/../passport'", "'relative'"] {
            assert!(
                Catalog::parse(&ONE.replace(
                    "version=1\n",
                    &format!("version=1\npassport_store={value}\n")
                ))
                .is_err()
            );
        }
    }
    #[test]
    fn keyboard_escape_is_fragmented_bounded_and_preserves_door_passthrough() {
        let now = Instant::now();
        let mut k = Keys::default();
        assert_eq!(k.feed(b"hello\x1d", now), (b"hello".to_vec(), false));
        assert_eq!(k.feed(b"Byes\r", now), (vec![], true));
        assert_eq!(k.feed(b"\x1d\x1d", now), (vec![29], false));
        assert_eq!(k.feed(b"\x1dx", now), (vec![29, b'x'], false));
        assert_eq!(k.feed(b"\x1d", now), (vec![], false));
        assert_eq!(k.expired(now + Duration::from_secs(1)), Some(29));
        assert_eq!(
            k.feed(b"b", now + Duration::from_secs(2)),
            (vec![b'b'], false)
        );
    }
}
