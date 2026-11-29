use crate::{
    profile::Profile,
    stream::{Event, Filter, Recent},
};
use faction_files::invalid;
use rustix::{
    event::{PollFd, PollFlags, Timespec, poll},
    fs::{OFlags, fcntl_getfl, fcntl_setfl},
    termios,
};
use std::{
    fs::File,
    io::{self, Read, Write},
    os::fd::AsFd,
    process::{Child, Stdio},
    time::{Duration, Instant},
};
pub fn nonblock(f: impl AsFd) -> io::Result<()> {
    fcntl_setfl(&f, fcntl_getfl(&f)? | OFlags::NONBLOCK).map_err(Into::into)
}
pub fn wait(f: impl AsFd, event: PollFlags, deadline: Instant) -> io::Result<()> {
    let d = deadline
        .checked_duration_since(Instant::now())
        .ok_or_else(|| io::Error::from(io::ErrorKind::TimedOut))?;
    let mut p = [PollFd::new(&f, event)];
    let ts = Timespec {
        tv_sec: d.as_secs() as _,
        tv_nsec: i64::from(d.subsec_nanos()),
    };
    if poll(&mut p, Some(&ts))? == 0 || !p[0].revents().intersects(event | PollFlags::HUP) {
        return Err(invalid());
    }
    Ok(())
}
pub fn write_all(f: &mut (impl Write + AsFd), b: &[u8], deadline: Instant) -> io::Result<()> {
    let mut n = 0;
    while n < b.len() {
        wait(&*f, PollFlags::OUT, deadline)?;
        match f.write(&b[n..]) {
            Ok(0) => return Err(invalid()),
            Ok(k) => n += k,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => (),
            Err(e) => return Err(e),
        }
    }
    Ok(())
}
pub fn read_all(f: &mut (impl Read + AsFd), b: &mut [u8], deadline: Instant) -> io::Result<()> {
    let mut n = 0;
    while n < b.len() {
        wait(&*f, PollFlags::IN, deadline)?;
        match f.read(&mut b[n..]) {
            Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
            Ok(k) => n += k,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => (),
            Err(e) => return Err(e),
        }
    }
    Ok(())
}
pub struct Remote {
    pub child: Child,
    pub pty: File,
    pub filter: Filter,
    pub nonce: String,
    pub sequence: u32,
    pub namespace: String,
    pub native: bool,
    pub frames: Vec<Vec<String>>,
    pub mail_frames: Vec<faction_terminal::home_mail::Frame>,
    pub output: Vec<u8>,
    pub recent: Recent,
    notices: Notices,
    deferred_notices: Vec<Event>,
}
/// Only these fixed inert strings can be substituted into an untrusted slot.
#[derive(Clone, Copy, Default)]
pub enum LocalNotice {
    #[default]
    Unknown,
    #[cfg(any(feature = "network-mail", test))]
    NewlyRetained,
    #[cfg(any(feature = "network-mail", test))]
    Stale,
    #[cfg(any(feature = "network-mail", test))]
    Error,
    #[cfg(any(feature = "network-mail", test))]
    Stopping,
}
impl LocalNotice {
    fn text(self) -> &'static str {
        match self {
            Self::Unknown => "LOCAL MAIL: unread unknown.",
            #[cfg(any(feature = "network-mail", test))]
            Self::NewlyRetained => "LOCAL MAIL: newly retained here.",
            #[cfg(any(feature = "network-mail", test))]
            Self::Stale => "LOCAL MAIL: last check is stale.",
            #[cfg(any(feature = "network-mail", test))]
            Self::Error => "LOCAL MAIL: check incomplete/error.",
            #[cfg(any(feature = "network-mail", test))]
            Self::Stopping => "LOCAL MAIL: stopping; lock unconfirmed.",
        }
    }
}
#[derive(Clone, Default)]
struct Notices {
    enabled: bool,
    capability: bool,
    offered: bool,
    expected: Option<String>,
    bound: Option<(String, u32)>,
    awaiting_return: bool,
    status: LocalNotice,
}
impl Notices {
    fn validate(&mut self, event: &Event) -> io::Result<()> {
        use faction_terminal::{home_mail::Frame as Mail, notice::Frame};
        match event {
            Event::Notice(Frame::Capability) => {
                if !self.enabled || self.capability || self.expected.is_some() {
                    return Err(invalid());
                }
                self.capability = true;
            }
            Event::Mail(Mail::Offer) => {
                if self.expected.is_some() {
                    return Err(invalid());
                }
                self.offered = self.enabled && self.capability;
                self.capability = false;
                self.bound = None;
            }
            Event::Notice(Frame::Bound(n)) => {
                if self.expected.as_ref() != Some(n) || self.bound.is_some() {
                    return Err(invalid());
                }
                self.bound = Some((n.clone(), 0));
                self.awaiting_return = true;
            }
            Event::Mail(Mail::Returned(n)) if self.expected.is_some() => {
                if self.expected.as_ref() != Some(n) || !self.awaiting_return {
                    return Err(invalid());
                }
                self.expected = None;
                self.awaiting_return = false;
                self.offered = false;
            }
            Event::Notice(Frame::Slot(n, sequence)) => {
                if self.expected.is_some() || self.awaiting_return {
                    return Err(invalid());
                }
                let (token, previous) = self.bound.as_mut().ok_or_else(invalid)?;
                if token != n || previous.checked_add(1) != Some(*sequence) {
                    return Err(invalid());
                }
                *previous = *sequence;
                self.capability = false;
            }
            _ => {
                self.capability = false;
            }
        }
        Ok(())
    }
}
impl Drop for Remote {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
impl Remote {
    #[cfg(all(test, feature = "network-mail"))]
    pub(super) fn owned_child(child: Child, pty: File) -> Self {
        Self {
            child,
            pty,
            filter: Filter::default(),
            nonce: String::new(),
            sequence: 0,
            namespace: String::new(),
            native: false,
            frames: Vec::new(),
            mail_frames: Vec::new(),
            output: Vec::new(),
            recent: Recent::default(),
            notices: Notices::default(),
            deferred_notices: Vec::new(),
        }
    }
    pub fn start(p: &Profile, rows: u16, cols: u16, compact: bool) -> io::Result<Self> {
        let (master, slave) = faction_client_pty::open(rows, cols)?;
        let mut t = termios::tcgetattr(&slave)?;
        t.make_raw();
        termios::tcsetattr(&slave, termios::OptionalActions::Now, &t)?;
        let slave = File::from(slave);
        let child = p
            .ssh(false)
            .env(
                "TERM",
                if compact {
                    "faction-compact"
                } else {
                    "xterm-256color"
                },
            )
            .stdin(Stdio::from(slave.try_clone()?))
            .stdout(Stdio::from(slave.try_clone()?))
            .stderr(Stdio::from(slave))
            .spawn()?;
        let pty = File::from(master);
        nonblock(&pty)?;
        let mut seed = [0; 16];
        getrandom::fill(&mut seed).map_err(|_| invalid())?;
        let nonce = seed.iter().map(|b| format!("{b:02x}")).collect();
        Ok(Self {
            child,
            pty,
            filter: Filter::default(),
            nonce,
            sequence: 0,
            namespace: String::new(),
            native: false,
            frames: Vec::new(),
            mail_frames: Vec::new(),
            output: Vec::new(),
            recent: Recent::default(),
            notices: Notices::default(),
            deferred_notices: Vec::new(),
        })
    }
    pub fn send(&mut self, b: &[u8]) -> io::Result<()> {
        write_all(&mut self.pty, b, Instant::now() + Duration::from_secs(3))
    }
    pub fn enable_notices(&mut self) {
        self.notices.enabled = true;
        self.filter.notices_enabled = true;
    }
    pub fn notice_supported(&self) -> bool {
        self.notices.enabled && self.notices.offered
    }
    pub fn set_notice_status(&mut self, status: LocalNotice) {
        self.notices.status = status;
    }
    pub fn pump(&mut self) -> io::Result<()> {
        let mut b = [0; 4096];
        let n = match self.pty.read(&mut b) {
            Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(()),
            Err(e) => return Err(e),
        };
        self.accept(&b[..n])
    }
    fn accept(&mut self, bytes: &[u8]) -> io::Result<()> {
        // Parse the entire read before applying any event: malformed trailing
        // controls cannot be hidden by an otherwise valid acknowledgement.
        let mut events = std::mem::take(&mut self.deferred_notices);
        events.extend(self.filter.feed(bytes)?);
        let mut notices = self.notices.clone();
        for event in &events {
            notices.validate(event)?;
        }
        let text_bytes: usize = events
            .iter()
            .map(|event| match event {
                Event::Text(text) => text.len(),
                Event::Notice(faction_terminal::notice::Frame::Slot(..)) => {
                    self.notices.status.text().len()
                }
                _ => 0,
            })
            .sum();
        let frames = events
            .iter()
            .filter(|event| !matches!(event, Event::Text(_)))
            .count();
        if self.output.len() + text_bytes > 32768
            || self.frames.len() + self.mail_frames.len() + frames > 24
        {
            return Err(invalid());
        }
        if self.filter.control_pending()
            && events.iter().any(|event| matches!(event, Event::Notice(_)))
        {
            // A slot cannot escape a later control already started in its read.
            // Keep the same bounds and handshake deadline; ordinary pumping stays
            // nonblocking while a conforming peer completes the bounded tail.
            self.deferred_notices = events;
            return Ok(());
        }
        self.notices = notices;
        for event in events {
            match event {
                Event::Text(t) => {
                    self.recent.feed(&t);
                    if self.output.len() + t.len() > 32768 {
                        return Err(invalid());
                    }
                    self.output.extend(t);
                }
                Event::Frame(f) => self.frames.push(f),
                Event::Mail(frame) => {
                    // Only output following the acknowledgement may resume.
                    self.output.clear();
                    self.mail_frames.push(frame);
                }
                Event::Notice(faction_terminal::notice::Frame::Slot(..)) => self
                    .output
                    .extend_from_slice(self.notices.status.text().as_bytes()),
                Event::Notice(_) => (),
            }
        }
        Ok(())
    }
    // Complete only a control already started in the read containing an offer
    // or ACK. Its tail can contain additional controls, so callers still check
    // the full accumulated frame set. UTF-8 text fragments need no control wait.
    pub fn complete_mail_control_tail(&mut self, deadline: Instant) -> io::Result<()> {
        while self.filter.control_pending() {
            wait(&self.pty, PollFlags::IN, deadline)?;
            self.pump()?;
        }
        Ok(())
    }
    pub fn reset_mail_boundary(&mut self) {
        self.output.clear();
        self.filter.reset_boundary();
        self.deferred_notices.clear();
    }
    pub fn mail_exchange(
        &mut self,
        request: &faction_terminal::home_mail::Request,
    ) -> io::Result<()> {
        self.mail_exchange_until(request, None)
    }
    fn mail_exchange_until(
        &mut self,
        request: &faction_terminal::home_mail::Request,
        deadline: Option<Instant>,
    ) -> io::Result<()> {
        use faction_terminal::home_mail::{self, Frame, Request};
        if self.native || !self.frames.is_empty() || !self.mail_frames.is_empty() {
            return Err(invalid());
        }
        self.reset_mail_boundary();
        let negotiated = matches!(request, Request::Back(_)) && self.notice_supported();
        let mut line = if let Request::Back(nonce) = request
            && negotiated
        {
            self.notices.expected = Some(nonce.clone());
            self.notices.bound = None;
            faction_terminal::notice::encode_back(nonce).map_err(|_| invalid())?
        } else {
            if matches!(request, Request::Back(_)) {
                self.notices = Notices {
                    enabled: self.notices.enabled,
                    status: self.notices.status,
                    ..Notices::default()
                };
            }
            home_mail::encode_request(request).map_err(|_| invalid())?
        };
        line.push('\r');
        write_all(
            &mut self.pty,
            line.as_bytes(),
            deadline
                .unwrap_or_else(|| Instant::now() + Duration::from_secs(3))
                .min(Instant::now() + Duration::from_secs(3)),
        )?;
        // Preserve the ordinary MAIL1 budget: the single five-second receive
        // deadline starts after the bounded write, never again after Bound.
        let deadline = deadline.unwrap_or_else(|| Instant::now() + Duration::from_secs(5));
        let expected = match request {
            Request::Park(nonce) => Frame::Parked(nonce.clone()),
            Request::Back(nonce) => Frame::Returned(nonce.clone()),
        };
        loop {
            wait(&self.pty, PollFlags::IN, deadline)?;
            self.pump()?;
            if !self.frames.is_empty() {
                return Err(invalid());
            }
            if !self.mail_frames.is_empty() {
                if self.mail_frames.as_slice() != std::slice::from_ref(&expected) {
                    return Err(invalid());
                }
                if negotiated
                    && (self.notices.expected.is_some()
                        || self.notices.capability
                        || self.notices.offered
                        || self.notices.awaiting_return)
                {
                    return Err(invalid());
                }
                if self.filter.control_pending() {
                    // Keep the ACK queued and the original exchange deadline.
                    // The next read must validate its complete control tail.
                    continue;
                }
                self.mail_frames.clear();
                if matches!(request, Request::Park(_)) {
                    self.reset_mail_boundary();
                }
                return Ok(());
            }
        }
    }
    pub fn rpc(&mut self, fields: &[&str]) -> io::Result<Vec<Vec<String>>> {
        let result = self.rpc_inner(fields);
        if result
            .as_ref()
            .is_err_and(|e| e.kind() != io::ErrorKind::PermissionDenied)
        {
            self.native = false;
        }
        result
    }
    fn rpc_inner(&mut self, fields: &[&str]) -> io::Result<Vec<Vec<String>>> {
        self.frames.clear();
        self.output.clear();
        self.sequence = self.sequence.checked_add(1).ok_or_else(invalid)?;
        let seq = self.sequence.to_string();
        self.send(faction_files::native::command(&self.nonce, self.sequence, fields)?.as_bytes())?;
        let returning = fields == ["back"];
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut rows = Vec::new();
        let mut denied = false;
        loop {
            wait(&self.pty, PollFlags::IN, deadline)?;
            self.pump()?;
            if !self.mail_frames.is_empty() {
                return Err(invalid());
            }
            if !returning {
                self.output.clear();
            }
            for f in std::mem::take(&mut self.frames) {
                if f.len() < 3 || f[1] != self.nonce || f[2] != seq {
                    return Err(invalid());
                }
                match f[0].as_str() {
                    "row" if f.len() >= 4 && rows.len() < 20 => rows.push(f[3..].to_vec()),
                    "error" => denied = true,
                    "end" => {
                        return if denied {
                            Err(io::Error::new(
                                io::ErrorKind::PermissionDenied,
                                "file operation denied",
                            ))
                        } else {
                            Ok(rows)
                        };
                    }
                    "bye" => {
                        self.native = false;
                        return Ok(rows);
                    }
                    _ => return Err(invalid()),
                }
            }
        }
    }
}

#[cfg(test)]
mod home_mail_tests {
    use super::*;
    use faction_terminal::home_mail::{self, Frame, Request};
    fn remote() -> (Remote, File) {
        let (master, slave) = faction_client_pty::open(24, 80).unwrap();
        let mut mode = termios::tcgetattr(&slave).unwrap();
        mode.make_raw();
        termios::tcsetattr(&slave, termios::OptionalActions::Now, &mode).unwrap();
        let pty = File::from(master);
        nonblock(&pty).unwrap();
        (
            Remote {
                child: std::process::Command::new("true").spawn().unwrap(),
                pty,
                filter: Filter::default(),
                nonce: String::new(),
                sequence: 0,
                namespace: String::new(),
                native: false,
                frames: Vec::new(),
                mail_frames: Vec::new(),
                output: Vec::new(),
                recent: Recent::default(),
                notices: Notices::default(),
                deferred_notices: Vec::new(),
            },
            File::from(slave),
        )
    }
    fn frame(frame: Frame) -> String {
        home_mail::encode_frame(&frame).unwrap()
    }
    fn notice(payload: &str) -> String {
        format!("\x1b]7770;FACTION-NOTICE1;{payload}\x07")
    }
    #[test]
    fn notice_slots_preserve_exact_text_order_and_validate_whole_read_before_applying() {
        let (mut remote, _slave) = remote();
        remote.enable_notices();
        let n = "a".repeat(32);
        remote
            .accept(format!("{}{}", notice("cap"), frame(Frame::Offer)).as_bytes())
            .unwrap();
        assert!(remote.notice_supported());
        remote.mail_frames.clear();
        remote.notices.expected = Some(n.clone());
        remote
            .accept(
                format!(
                    "{}{}",
                    notice(&format!("bound;{n}")),
                    frame(Frame::Returned(n.clone()))
                )
                .as_bytes(),
            )
            .unwrap();
        remote.mail_frames.clear();
        remote.set_notice_status(LocalNotice::NewlyRetained);
        remote
            .accept(
                format!(
                    "before\x1b[s\x1b[1;1H{}\x1b[uafter",
                    notice(&format!("slot;{n};1"))
                )
                .as_bytes(),
            )
            .unwrap();
        assert_eq!(
            remote.output,
            format!(
                "before\x1b[s\x1b[1;1H{}\x1b[uafter",
                LocalNotice::NewlyRetained.text()
            )
            .as_bytes()
        );
        let before = remote.output.clone();
        for bad in [
            format!("slot;{n};1"),
            format!("slot;{};2", "b".repeat(32)),
            format!("slot;{n};3"),
        ] {
            assert!(
                remote
                    .accept(format!("unapplied{}", notice(&bad)).as_bytes())
                    .is_err()
            );
            assert_eq!(remote.output, before);
        }
        assert!(
            remote
                .accept(
                    format!(
                        "unapplied{}{}",
                        notice(&format!("slot;{n};2")),
                        notice("bound;x")
                    )
                    .as_bytes()
                )
                .is_err()
        );
        assert_eq!(remote.output, before);
        assert!(!remote.native);
        assert!(remote.namespace.is_empty());
    }
    #[test]
    fn default_client_ignores_capability_and_unbound_slot_never_inserts() {
        let (mut remote, _slave) = remote();
        remote
            .accept(format!("before{}after", notice("cap")).as_bytes())
            .unwrap();
        assert_eq!(remote.output, b"beforeafter");
        assert!(!remote.notice_supported());
        remote.enable_notices();
        assert!(
            remote
                .accept(notice(&format!("slot;{};1", "a".repeat(32))).as_bytes())
                .is_err()
        );
        assert_eq!(remote.output, b"beforeafter");
    }
    #[test]
    fn local_status_changes_are_inert_bounded_and_never_write_before_a_slot() {
        let (mut remote, _slave) = remote();
        for status in [
            LocalNotice::Unknown,
            LocalNotice::NewlyRetained,
            LocalNotice::Stale,
            LocalNotice::Error,
            LocalNotice::Stopping,
        ] {
            assert!(status.text().len() <= 39);
            assert!(
                status
                    .text()
                    .bytes()
                    .all(|b| b.is_ascii_graphic() || b == b' ')
            );
            remote.set_notice_status(status);
            assert!(remote.output.is_empty());
        }
    }
    fn bound_remote() -> (Remote, File) {
        let (mut r, slave) = remote();
        r.enable_notices();
        let n = "a".repeat(32);
        r.accept(format!("{}{}", notice("cap"), frame(Frame::Offer)).as_bytes())
            .unwrap();
        r.mail_frames.clear();
        r.notices.expected = Some(n.clone());
        r.accept(
            format!(
                "{}{}",
                notice(&format!("bound;{n}")),
                frame(Frame::Returned(n))
            )
            .as_bytes(),
        )
        .unwrap();
        r.mail_frames.clear();
        (r, slave)
    }
    #[test]
    fn notice_slot_waits_for_started_control_tail_before_applying_any_of_its_read() {
        let (mut remote, _slave) = bound_remote();
        let n = "a".repeat(32);
        remote
            .accept(
                format!(
                    "before{}after\x1b]7770;FACTION-NOTICE1;bound;bad",
                    notice(&format!("slot;{n};1"))
                )
                .as_bytes(),
            )
            .unwrap();
        assert!(
            remote.output.is_empty(),
            "slot escaped before its control tail validated"
        );
        assert!(remote.accept(b"\x07").is_err());
        assert!(remote.output.is_empty());
        let (mut remote, _slave) = bound_remote();
        remote
            .accept(format!("before{}\x1b[3", notice(&format!("slot;{n};1"))).as_bytes())
            .unwrap();
        assert!(remote.output.is_empty());
        remote.accept(b"1mafter").unwrap();
        assert_eq!(
            remote.output,
            format!("before{}\x1b[31mafter", LocalNotice::Unknown.text()).as_bytes()
        );
    }
    #[test]
    fn notice_insertion_and_deferred_controls_share_unchanged_output_and_control_caps() {
        let (mut remote, _slave) = bound_remote();
        let n = "a".repeat(32);
        remote.output = vec![b'x'; 32768 - LocalNotice::Unknown.text().len() + 1];
        let original = remote.output.clone();
        assert!(
            remote
                .accept(notice(&format!("slot;{n};1")).as_bytes())
                .is_err()
        );
        assert_eq!(remote.output, original);
        let (mut remote, _slave) = bound_remote();
        let controls = (1..=25)
            .map(|s| notice(&format!("slot;{n};{s}")))
            .collect::<String>();
        assert!(remote.accept(controls.as_bytes()).is_err());
        assert!(remote.output.is_empty());
    }
    #[test]
    fn fragmented_notice_binding_and_return_use_one_exchange_and_same_child() {
        let (mut remote, mut slave) = remote();
        remote.enable_notices();
        remote
            .accept(format!("{}{}", notice("cap"), frame(Frame::Offer)).as_bytes())
            .unwrap();
        remote.mail_frames.clear();
        let child = remote.child.id();
        let peer = std::thread::spawn(move || {
            let n = "a".repeat(32);
            let expected = format!("@NOTICE1 back {n}\r");
            let mut input = vec![0; expected.len()];
            slave.read_exact(&mut input).unwrap();
            assert_eq!(input, expected.as_bytes());
            for byte in format!(
                "{}{}MENU",
                notice(&format!("bound;{n}")),
                frame(Frame::Returned(n))
            )
            .bytes()
            {
                slave.write_all(&[byte]).unwrap();
            }
            std::thread::sleep(Duration::from_millis(30));
        });
        remote
            .mail_exchange(&Request::Back("a".repeat(32)))
            .unwrap();
        while remote.output.len() < 4 {
            wait(
                &remote.pty,
                PollFlags::IN,
                Instant::now() + Duration::from_secs(1),
            )
            .unwrap();
            remote.pump().unwrap();
        }
        assert_eq!(remote.output, b"MENU");
        assert_eq!(remote.child.id(), child);
        peer.join().unwrap();
    }
    #[test]
    fn advertised_broken_binding_does_not_fallback_and_uses_original_deadline() {
        for suffix in [
            frame(Frame::Returned("a".repeat(32))),
            notice(&format!("bound;{}", "b".repeat(32))),
            format!(
                "{}{}",
                notice(&format!("bound;{}", "a".repeat(32))),
                frame(Frame::Returned("b".repeat(32)))
            ),
            format!(
                "{}{}\x1b]7770;FACTION-NOTICE1;slot;bad",
                notice(&format!("bound;{}", "a".repeat(32))),
                frame(Frame::Returned("a".repeat(32)))
            ),
        ] {
            let (mut remote, mut slave) = remote();
            remote.enable_notices();
            remote
                .accept(format!("{}{}", notice("cap"), frame(Frame::Offer)).as_bytes())
                .unwrap();
            remote.mail_frames.clear();
            let (done, released) = std::sync::mpsc::channel();
            let peer = std::thread::spawn(move || {
                let expected = format!("@NOTICE1 back {}\r", "a".repeat(32));
                let mut input = vec![0; expected.len()];
                read_all(
                    &mut slave,
                    &mut input,
                    Instant::now() + Duration::from_secs(1),
                )
                .unwrap();
                assert_eq!(input, expected.as_bytes());
                slave.write_all(suffix.as_bytes()).unwrap();
                released.recv_timeout(Duration::from_secs(1)).unwrap();
                nonblock(&slave).unwrap();
                let mut extra = [0; 128];
                assert_eq!(
                    slave.read(&mut extra).unwrap_err().kind(),
                    io::ErrorKind::WouldBlock,
                    "unexpected fallback command"
                );
            });
            let start = Instant::now();
            assert!(
                remote
                    .mail_exchange_until(
                        &Request::Back("a".repeat(32)),
                        Some(start + Duration::from_millis(150))
                    )
                    .is_err()
            );
            assert!(start.elapsed() < Duration::from_secs(1));
            done.send(()).unwrap();
            peer.join().unwrap();
        }
    }
    #[test]
    fn mail_return_discards_pre_ack_text_and_keeps_post_ack_fifo() {
        let (mut remote, _slave) = remote();
        remote.accept(b"old buffered text").unwrap();
        let input = format!(
            "hostile pre-ack{}same menu",
            frame(Frame::Returned("a".repeat(32)))
        );
        remote.accept(input.as_bytes()).unwrap();
        assert_eq!(remote.output, b"same menu");
        assert_eq!(remote.mail_frames, [Frame::Returned("a".repeat(32))]);
        assert!(!remote.native);
        assert!(remote.namespace.is_empty());
    }
    #[test]
    fn mail_exchange_rejects_wrong_duplicate_and_trailing_controls() {
        for suffix in [
            frame(Frame::Returned("b".repeat(32))),
            format!(
                "{}{}",
                frame(Frame::Returned("a".repeat(32))),
                frame(Frame::Offer)
            ),
            format!(
                "{}\x1b]7770;FACTION-MAIL1;returned;bad\x07",
                frame(Frame::Returned("a".repeat(32)))
            ),
            format!(
                "{}{}",
                frame(Frame::Returned("a".repeat(32))),
                faction_files::native::frame(&["ready"]).unwrap()
            ),
        ] {
            let (mut remote, mut slave) = remote();
            let peer = std::thread::spawn(move || {
                let mut request = [0; 45];
                slave.read_exact(&mut request).unwrap();
                assert_eq!(
                    request.as_slice(),
                    format!("@MAIL1 back {}\r", "a".repeat(32)).as_bytes()
                );
                slave.write_all(suffix.as_bytes()).unwrap();
                std::thread::sleep(Duration::from_millis(30));
            });
            assert!(
                remote
                    .mail_exchange(&Request::Back("a".repeat(32)))
                    .is_err()
            );
            peer.join().unwrap();
        }
    }
    #[test]
    fn fragmented_mail_ack_returns_on_same_child_without_file_authority() {
        let (mut remote, mut slave) = remote();
        let child = remote.child.id();
        let peer = std::thread::spawn(move || {
            let mut request = [0; 45];
            slave.read_exact(&mut request).unwrap();
            assert_eq!(
                request.as_slice(),
                format!("@MAIL1 back {}\r", "a".repeat(32)).as_bytes()
            );
            let wire = format!("untrusted{}MENU", frame(Frame::Returned("a".repeat(32))));
            for byte in wire.bytes() {
                slave.write_all(&[byte]).unwrap();
            }
            std::thread::sleep(Duration::from_millis(30));
        });
        remote
            .mail_exchange(&Request::Back("a".repeat(32)))
            .unwrap();
        assert_eq!(remote.child.id(), child);
        // Later PTY reads belong to the resumed board as well; the ACK need
        // not share one read with the complete menu.
        let deadline = Instant::now() + Duration::from_secs(1);
        while remote.output.len() < 4 {
            wait(&remote.pty, PollFlags::IN, deadline).unwrap();
            remote.pump().unwrap();
        }
        assert_eq!(remote.output, b"MENU");
        assert!(remote.namespace.is_empty());
        assert_eq!(remote.sequence, 0);
        peer.join().unwrap();
    }
    #[test]
    fn matching_ack_waits_for_started_control_and_rejects_malformed_or_extra_tail() {
        for (start, end) in [
            (
                "\x1b]7770;FACTION-MAIL1;returned;bad".to_owned(),
                "\x07".to_owned(),
            ),
            (
                format!("\x1b]7770;FACTION-MAIL1;parked;{}", "a".repeat(32)),
                "\x07".to_owned(),
            ),
        ] {
            let (mut remote, mut slave) = remote();
            let peer = std::thread::spawn(move || {
                let mut request = [0; 45];
                slave.read_exact(&mut request).unwrap();
                slave
                    .write_all(
                        format!("{}{}", frame(Frame::Parked("a".repeat(32))), start).as_bytes(),
                    )
                    .unwrap();
                std::thread::sleep(Duration::from_millis(40));
                let _ = slave.write_all(end.as_bytes());
                std::thread::sleep(Duration::from_millis(40));
            });
            let result = remote.mail_exchange(&Request::Park("a".repeat(32)));
            peer.join().unwrap();
            assert!(
                result.is_err(),
                "park ACK bypassed an already-started trailing control"
            );
        }
    }
    #[test]
    fn returned_ack_preserves_legitimate_fragmented_ansi_and_utf8_output() {
        let (mut remote, mut slave) = remote();
        let peer = std::thread::spawn(move || {
            let mut request = [0; 45];
            slave.read_exact(&mut request).unwrap();
            slave
                .write_all(format!("{}\x1b[3", frame(Frame::Returned("a".repeat(32)))).as_bytes())
                .unwrap();
            std::thread::sleep(Duration::from_millis(40));
            slave.write_all(b"1mMENU\xc3").unwrap();
            std::thread::sleep(Duration::from_millis(40));
            slave.write_all(b"\xa9").unwrap();
            std::thread::sleep(Duration::from_millis(40));
        });
        remote
            .mail_exchange(&Request::Back("a".repeat(32)))
            .unwrap();
        assert!(
            remote.output.starts_with(b"\x1b[31mMENU"),
            "did not complete the started ANSI control"
        );
        let deadline = Instant::now() + Duration::from_secs(1);
        while !remote.output.ends_with("é".as_bytes()) {
            wait(&remote.pty, PollFlags::IN, deadline).unwrap();
            remote.pump().unwrap();
        }
        assert_eq!(remote.output, "\x1b[31mMENUé".as_bytes());
        peer.join().unwrap();
    }
    #[test]
    fn offer_tail_is_validated_before_dispatch_with_existing_deadline() {
        let (mut remote, mut slave) = remote();
        remote
            .accept(format!("{}\x1b]7770;FACTION-MAIL1;parked;bad", frame(Frame::Offer)).as_bytes())
            .unwrap();
        let peer = std::thread::spawn(move || {
            slave.write_all(b"\x07").unwrap();
            std::thread::sleep(Duration::from_millis(30));
        });
        assert!(
            remote
                .complete_mail_control_tail(Instant::now() + Duration::from_secs(1))
                .is_err()
        );
        peer.join().unwrap();
        let (mut remote, _slave) = self::remote();
        remote
            .accept(format!("{}\x1b[", frame(Frame::Offer)).as_bytes())
            .unwrap();
        assert!(
            remote
                .complete_mail_control_tail(Instant::now() - Duration::from_secs(1))
                .is_err()
        );
    }
    #[test]
    fn mail_and_files_share_existing_frame_and_output_limits() {
        let (mut remote, _slave) = remote();
        let native = faction_files::native::frame(&["ready"]).unwrap();
        remote.accept(native.repeat(23).as_bytes()).unwrap();
        remote.accept(frame(Frame::Offer).as_bytes()).unwrap();
        assert!(remote.accept(frame(Frame::Offer).as_bytes()).is_err());
        let (mut remote, _slave) = self::remote();
        remote.accept(&vec![b'x'; 32768]).unwrap();
        assert!(
            remote
                .accept(format!("x{}", frame(Frame::Offer)).as_bytes())
                .is_err()
        );
    }
}
