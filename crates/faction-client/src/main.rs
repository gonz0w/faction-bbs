//! Local terminal companion. Remote output never selects local paths or endpoints.
#![forbid(unsafe_code)]
#[cfg(feature = "native-mail")]
mod checkpoint_ui;
mod connection;
#[cfg(feature = "device-provider")]
mod device_provider_profile;
#[cfg(feature = "device-provider")]
mod device_provider_setup;
mod launcher;
mod mail_ui;
use faction_client::{mail_data, mail_vault};
#[cfg(all(test, feature = "network-mail"))]
#[path = "fresh_visit_tests.rs"]
mod fresh_visit_tests;
mod passport;
mod passport_data;
mod passport_store;
mod profile;
mod sftp;
mod stream;
mod transport;
mod travel;
mod visit_mail;
use faction_files::invalid;
use faction_terminal::{Decoder, Key};
use profile::Profile;
use rustix::{
    event::{PollFd, PollFlags, Timespec, poll},
    termios::{self, OptionalActions, Termios},
};
use std::{
    fs::File,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use transport::Remote;
use travel::Travel;
struct Terminal {
    input: File,
    output: File,
    saved: Termios,
    graphics: bool,
}
#[derive(Clone, Copy)]
struct VisitOptions {
    graphics: bool,
    boards: bool,
    experimental: bool,
}
impl Drop for Terminal {
    fn drop(&mut self) {
        if self.graphics {
            faction_terminal::graphics::cleanup(&mut self.output);
        }
        let _ = termios::tcsetattr(&self.input, OptionalActions::Now, &self.saved);
        let _ = faction_terminal::graphics::write_tty(
            &mut self.output,
            b"\x1b[0m\x1b[?25h\r\n",
            Instant::now() + Duration::from_millis(20),
        );
    }
}
fn safe(s: &str) -> String {
    s.chars()
        .flat_map(|c| {
            if c.is_ascii_graphic() || c == ' ' {
                vec![c]
            } else {
                c.escape_unicode().collect()
            }
        })
        .collect()
}
impl Terminal {
    fn start() -> io::Result<Self> {
        let input = File::from(rustix::io::fcntl_dupfd_cloexec(io::stdin(), 3)?);
        let output = File::from(rustix::io::fcntl_dupfd_cloexec(io::stdout(), 3)?);
        let saved = termios::tcgetattr(&input)?;
        termios::tcgetattr(&output)?;
        let mut raw = saved.clone();
        raw.make_raw();
        termios::tcsetattr(&input, OptionalActions::Now, &raw)?;
        Ok(Self {
            input,
            output,
            saved,
            graphics: false,
        })
    }
    fn probe_graphics(&mut self) -> io::Result<bool> {
        use faction_terminal::graphics::{Probe, QUERY};
        self.print("Opt-in Kitty graphics: checking this local terminal. Stay idle briefly.\r\n")?;
        self.print(QUERY)?;
        self.output.flush()?;
        let mut probe = Probe::default();
        probe.begin(Instant::now());
        while !probe.expired(Instant::now()) {
            let ready = self.ready(20)?;
            if probe.expired(Instant::now()) {
                break;
            }
            if ready {
                probe.feed(self.byte()?).map_err(io::Error::other)?;
            }
        }
        termios::tcflush(&self.input, termios::QueueSelector::IFlush)?;
        let supported = probe.result().map_err(io::Error::other)?;
        self.print(if supported {
            "Kitty gate ready; choose T then G on the board.\r\n"
        } else {
            "Kitty unavailable; classic fallback.\r\n"
        })?;
        self.graphics = supported;
        Ok(supported)
    }
    fn print(&mut self, s: &str) -> io::Result<()> {
        self.output.write_all(s.as_bytes())
    }
    fn ready(&self, timeout_ms: i64) -> io::Result<bool> {
        let mut p = [PollFd::new(&self.input, PollFlags::IN)];
        let ts = Timespec {
            tv_sec: timeout_ms / 1000,
            tv_nsec: (timeout_ms % 1000) * 1000000,
        };
        Ok(poll(&mut p, Some(&ts))? > 0 && p[0].revents().contains(PollFlags::IN))
    }
    fn byte(&mut self) -> io::Result<u8> {
        let mut b = [0];
        self.input.read_exact(&mut b)?;
        Ok(b[0])
    }
    fn line(&mut self, label: &str, cap: usize) -> io::Result<String> {
        self.print(label)?;
        let mut bytes = Vec::new();
        loop {
            if !self.ready(100)? {
                continue;
            }
            match self.byte()? {
                3 | 4 => return Err(io::Error::new(io::ErrorKind::Interrupted, "cancelled")),
                b'\r' | b'\n' => {
                    self.print("\r\n")?;
                    return String::from_utf8(bytes).map_err(|_| invalid());
                }
                8 | 127 => {
                    if !bytes.is_empty() {
                        bytes.pop();
                        while !bytes.is_empty() && std::str::from_utf8(&bytes).is_err() {
                            bytes.pop();
                        }
                        self.print("\x08 \x08")?;
                    }
                }
                b if (32..=126).contains(&b) && bytes.len() < cap => {
                    bytes.push(b);
                    self.output.write_all(&[b])?;
                }
                _ => (),
            }
        }
    }
    fn mail_entries() -> [(u8, &'static str); 3] {
        [
            (b'O', "Open encrypted home mail"),
            (b'B', "Back to the BBS"),
            (b'N', "Local notices"),
        ]
    }
    fn mail_choice(&mut self, visit: &mut visit_mail::VisitMail) -> io::Result<u8> {
        let entries = Self::mail_entries();
        let mut focus = 1; // A bare Enter returns safely.
        let mut decoder = Decoder::new();
        loop {
            self.print(
                "\x1b[2J\x1b[HLOCAL / ENCRYPTED HOME MAIL\r\nArrows / Enter or hotkeys.\r\n",
            )?;
            for (i, (key, label)) in entries.iter().enumerate() {
                self.print(&format!(
                    "{} [{}] {}\r\n",
                    if focus == i { ">" } else { " " },
                    *key as char,
                    label
                ))?;
            }
            if let Some(notice) = visit.notice(visit_mail::NoticeContext::MainMenu) {
                self.print(&notice)?;
            }
            loop {
                if !self.ready(100)? {
                    decoder.expire(Instant::now());
                    continue;
                }
                if let Some(key) = decoder.feed(self.byte()?, Instant::now()) {
                    let choice = match key {
                        Key::Enter => entries[focus].0,
                        Key::Hotkey(key)
                            if entries.iter().any(|(k, _)| *k == key.to_ascii_uppercase()) =>
                        {
                            key.to_ascii_uppercase()
                        }
                        Key::Cancel => b'B',
                        Key::Up | Key::Left => {
                            focus = (focus + entries.len() - 1) % entries.len();
                            break;
                        }
                        Key::Down | Key::Right | Key::Next => {
                            focus = (focus + 1) % entries.len();
                            break;
                        }
                        _ => continue,
                    };
                    if choice != b'N' {
                        return Ok(choice);
                    }
                    visit.toggle();
                    // Notice consent is local; a redraw never opens mail or returns
                    // to the board. Drop queued input and restore the safe default.
                    termios::tcflush(&self.input, termios::QueueSelector::IFlush)?;
                    decoder = Decoder::new();
                    focus = 1;
                    break;
                }
            }
        }
    }
    fn entries(mail: &visit_mail::VisitMail) -> Vec<(u8, &'static str)> {
        let mut entries = vec![
            (b'A', "File areas"),
            (b'L', "List area / next page"),
            (b'U', "Upload local file"),
            (b'D', "Download file / link"),
            (b'I', "Inspect file link"),
            (b'B', "Back to the BBS"),
        ];
        if mail.configured() {
            entries.extend([(b'E', "Encrypted home mail"), (b'N', "Local mail notices")]);
        }
        entries
    }
    fn choice(&mut self, mail: &visit_mail::VisitMail) -> io::Result<u8> {
        let entries = Self::entries(mail);
        let mut focus = 0;
        let mut decoder = Decoder::new();
        loop {
            self.print("\x1b[2J\x1b[H\x1b[1;36mFaction // Files on your device\x1b[0m\r\n")?;
            self.print(if mail.configured() {
                "Arrows / Enter or hotkeys.\r\n\r\n"
            } else {
                "Arrows / Enter or hotkeys. Files and keys stay under your control.\r\n\r\n"
            })?;
            for (i, (key, label)) in entries.iter().enumerate() {
                self.print(&format!(
                    "{} [{}] {}\r\n",
                    if i == focus { ">" } else { " " },
                    *key as char,
                    label
                ))?;
            }
            if let Some(notice) = mail.notice(visit_mail::NoticeContext::Files) {
                self.print(&notice)?;
            }
            loop {
                if !self.ready(100)? {
                    decoder.expire(Instant::now());
                    continue;
                }
                if let Some(k) = decoder.feed(self.byte()?, Instant::now()) {
                    match k {
                        Key::Enter => return Ok(entries[focus].0),
                        Key::Hotkey(b)
                            if entries.iter().any(|(k, _)| *k == b.to_ascii_uppercase()) =>
                        {
                            return Ok(b.to_ascii_uppercase());
                        }
                        Key::Up | Key::Left => {
                            focus = (focus + entries.len() - 1) % entries.len();
                            break;
                        }
                        Key::Down | Key::Right | Key::Next => {
                            focus = (focus + 1) % entries.len();
                            break;
                        }
                        Key::Cancel => return Ok(b'B'),
                        _ => (),
                    }
                }
            }
        }
    }
}
fn reference(remote: &Remote, s: &str) -> io::Result<String> {
    if faction_files::id(s) {
        return Ok(format!("faction-file:{}/{s}", remote.namespace));
    }
    let prefix = format!("faction-file:{}/", remote.namespace);
    if let Some(id) = s.strip_prefix(&prefix)
        && faction_files::id(id)
    {
        return Ok(s.into());
    }
    Err(invalid())
}
fn transfer(
    t: &mut Terminal,
    r: &mut Remote,
    p: &Profile,
    sending: bool,
    travel: &Travel,
) -> io::Result<()> {
    let (row, path, source) = if sending {
        let local = PathBuf::from(t.line("Local file to upload: ", 512)?);
        let file = sftp::source(&local)?;
        let size = file.metadata()?.len().to_string();
        travel.check_file(&size)?;
        let area = t.line("Area ID: ", 10)?;
        let default = local
            .file_name()
            .and_then(|s| s.to_str())
            .filter(|s| sftp::filename(s))
            .unwrap_or("");
        let name = t.line(&format!("Remote filename [{}]: ", safe(default)), 64)?;
        let name = if name.is_empty() {
            default.to_owned()
        } else {
            name
        };
        if !sftp::filename(&name) {
            return Err(invalid());
        }
        let description = t.line("Description (max 256 bytes): ", 256)?;
        if !t
            .line(
                &format!("Upload {} bytes as {}? [y/N]: ", size, safe(&name)),
                1,
            )?
            .eq_ignore_ascii_case("y")
        {
            return Err(io::ErrorKind::Interrupted.into());
        }
        let rows = r.rpc(&["upload", &area, &name, &size, &description])?;
        if rows.len() != 1
            || rows[0].get(1).map(String::as_str) != Some("upload")
            || rows[0].get(2) != Some(&name)
            || rows[0].get(3) != Some(&size)
        {
            return Err(invalid());
        }
        (
            rows.into_iter().next().ok_or_else(invalid)?,
            local,
            Some(file),
        )
    } else {
        for (i, link) in r.recent.items.iter().enumerate() {
            t.print(&format!("#{} {}\r\n", i + 1, link))?;
        }
        let item = t.line("File ID, faction-file link or recent #number: ", 128)?;
        let item = if let Some(n) = item.strip_prefix('#') {
            r.recent
                .items
                .get(
                    n.parse::<usize>()
                        .ok()
                        .and_then(|n| n.checked_sub(1))
                        .ok_or_else(invalid)?,
                )
                .ok_or_else(invalid)?
                .clone()
        } else {
            item
        };
        let item = reference(r, &item)?;
        let metadata = r.rpc(&["info", &item])?;
        if metadata.len() != 1 || metadata[0].len() != 5 || metadata[0][0] != "info" {
            return Err(invalid());
        }
        t.print(&format!(
            "{} // {} bytes // SHA256 {}\r\n",
            safe(&metadata[0][2]),
            safe(&metadata[0][3]),
            safe(&metadata[0][4])
        ))?;
        travel.check_file(&metadata[0][3])?;
        let path = PathBuf::from(t.line("Save as (new local filename): ", 512)?);
        if !t
            .line("Download to this local path? [y/N]: ", 1)?
            .eq_ignore_ascii_case("y")
        {
            return Err(io::ErrorKind::Interrupted.into());
        }
        let rows = r.rpc(&["download", &item])?;
        if rows.len() != 1 {
            return Err(invalid());
        }
        let row = rows.into_iter().next().ok_or_else(invalid)?;
        if row.get(2) != metadata[0].get(2)
            || row.get(3) != metadata[0].get(3)
            || row.get(4) != metadata[0].get(4)
        {
            return Err(invalid());
        }
        (row, path, None)
    };
    // Validate before either streaming or cancellation indexes the grant. A
    // malformed remote response must never panic or become local authority.
    if row.len() != 6
        || row[0] != "grant"
        || row[1] != if sending { "upload" } else { "download" }
        || !faction_files::id(&row[5])
    {
        return Err(invalid());
    }
    let result = sftp::transfer(p, &row, &path, source, |done, total| {
        if t.ready(0)? {
            let b = t.byte()?;
            if b == 3 || b == 4 {
                return Err(io::ErrorKind::Interrupted.into());
            }
        }
        t.print(&format!(
            "\rTransferring: {done}/{total} bytes (Ctrl-C cancels)"
        ))
    });
    let _ = termios::tcflush(&t.input, termios::QueueSelector::IFlush);
    if result.is_err() && r.native {
        let _ = r.rpc(&["cancel", &row[5]]);
    }
    let digest = result?;
    t.print(&format!("\r\nTransfer complete. SHA256 {digest}\r\n"))?;
    if sending {
        t.print("Upload awaits sysop review; it is not published yet.\r\n")?;
    }
    Ok(())
}
fn file_menu(
    t: &mut Terminal,
    r: &mut Remote,
    p: &Profile,
    travel: &Travel,
    visit: &mut visit_mail::VisitMail,
    #[cfg(feature = "network-mail")] home: Option<&visit_mail::Home<'_>>,
    #[cfg(feature = "network-mail")] fresh: &mut visit_mail::FreshChecks,
) -> io::Result<()> {
    let mut after = String::new();
    let mut last_area = String::new();
    while r.native {
        #[cfg(feature = "network-mail")]
        visit.background_owned(fresh.blocks_foreground());
        let choice = t.choice(visit)?;
        if choice == b'N' && visit.configured() {
            visit.toggle();
            continue;
        }
        #[cfg(feature = "network-mail")]
        if choice == b'E' && visit.configured() {
            parked_mail(t, r, home.ok_or_else(invalid)?, visit, fresh)?;
            continue;
        }
        if choice == b'B' {
            r.rpc(&["back"])?;
            break;
        }
        t.print("\r\n")?;
        let result: io::Result<()> = (|| {
            match choice {
                b'A' => {
                    let cursor = t.line("After area ID [0]: ", 10)?;
                    let cursor = if cursor.is_empty() { "0" } else { &cursor };
                    for a in r.rpc(&["areas", cursor])? {
                        if a.len() != 6 || a[0] != "area" {
                            return Err(invalid());
                        }
                        t.print(&format!(
                            "{} // {} // {} // private={} // quota={}\r\n",
                            safe(&a[1]),
                            safe(&a[2]),
                            safe(&a[3]),
                            safe(&a[4]),
                            safe(&a[5])
                        ))?;
                    }
                }
                b'L' => {
                    let area = t.line(&format!("Area ID [{}]: ", safe(&last_area)), 10)?;
                    let area = if area.is_empty() {
                        last_area.clone()
                    } else {
                        area
                    };
                    let cursor = t.line(
                        &format!("After object ID [{}] (- starts over): ", safe(&after)),
                        32,
                    )?;
                    let cursor = if cursor == "-" || area != last_area {
                        String::new()
                    } else if cursor.is_empty() {
                        after.clone()
                    } else {
                        cursor
                    };
                    let rows = r.rpc(&["list", &area, &cursor])?;
                    last_area = area;
                    after.clear();
                    for f in rows {
                        if f.len() != 7 || f[0] != "file" || !faction_files::id(&f[1]) {
                            return Err(invalid());
                        }
                        t.print(&format!(
                            "{} // {} // {} bytes // by {}\r\n  {}\r\n  faction-file:{}/{}\r\n",
                            safe(&f[1]),
                            safe(&f[2]),
                            safe(&f[3]),
                            safe(&f[5]),
                            safe(&f[6]),
                            r.namespace,
                            f[1]
                        ))?;
                        r.recent
                            .feed(format!("faction-file:{}/{}", r.namespace, f[1]).as_bytes());
                        after = f[1].clone();
                    }
                }
                b'U' => transfer(t, r, p, true, travel)?,
                b'D' => transfer(t, r, p, false, travel)?,
                b'I' => {
                    let item = t.line("File ID or faction-file link: ", 128)?;
                    for f in r.rpc(&["info", &reference(r, &item)?])? {
                        t.print(&format!(
                            "{}\r\n",
                            f.iter().map(|s| safe(s)).collect::<Vec<_>>().join(" // ")
                        ))?;
                    }
                }
                _ => return Err(invalid()),
            }
            Ok(())
        })();
        if let Err(e) = result {
            if !r.native {
                return Err(e);
            }
            t.print(&format!(
                "\r\nOperation stopped: {}\r\n",
                safe(&e.to_string())
            ))?;
        }
        t.line("Enter to return to Files: ", 0)?;
    }
    Ok(())
}
#[cfg(feature = "network-mail")]
fn parked_mail(
    t: &mut Terminal,
    r: &mut Remote,
    home: &visit_mail::Home<'_>,
    visit: &mut visit_mail::VisitMail,
    fresh: &mut visit_mail::FreshChecks,
) -> io::Result<()> {
    termios::tcflush(&t.input, termios::QueueSelector::IFlush)?;
    let confirmation = t.line(
        "\r\nLOCAL: open encrypted home mail while this board stays parked? [y/N]: ",
        1,
    );
    termios::tcflush(&t.input, termios::QueueSelector::IFlush)?;
    match confirmation {
        Ok(value) if value.eq_ignore_ascii_case("y") => (),
        Ok(_) => return Ok(()),
        Err(e) if e.kind() == io::ErrorKind::Interrupted => return Ok(()),
        Err(e) => return Err(e),
    }
    fresh.stop(faction_client::mail_watch::StopReason::ForegroundEntry);
    if fresh.blocks_foreground() {
        t.print("Fresh checks stopping; Mail stays unavailable\r\nuntil the worker actually completes.\r\n")?;
        return Ok(());
    }
    // Complete a bounded authenticated RPC before the private view. No remote
    // pump/render/send runs during run_online_with_status; the existing PTY
    // provides bounded backpressure, and the peer may disconnect while parked.
    if let Err(e) = r.rpc(&["areas", "0"]) {
        r.native = false;
        return Err(e);
    }
    private_mail_console(t, home, visit, "Enter to return to local Files: ", None)?;
    // Discard unsolicited remote text only through the existing bounded RPC
    // parser; stale/forged frames, revoked approval and EOF fail closed.
    if let Err(e) = r.rpc(&["areas", "0"]) {
        r.native = false;
        return Err(e);
    }
    Ok(())
}
// This call owns the console lifetime without access to Remote. The vault and
// hidden-input terminal guard are dropped before any caller can pump the board.
#[cfg(feature = "network-mail")]
fn private_mail_console(
    t: &mut Terminal,
    home: &visit_mail::Home<'_>,
    visit: &mut visit_mail::VisitMail,
    return_prompt: &str,
    fresh: Option<bool>,
) -> io::Result<Option<faction_client::mail_watch::StartRequest>> {
    if t.graphics {
        faction_terminal::graphics::cleanup(&mut t.output);
    }
    t.print("\x1b[2J\x1b[H")?;
    termios::tcflush(&t.input, termios::QueueSelector::IFlush)?;
    let result = if let Some(supported) = fresh {
        checkpoint_ui::run_online_for_visit(
            &home.paths.store,
            &home.paths.config,
            home.unicode,
            home.provider_profile,
            supported,
        )
    } else if home.provider_profile.is_some() {
        checkpoint_ui::run_online_with_status_and_provider(
            &home.paths.store,
            &home.paths.config,
            home.unicode,
            home.provider_profile,
        )
        .map(|summary| checkpoint_ui::VisitResult {
            summary,
            start: None,
        })
    } else {
        checkpoint_ui::run_online_with_status(&home.paths.store, &home.paths.config, home.unicode)
            .map(|summary| checkpoint_ui::VisitResult {
                summary,
                start: None,
            })
    };
    // The console has dropped its vault, secrets and terminal guard before
    // clearing or reading the board again. Scrollback is not erased.
    t.print("\x1b[2J\x1b[H")?;
    termios::tcflush(&t.input, termios::QueueSelector::IFlush)?;
    visit.record(
        result
            .as_ref()
            .ok()
            .and_then(|result| result.summary.as_ref())
            .map(|summary| visit_mail::Counts {
                unread: summary.unread,
                retained: summary.retained,
                pending: summary.pending,
            }),
    );
    let start = match result {
        Ok(result) => result.start,
        Err(error) => {
            if error.kind() != io::ErrorKind::Interrupted {
                t.print("Home mail locked; local operation stopped.\r\n")?;
                if let Err(error) = t.line(return_prompt, 0)
                    && error.kind() != io::ErrorKind::Interrupted
                {
                    return Err(error);
                }
            }
            None
        }
    };
    termios::tcflush(&t.input, termios::QueueSelector::IFlush)?;
    Ok(start)
}
#[cfg(feature = "network-mail")]
fn admit_fresh(
    t: &mut Terminal,
    r: &mut Remote,
    fresh: &mut visit_mail::FreshChecks,
    request: faction_client::mail_watch::StartRequest,
) -> io::Result<bool> {
    use faction_client::mail_watch::StopReason;
    let deadline = request.consent_at + Duration::from_secs(120);
    // The private console returned only after its vault and terminal guard died.
    if fresh.start(request).is_err() {
        t.print("Fresh checks could not start; manual mail remains.\r\n")?;
        return Ok(false);
    }
    loop {
        fresh.poll();
        if fresh.ready() {
            return Ok(true);
        }
        if !fresh.blocks_foreground() {
            return Ok(false);
        }
        if Instant::now() >= deadline {
            fresh.stop(StopReason::Expired);
            return Ok(false);
        }
        if r.child.try_wait()?.is_some() {
            fresh.stop(StopReason::Departure);
            return Ok(false);
        }
        if t.ready(25)? && matches!(t.byte()?, 3 | 4) {
            fresh.stop(StopReason::LocalStop);
            return Ok(false);
        }
    }
}
fn main_menu_mail(
    t: &mut Terminal,
    r: &mut Remote,
    visit: &mut visit_mail::VisitMail,
    #[cfg(feature = "network-mail")] home: Option<&visit_mail::Home<'_>>,
    #[cfg(feature = "network-mail")] fresh: &mut visit_mail::FreshChecks,
    experimental: bool,
) -> io::Result<()> {
    use faction_terminal::home_mail::Request;
    r.reset_mail_boundary();
    termios::tcflush(&t.input, termios::QueueSelector::IFlush)?;
    let mut random = [0; 16];
    getrandom::fill(&mut random).map_err(|_| invalid())?;
    let nonce: String = random.iter().map(|byte| format!("{byte:02x}")).collect();
    #[cfg(feature = "network-mail")]
    let configured = home.is_some();
    #[cfg(not(feature = "network-mail"))]
    let configured = false;
    #[cfg(feature = "network-mail")]
    let mut activate = false;
    let mut open = false;
    if configured {
        #[cfg(feature = "network-mail")]
        visit.background_owned(fresh.blocks_foreground());
        open = t.mail_choice(visit)? == b'O';
        termios::tcflush(&t.input, termios::QueueSelector::IFlush)?;
        if open {
            let answer = t.line(
                "\r\nLOCAL: open encrypted home mail while this board stays parked? [y/N]: ",
                1,
            );
            termios::tcflush(&t.input, termios::QueueSelector::IFlush)?;
            open = match answer {
                Ok(value) => value.eq_ignore_ascii_case("y"),
                Err(error) if error.kind() == io::ErrorKind::Interrupted => false,
                Err(error) => return Err(error),
            };
        }
    } else {
        t.print("\x1b[2J\x1b[HLOCAL / ENCRYPTED HOME MAIL\r\n")?;
        t.print(if cfg!(feature = "network-mail") {
            "Home mail is not configured in this local board catalog.\r\n"
        } else {
            "Home mail requires a network-mail client build.\r\n"
        })?;
        if let Err(error) = t.line("Enter to return to the board: ", 0)
            && error.kind() != io::ErrorKind::Interrupted
        {
            return Err(error);
        }
    }
    termios::tcflush(&t.input, termios::QueueSelector::IFlush)?;
    if open {
        r.mail_exchange(&Request::Park(nonce.clone()))?;
        #[cfg(feature = "network-mail")]
        {
            fresh.stop(faction_client::mail_watch::StopReason::ForegroundEntry);
            if fresh.blocks_foreground() {
                t.print("Fresh checks stopping; Mail unavailable until\r\nactual worker completion. Returning to board.\r\n")?;
            } else if let Some(request) = private_mail_console(
                t,
                home.ok_or_else(invalid)?,
                visit,
                "Enter to return to the board: ",
                experimental.then(|| r.notice_supported()),
            )? {
                if !experimental || !r.notice_supported() {
                    return Err(invalid());
                }
                activate = admit_fresh(t, r, fresh, request)?;
            }
        }
    }
    #[cfg(not(feature = "network-mail"))]
    let _ = visit;
    // No console or secret lives across this boundary. Discard typeahead and
    // queued remote text, then validate current board authority before resuming.
    t.print("\x1b[2J\x1b[H")?;
    termios::tcflush(&t.input, termios::QueueSelector::IFlush)?;
    #[cfg(feature = "network-mail")]
    r.set_notice_status(fresh.notice());
    let result = r.mail_exchange(&Request::Back(nonce));
    #[cfg(feature = "network-mail")]
    if activate {
        if result.is_err() {
            fresh.stop(faction_client::mail_watch::StopReason::Departure);
        } else if fresh.activate().is_err() {
            fresh.stop(faction_client::mail_watch::StopReason::Expired);
        }
    }
    #[cfg(not(feature = "network-mail"))]
    let _ = experimental;
    result
}
// Only the local command line selects this path. Parsing never reads credentials.
fn provider_option(args: &[String]) -> io::Result<(Vec<String>, Option<PathBuf>)> {
    let mut kept = Vec::new();
    #[cfg(feature = "device-provider")]
    let mut selected = None;
    #[cfg(not(feature = "device-provider"))]
    let selected = None;
    let mut i = 0;
    while i < args.len() {
        if args[i] == "--device-provider" {
            #[cfg(not(feature = "device-provider"))]
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "device-provider requires an explicit device-provider build",
            ));
            #[cfg(feature = "device-provider")]
            {
                if selected.is_some()
                    || !args
                        .first()
                        .is_some_and(|a| matches!(a.as_str(), "--mail-online" | "--boards"))
                {
                    return Err(invalid());
                }
                i += 1;
                let path = PathBuf::from(args.get(i).ok_or_else(invalid)?);
                if !path.is_absolute()
                    || path.components().any(|p| {
                        matches!(
                            p,
                            std::path::Component::ParentDir | std::path::Component::CurDir
                        )
                    })
                {
                    return Err(invalid());
                }
                selected = Some(path);
            }
        } else {
            kept.push(args[i].clone());
        }
        i += 1;
    }
    Ok((kept, selected))
}
// Local invocation only; no catalog/profile/environment flag can enable it.
fn fresh_option(args: &[String]) -> io::Result<(Vec<String>, bool)> {
    let mut kept = Vec::new();
    let mut enabled = false;
    for arg in args {
        if arg == "--experimental-fresh-mail" {
            if enabled || args.first().is_none_or(|s| s != "--boards") {
                return Err(invalid());
            }
            if !cfg!(feature = "network-mail") {
                return Err(io::Error::new(
                    io::ErrorKind::Unsupported,
                    "fresh checks require a network-mail build",
                ));
            }
            enabled = true;
        } else {
            kept.push(arg.clone());
        }
    }
    Ok((kept, enabled))
}
fn fresh_home_guard(enabled: bool, home: bool) -> io::Result<()> {
    if enabled && !home {
        return Err(io::Error::other(
            "experimental fresh checks require configured home mail",
        ));
    }
    Ok(())
}
fn run() -> io::Result<()> {
    let original = std::env::args().skip(1).collect::<Vec<_>>();
    if original.first().is_some_and(|s| {
        matches!(
            s.as_str(),
            "--device-provider-prepare" | "--device-provider-card"
        )
    }) {
        #[cfg(feature = "device-provider")]
        {
            let selection =
                device_provider_setup::Selection::parse(&original).map_err(io::Error::other)?;
            return checkpoint_ui::run_device_provider_setup(&selection);
        }
        #[cfg(not(feature = "device-provider"))]
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "offline preparation requires an explicit device-provider build",
        ));
    }
    let (selected, experimental) = fresh_option(&original)?;
    let (args, provider_profile) = provider_option(&selected)?;
    #[cfg(not(feature = "network-mail"))]
    let _ = provider_profile;
    if args.first().is_some_and(|s| s == "--passport-store") {
        return passport::cli(&args);
    }
    if args.len() == 2 && args[0] == "--check-profile" {
        let report = connection::Report::load(Path::new(&args[1]));
        print!("{}", report.share_summary());
        return if report.ready() {
            Ok(())
        } else {
            Err(io::Error::other(
                "Local profile needs attention; see the redacted report.",
            ))
        };
    }
    #[cfg(feature = "network-mail")]
    if args.first().is_some_and(|s| s == "--mail-online") {
        if !(args.len() == 3 || (args.len() == 4 && args[3] == "--unicode")) {
            return Err(invalid());
        }
        return if provider_profile.is_some() {
            checkpoint_ui::run_online_with_provider(
                Path::new(&args[1]),
                Path::new(&args[2]),
                args.len() == 4,
                provider_profile.as_deref(),
            )
        } else {
            checkpoint_ui::run_online(Path::new(&args[1]), Path::new(&args[2]), args.len() == 4)
        };
    }
    #[cfg(feature = "native-mail")]
    if args.first().is_some_and(|s| s == "--mail-checkpoints") {
        if !(args.len() == 3 || (args.len() == 4 && args[3] == "--unicode")) {
            return Err(invalid());
        }
        return checkpoint_ui::run(Path::new(&args[1]), &args[2], args.len() == 4);
    }
    if args.len() == 3 && args[0] == "--mail-store" {
        return mail_ui::run(Path::new(&args[1]), &args[2]);
    }
    if args.len() < 2 || !matches!(args[0].as_str(), "--profile" | "--boards") {
        return Err(io::Error::other(
            "Usage: faction-client --profile PRIVATE_TOML | --boards PRIVATE_CATALOG [--kitty | --compact] [--file-budget BYTES] | --passport-store PRIVATE_DIR init|list|export [ID] | --check-profile PRIVATE_TOML | --mail-store PRIVATE_DIR init|open|recover",
        ));
    }
    let mut travel = Travel::default();
    #[cfg(feature = "network-mail")]
    let mut mail_unicode = false;
    let (mut kitty, mut compact_seen, mut budget_seen) = (false, false, false);
    let mut i = 2;
    while i < args.len() {
        match args[i].as_str() {
            "--kitty" if !kitty => kitty = true,
            #[cfg(feature = "network-mail")]
            "--unicode" if args[0] == "--boards" && !mail_unicode => mail_unicode = true,
            "--compact" if !compact_seen => {
                travel.compact = true;
                compact_seen = true;
            }
            "--file-budget" if !budget_seen => {
                i += 1;
                travel.budget(args.get(i).ok_or_else(invalid)?)?;
                budget_seen = true;
            }
            _ => return Err(invalid()),
        }
        i += 1;
    }
    if kitty && travel.compact {
        return Err(io::Error::other(
            "choose --kitty or --compact for this visit",
        ));
    }
    let catalog = if args[0] == "--boards" {
        Some(launcher::Catalog::load(Path::new(&args[1]))?)
    } else {
        None
    };
    #[cfg(feature = "network-mail")]
    fresh_home_guard(
        experimental,
        catalog.as_ref().is_some_and(|c| c.home_mail.is_some()),
    )?;
    #[cfg(not(feature = "network-mail"))]
    fresh_home_guard(experimental, false)?;
    let profile = if catalog.is_none() {
        Some(Profile::load(Path::new(&args[1]))?)
    } else {
        None
    };
    let mut t = Terminal::start()?;
    let size = termios::tcgetwinsize(&t.input)?;
    if !(18..=100).contains(&size.ws_row) || !(40..=240).contains(&size.ws_col) {
        return Err(io::Error::other("use a terminal from 40x18 to 240x100"));
    }
    let graphics = kitty && t.probe_graphics()?;
    #[cfg(feature = "network-mail")]
    let mut fresh = visit_mail::FreshChecks::default();
    if let Some(p) = profile {
        return session(
            &mut t,
            &p,
            VisitOptions {
                graphics,
                boards: false,
                experimental: false,
            },
            &travel,
            #[cfg(feature = "network-mail")]
            None,
            #[cfg(feature = "network-mail")]
            &mut fresh,
        )
        .map(|_| ());
    }
    let catalog = catalog.ok_or_else(invalid)?;
    #[cfg(feature = "network-mail")]
    let home = catalog.home_mail.as_ref().map(|paths| visit_mail::Home {
        paths,
        unicode: mail_unicode,
        provider_profile: provider_profile.as_deref(),
    });
    let mut last = 0;
    loop {
        #[cfg(feature = "network-mail")]
        fresh.poll();
        let i = match launcher::choose(&mut t, &catalog, last)? {
            launcher::Destination::Quit => break,
            launcher::Destination::Board(i) => i,
            launcher::Destination::Travel(selected) => {
                last = selected;
                if let Err(e) = travel.panel(&mut t)
                    && e.kind() != io::ErrorKind::Interrupted
                {
                    return Err(e);
                }
                continue;
            }
            launcher::Destination::Passport(selected) => {
                last = selected;
                let store = catalog.passport_store.as_deref().ok_or_else(invalid)?;
                if let Err(e) = passport::run(&mut t, store, &catalog, selected) {
                    if e.kind() == io::ErrorKind::Interrupted {
                        continue;
                    }
                    t.print("Local passport unavailable; initialize/check its private store.\r\n")?;
                    t.line("Enter to return to local Boards: ", 0)?;
                }
                continue;
            }
            launcher::Destination::Inspect(selected) => {
                last = selected;
                let board = &catalog.boards[selected];
                if let Err(e) = connection::panel(&mut t, &board.label, &board.profile)
                    && e.kind() != io::ErrorKind::Interrupted
                {
                    return Err(e);
                }
                continue;
            }
            launcher::Destination::HomeMail(selected) => {
                #[cfg(feature = "network-mail")]
                {
                    last = selected;
                    fresh.stop(faction_client::mail_watch::StopReason::ForegroundEntry);
                    if fresh.blocks_foreground() {
                        t.print("Fresh checks stopping; Mail is unavailable\r\nuntil actual worker completion.\r\n")?;
                        t.line("Enter to return to local Boards: ", 0)?;
                        continue;
                    }
                    // Trusted local picker only, between visits: no Remote/SSH child.
                    let home = catalog.home_mail.as_ref().ok_or_else(invalid)?;
                    let result = checkpoint_ui::run_online_with_provider(
                        &home.store,
                        &home.config,
                        mail_unicode,
                        provider_profile.as_deref(),
                    );
                    // run_online drops the vault and terminal guard before returning.
                    // Clear the local viewport; terminal scrollback is not erased.
                    t.print("\x1b[2J\x1b[H")?;
                    termios::tcflush(&t.input, termios::QueueSelector::IFlush)?;
                    if let Err(error) = result
                        && error.kind() != io::ErrorKind::Interrupted
                    {
                        t.print("Home mail locked; local operation stopped.\r\n")?;
                        if let Err(error) = t.line("Enter to return to local Boards: ", 0)
                            && error.kind() != io::ErrorKind::Interrupted
                        {
                            return Err(error);
                        }
                    }
                }
                #[cfg(not(feature = "network-mail"))]
                {
                    let _ = selected;
                    return Err(io::Error::new(
                        io::ErrorKind::Unsupported,
                        "home_mail requires a network-mail build",
                    ));
                }
                #[cfg(feature = "network-mail")]
                continue;
            }
            launcher::Destination::Mail(selected) => {
                last = selected;
                // This branch exists only in the local picker, with no Remote/SSH child.
                // Store selection comes from the private member catalog, never the board.
                let store = catalog.mail_store.as_deref().ok_or_else(invalid)?;
                if let Err(e) = mail_ui::run(store, "open") {
                    t.print(&format!(
                        "\r\nLocal vault closed: {}\r\n",
                        safe(&e.to_string())
                    ))?;
                    termios::tcflush(&t.input, termios::QueueSelector::IFlush)?;
                    t.line("Enter to return to local Boards: ", 0)?;
                }
                continue;
            }
        };
        last = i;
        let b = &catalog.boards[i];
        let result: io::Result<()> = (|| {
            // Reload only after local selection, retaining all existing SSH/key checks.
            let p = Profile::load(&b.profile)?;
            t.print(&format!("\x1b[2J\x1b[HLOCAL CONNECTION / {}\r\nSSH: {} port {}\r\nFiles: {} port {}\r\nLocal profile parsed; independent login/approval.\r\nNo account, agent or device keys forwarded.\r\n", b.label, safe(&p.host), p.port, safe(&p.file_host), p.file_port))?;
            t.print(&format!(
                "Travel: {}\r\nPayload bytes only; SSH overhead/retries extra.\r\n",
                travel.summary()
            ))?;
            termios::tcflush(&t.input, termios::QueueSelector::IFlush)?;
            if !t
                .line("Connect using this local profile? [y/N]: ", 1)?
                .eq_ignore_ascii_case("y")
            {
                return Ok(());
            }
            t.print("Ctrl-] then B: local boards. Ctrl-] twice: send Ctrl-].\r\n")?;
            let result = session(
                &mut t,
                &p,
                VisitOptions {
                    graphics: graphics && !travel.compact,
                    boards: true,
                    experimental,
                },
                &travel,
                #[cfg(feature = "network-mail")]
                home.as_ref(),
                #[cfg(feature = "network-mail")]
                &mut fresh,
            );
            #[cfg(feature = "network-mail")]
            fresh.stop(faction_client::mail_watch::StopReason::Departure);
            if graphics {
                faction_terminal::graphics::cleanup(&mut t.output);
            }
            result?;
            t.print("\r\nBoard disconnected. Local profiles and keys stay on your device.\r\n")?;
            Ok(())
        })();
        if let Err(e) = result {
            if e.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            t.print(&format!(
                "\r\nConnection stopped: {}\r\n",
                safe(&e.to_string())
            ))?;
        }
        termios::tcflush(&t.input, termios::QueueSelector::IFlush)?;
        t.line("Enter to return to local Boards: ", 0)?;
    }
    #[cfg(feature = "network-mail")]
    fresh.stop(faction_client::mail_watch::StopReason::Departure);
    Ok(())
}
fn session(
    t: &mut Terminal,
    p: &Profile,
    options: VisitOptions,
    travel: &Travel,
    #[cfg(feature = "network-mail")] home: Option<&visit_mail::Home<'_>>,
    #[cfg(feature = "network-mail")] fresh: &mut visit_mail::FreshChecks,
) -> io::Result<()> {
    let size = termios::tcgetwinsize(&t.input)?;
    if !(18..=100).contains(&size.ws_row) || !(40..=240).contains(&size.ws_col) {
        return Err(io::Error::other("use a terminal from 40x18 to 240x100"));
    }
    let remote = Remote::start(p, size.ws_row, size.ws_col, travel.compact)?;
    session_with_remote(
        t,
        p,
        options,
        travel,
        #[cfg(feature = "network-mail")]
        home,
        #[cfg(feature = "network-mail")]
        fresh,
        remote,
    )
}
fn session_with_remote(
    t: &mut Terminal,
    p: &Profile,
    options: VisitOptions,
    travel: &Travel,
    #[cfg(feature = "network-mail")] home: Option<&visit_mail::Home<'_>>,
    #[cfg(feature = "network-mail")] fresh: &mut visit_mail::FreshChecks,
    mut r: Remote,
) -> io::Result<()> {
    let VisitOptions {
        graphics,
        boards,
        experimental,
    } = options;
    let result = (|| {
        #[cfg(feature = "network-mail")]
        let mut visit = visit_mail::VisitMail::new(home.is_some());
        #[cfg(not(feature = "network-mail"))]
        let mut visit = visit_mail::VisitMail::new(false);
        let mut size = termios::tcgetwinsize(&t.input)?;
        if !(18..=100).contains(&size.ws_row) || !(40..=240).contains(&size.ws_col) {
            return Err(io::Error::other("use a terminal from 40x18 to 240x100"));
        }
        let mut local_keys = launcher::Keys::default();
        t.print(&format!("LOCAL TRAVEL: {}\r\n", travel.summary()))?;
        if experimental {
            r.enable_notices();
        }
        r.filter.graphics.enabled = graphics;
        let mut handshake = None;
        loop {
            #[cfg(feature = "network-mail")]
            {
                fresh.poll();
                r.set_notice_status(fresh.notice());
            }
            #[cfg(not(feature = "network-mail"))]
            r.set_notice_status(transport::LocalNotice::Unknown);
            if boards && let Some(byte) = local_keys.expired(Instant::now()) {
                r.send(&[byte])?;
            }
            if r.filter.graphics.expired(Instant::now()) {
                return Err(io::Error::other("graphics transfer timeout"));
            }
            if r.native {
                file_menu(
                    t,
                    &mut r,
                    p,
                    travel,
                    &mut visit,
                    #[cfg(feature = "network-mail")]
                    home,
                    #[cfg(feature = "network-mail")]
                    fresh,
                )?;
            }
            if !r.output.is_empty() {
                faction_terminal::graphics::write_tty(
                    &mut t.output,
                    &std::mem::take(&mut r.output),
                    Instant::now() + Duration::from_secs(5),
                )?;
            }
            let mut fds = [
                PollFd::new(&r.pty, PollFlags::IN),
                PollFd::new(&t.input, PollFlags::IN),
            ];
            let ts = Timespec {
                tv_sec: 0,
                tv_nsec: 100_000_000,
            };
            poll(&mut fds, Some(&ts))?;
            let peer = fds[0].revents();
            let keyboard = fds[1].revents();
            if peer.intersects(PollFlags::IN | PollFlags::HUP | PollFlags::ERR) {
                #[cfg(feature = "network-mail")]
                {
                    fresh.poll();
                    r.set_notice_status(fresh.notice());
                }
                match r.pump() {
                    Ok(()) => (),
                    Err(e) => {
                        // PTY EOF can arrive just before waitpid observes SSH exit.
                        let until = Instant::now() + Duration::from_secs(1);
                        let status = loop {
                            if let Some(status) = r.child.try_wait()? {
                                break Some(status);
                            }
                            if Instant::now() >= until {
                                break None;
                            }
                            std::thread::sleep(Duration::from_millis(10));
                        };
                        if status.is_some_and(|s| s.success()) {
                            break;
                        }
                        return Err(e);
                    }
                }
                if !r.mail_frames.is_empty() {
                    // An offer cannot discard an already-started trailing control.
                    // Finish and validate its bounded tail before showing local UI.
                    r.complete_mail_control_tail(Instant::now() + Duration::from_secs(5))?;
                    if r.native
                        || handshake.is_some()
                        || !r.frames.is_empty()
                        || r.mail_frames != [faction_terminal::home_mail::Frame::Offer]
                    {
                        return Err(invalid());
                    }
                    r.mail_frames.clear();
                    local_keys = launcher::Keys::default();
                    main_menu_mail(
                        t,
                        &mut r,
                        &mut visit,
                        #[cfg(feature = "network-mail")]
                        home,
                        #[cfg(feature = "network-mail")]
                        fresh,
                        experimental,
                    )?;
                    // The keyboard readiness predates the local view and is stale.
                    continue;
                }
                for f in std::mem::take(&mut r.frames) {
                    if f.as_slice() == ["ready"] && handshake.is_none() {
                        let mut random = [0; 16];
                        getrandom::fill(&mut random).map_err(|_| invalid())?;
                        r.nonce = random.iter().map(|b| format!("{b:02x}")).collect();
                        r.sequence = 0;
                        r.send(format!("native-v1 {} {}\r", p.public_key, r.nonce).as_bytes())?;
                        handshake = Some(Instant::now());
                    } else if f.len() == 3
                        && f[0] == "hello"
                        && f[1] == r.nonce
                        && faction_files::id(&f[2])
                        && handshake.is_some()
                    {
                        r.namespace = f[2].clone();
                        r.native = true;
                        r.output.clear();
                        handshake = None;
                    } else {
                        return Err(invalid());
                    }
                }
            }
            if handshake.is_some_and(|s: Instant| s.elapsed() > Duration::from_secs(5)) {
                return Err(io::Error::other("native Files handshake timed out"));
            }
            if keyboard.contains(PollFlags::IN) && !r.native && handshake.is_none() {
                let mut b = [0; 64];
                let n = t.input.read(&mut b)?;
                if n == 0 {
                    break;
                }
                if boards {
                    #[cfg(feature = "network-mail")]
                    let alive = fresh.alive();
                    #[cfg(not(feature = "network-mail"))]
                    let alive = false;
                    let (forward, requested, stop) = if alive {
                        local_keys.feed_with_stop(&b[..n], Instant::now(), true)
                    } else {
                        let (forward, requested) = local_keys.feed(&b[..n], Instant::now());
                        (forward, requested, false)
                    };
                    #[cfg(feature = "network-mail")]
                    if stop {
                        fresh.stop(faction_client::mail_watch::StopReason::LocalStop);
                    }
                    #[cfg(not(feature = "network-mail"))]
                    let _ = stop;
                    if !forward.is_empty() {
                        r.send(&forward)?;
                    }
                    if requested {
                        termios::tcflush(&t.input, termios::QueueSelector::IFlush)?;
                        let answer = t.line(
                            "\r\nLOCAL: disconnect board (drafts lost), return to Boards? [y/N]: ",
                            1,
                        );
                        termios::tcflush(&t.input, termios::QueueSelector::IFlush)?;
                        match answer {
                            Ok(value) if value.eq_ignore_ascii_case("y") => break,
                            Ok(_) => t.print("Staying on this board.\r\n")?,
                            Err(e) if e.kind() == io::ErrorKind::Interrupted => {
                                t.print("Staying on this board.\r\n")?
                            }
                            Err(e) => return Err(e),
                        }
                    }
                } else {
                    r.send(&b[..n])?;
                }
            }
            let next = termios::tcgetwinsize(&t.input)?;
            if (next.ws_row, next.ws_col) != (size.ws_row, size.ws_col) {
                size = next;
                termios::tcsetwinsize(&r.pty, size)?;
                let pid =
                    rustix::process::Pid::from_raw(r.child.id() as i32).ok_or_else(invalid)?;
                rustix::process::kill_process(pid, rustix::process::Signal::WINCH)?;
            }
        }
        Ok(())
    })();
    #[cfg(feature = "network-mail")]
    fresh.stop(faction_client::mail_watch::StopReason::Departure);
    result
}
fn main() {
    if let Err(e) = run() {
        eprintln!("Faction client: {e}");
        std::process::exit(1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fresh_option_is_unique_network_boards_only_and_requires_configured_home() {
        let plain = vec!["--boards".into(), "/private/catalog".into()];
        let (kept, enabled) = fresh_option(&plain).unwrap();
        assert_eq!(kept, plain);
        assert!(!enabled);
        let selected = vec![
            "--boards".into(),
            "/private/catalog".into(),
            "--experimental-fresh-mail".into(),
        ];
        #[cfg(feature = "network-mail")]
        {
            let (kept, enabled) = fresh_option(&selected).unwrap();
            assert_eq!(kept, plain);
            assert!(enabled);
            assert!(fresh_home_guard(enabled, true).is_ok());
            assert!(fresh_home_guard(enabled, false).is_err());
        }
        #[cfg(not(feature = "network-mail"))]
        assert_eq!(
            fresh_option(&selected).unwrap_err().kind(),
            io::ErrorKind::Unsupported
        );
        for args in [
            vec!["--profile", "/private/board", "--experimental-fresh-mail"],
            vec![
                "--mail-online",
                "/private/vault",
                "/private/home",
                "--experimental-fresh-mail",
            ],
            vec![
                "--boards",
                "/private/catalog",
                "--experimental-fresh-mail",
                "--experimental-fresh-mail",
            ],
        ] {
            let args = args.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
            assert!(fresh_option(&args).is_err());
        }
        assert!(fresh_home_guard(false, false).is_ok());
    }
    #[test]
    fn provider_option_absence_preserves_arguments() {
        let args = vec!["--mail-online".into(), "/store".into(), "/mail".into()];
        let (kept, selected) = provider_option(&args).unwrap();
        assert_eq!(kept, args);
        assert_eq!(selected, None);
    }
    #[cfg(feature = "device-provider")]
    #[test]
    fn provider_option_is_deliberate_local_and_unique() {
        let args: Vec<String> = [
            "--mail-online",
            "/store",
            "/mail",
            "--device-provider",
            "/private/profile",
            "--unicode",
        ]
        .iter()
        .map(|s| (*s).into())
        .collect();
        let (kept, selected) = provider_option(&args).unwrap();
        assert_eq!(selected.as_deref(), Some(Path::new("/private/profile")));
        assert_eq!(kept, ["--mail-online", "/store", "/mail", "--unicode"]);
        for args in [
            vec!["--mail-online", "/s", "/m", "--device-provider"],
            vec!["--mail-online", "/s", "/m", "--device-provider", "relative"],
            vec!["--profile", "/bbs", "--device-provider", "/profile"],
            vec![
                "--boards",
                "/catalog",
                "--device-provider",
                "/one",
                "--device-provider",
                "/two",
            ],
        ] {
            assert!(
                provider_option(&args.into_iter().map(str::to_owned).collect::<Vec<_>>()).is_err()
            );
        }
    }
    #[cfg(not(feature = "device-provider"))]
    #[test]
    fn provider_option_requires_explicit_compiled_feature() {
        let args =
            ["--mail-online", "/s", "/m", "--device-provider", "/profile"].map(str::to_owned);
        assert_eq!(
            provider_option(&args).unwrap_err().kind(),
            io::ErrorKind::Unsupported
        );
    }
    #[test]
    fn main_menu_mail_offers_exact_fixed_local_choices() {
        assert_eq!(
            Terminal::mail_entries().as_slice(),
            [
                (b'O', "Open encrypted home mail"),
                (b'B', "Back to the BBS"),
                (b'N', "Local notices")
            ]
        );
    }
    // Exercise the actual raw-terminal choice loop without a board or mail store.
    fn main_mail_pty(
        mut visit: visit_mail::VisitMail,
        script: &[(&str, &[u8])],
    ) -> (u8, visit_mail::VisitMail, String) {
        let (master, slave) = faction_client_pty::open(24, 80).unwrap();
        let mut master = File::from(master);
        let slave = File::from(slave);
        let saved = termios::tcgetattr(&slave).unwrap();
        let mut raw = saved.clone();
        raw.make_raw();
        termios::tcsetattr(&slave, OptionalActions::Now, &raw).unwrap();
        let worker = std::thread::spawn(move || {
            let mut terminal = Terminal {
                output: slave.try_clone().unwrap(),
                input: slave,
                saved,
                graphics: false,
            };
            let choice = terminal.mail_choice(&mut visit);
            (choice, visit)
        });
        let mut transcript = String::new();
        for (expected, input) in script {
            let start = transcript.len();
            let until = Instant::now() + Duration::from_secs(3);
            loop {
                if transcript[start..].contains(expected) {
                    break;
                }
                let mut fds = [PollFd::new(&master, PollFlags::IN)];
                poll(
                    &mut fds,
                    Some(&Timespec {
                        tv_sec: 0,
                        tv_nsec: 20_000_000,
                    }),
                )
                .unwrap();
                if fds[0].revents().contains(PollFlags::IN) {
                    let mut bytes = [0; 4096];
                    let n = master.read(&mut bytes).unwrap();
                    transcript.push_str(std::str::from_utf8(&bytes[..n]).unwrap());
                }
                if Instant::now() >= until {
                    // Closing the PTY wakes the terminal worker before reporting failure.
                    drop(master);
                    let _ = worker.join();
                    panic!("missing local output {expected:?}: {transcript:?}");
                }
            }
            master.write_all(input).unwrap();
        }
        let until = Instant::now() + Duration::from_secs(3);
        while !worker.is_finished() {
            if Instant::now() >= until {
                drop(master);
                let _ = worker.join();
                panic!("local choice did not finish: {transcript:?}");
            }
            // Continue consuming output while Terminal resets and closes the
            // slave. A PTY close may wait for its queued output to be drained.
            let mut fds = [PollFd::new(&master, PollFlags::IN)];
            poll(
                &mut fds,
                Some(&Timespec {
                    tv_sec: 0,
                    tv_nsec: 20_000_000,
                }),
            )
            .unwrap();
            let ready = fds[0].revents();
            if ready.contains(PollFlags::IN) && !ready.intersects(PollFlags::HUP | PollFlags::ERR) {
                let mut bytes = [0; 4096];
                let n = master.read(&mut bytes).unwrap();
                transcript.push_str(std::str::from_utf8(&bytes[..n]).unwrap());
            }
        }
        let (choice, visit) = worker.join().unwrap();
        (choice.unwrap(), visit, transcript)
    }
    #[test]
    fn main_mail_pty_renders_notices_and_keeps_enter_safe() {
        let (choice, _, text) = main_mail_pty(
            visit_mail::VisitMail::new(true),
            &[("LOCAL MAIL: notices off. O opens mail.\r\n", b"\r")],
        );
        assert_eq!(choice, b'B');
        assert!(text.contains("> [B] Back to the BBS"));
        assert!(text.contains("[N] Local notices"));
        assert!(text.contains("notices off. O opens mail."));
        assert!(!text.contains("E opens mail"));
    }
    #[test]
    fn main_mail_pty_n_redraws_unknown_and_resets_back_default() {
        let (choice, visit, text) = main_mail_pty(
            visit_mail::VisitMail::new(true),
            &[
                ("LOCAL / ENCRYPTED HOME MAIL", b"n"),
                ("Notices on; O unlocks manually.", b"\r"),
            ],
        );
        assert_eq!(choice, b'B');
        assert!(text.contains("LOCKED: unread unknown"));
        assert!(
            visit
                .notice(visit_mail::NoticeContext::Files)
                .unwrap()
                .contains("unread unknown")
        );
    }
    #[test]
    fn main_mail_pty_preserves_open_back_cancel_and_invalid_input() {
        for (input, expected) in [
            (b"o".as_slice(), b'O'),
            (b"B".as_slice(), b'B'),
            (b"\x03".as_slice(), b'B'),
            (b"x?\r".as_slice(), b'B'),
            (b"\x1b[A\r".as_slice(), b'O'),
            (b"\x1b[D\r".as_slice(), b'O'),
        ] {
            let (choice, _, _) = main_mail_pty(
                visit_mail::VisitMail::new(true),
                &[("O opens mail.\r\n", input)],
            );
            assert_eq!(choice, expected, "{input:?}");
        }
    }
    #[test]
    fn main_mail_pty_arrows_traverse_three_choices_and_toggle_drops_typeahead() {
        let (choice, visit, text) = main_mail_pty(
            visit_mail::VisitMail::new(true),
            &[
                ("O opens mail.\r\n", b"\x1b[B"),
                ("> [N] Local notices", b"\x1b[C"),
                ("> [O] Open encrypted home mail", b"\x1b[D"),
                ("> [N] Local notices", b"\rOy\r"),
                ("Notices on; O unlocks manually.", b"\t"),
                ("> [N] Local notices", b"\t"),
                ("> [O] Open encrypted home mail", b"\x1b[B"),
                ("> [B] Back to the BBS", b"\r"),
            ],
        );
        assert_eq!(choice, b'B');
        assert!(
            visit
                .notice(visit_mail::NoticeContext::Files)
                .unwrap()
                .contains("E unlocks manually")
        );
        assert!(!text.contains("open encrypted home mail while"));
    }
    #[test]
    fn main_mail_pty_shares_snapshot_with_files_and_opt_out_clears_it() {
        let mut visit = visit_mail::VisitMail::new(true);
        // Existing Files consent and an explicit successful lock feed this visit.
        visit.toggle();
        visit.record(Some(visit_mail::Counts {
            unread: Some(2),
            retained: 4,
            pending: 1,
        }));
        let (choice, visit, text) = main_mail_pty(
            visit,
            &[
                ("O opens mail; N turns notices off.", b"N"),
                ("notices off. O opens mail.", b"N"),
                ("Notices on; O unlocks manually.", b"b"),
            ],
        );
        assert_eq!(choice, b'B');
        assert!(text.contains("unread: 2"));
        assert!(text.contains("stale local snapshot"));
        let files = visit.notice(visit_mail::NoticeContext::Files).unwrap();
        assert!(files.contains("unread unknown"));
        assert!(!files.contains("unread: 2"));
        assert!(
            visit_mail::VisitMail::new(true)
                .notice(visit_mail::NoticeContext::MainMenu)
                .unwrap()
                .contains("notices off")
        );
    }
    #[test]
    fn files_mail_actions_are_local_configured_and_keep_classic_entries() {
        let off = Terminal::entries(&visit_mail::VisitMail::default());
        assert_eq!(
            off.iter().map(|(key, _)| *key).collect::<Vec<_>>(),
            b"ALUDIB"
        );
        let on = Terminal::entries(&visit_mail::VisitMail::new(true));
        assert!(on.contains(&(b'E', "Encrypted home mail")));
        assert!(on.contains(&(b'N', "Local mail notices")));
        assert_eq!(&on[..6], off.as_slice());
    }
    #[test]
    fn client_pty_preserves_geometry_and_owns_cloexec_descriptors() {
        use rustix::io::{FdFlags, fcntl_getfd};
        let (master, slave) = faction_client_pty::open(24, 80).unwrap();
        assert_eq!(termios::tcgetwinsize(&slave).unwrap().ws_col, 80);
        assert_eq!(termios::tcgetwinsize(&slave).unwrap().ws_row, 24);
        assert!(fcntl_getfd(&master).unwrap().contains(FdFlags::CLOEXEC));
        assert!(fcntl_getfd(&slave).unwrap().contains(FdFlags::CLOEXEC));
        assert!(faction_client_pty::open(0, 80).is_err());
    }
}
