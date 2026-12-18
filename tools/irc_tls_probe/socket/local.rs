//! Isolated #489 adapter: real local Board work; never a product service.
use faction_core::{Board, ChatKind, ChatLease, Status, request_id};
use faction_terminal::{LineEditor, LineEvent};
use rustix::event::{PollFd, PollFlags};
use rustix::fs::{Mode, OFlags, open};
use std::{
    env, fs,
    fs::File,
    io::{self, IsTerminal, Read, Write},
    path::PathBuf,
    time::Instant,
};

const CHANNEL: &str = "#local";
const QUEUE: usize = 8192;
struct Terminal {
    tty: Option<File>,
    editor: LineEditor,
    lease: ChatLease,
    ansi: bool,
    cursor: i64,
    request: i64,
    sent: usize,
    received_peer: usize,
    private: bool,
    output: Vec<u8>,
}
impl Terminal {
    fn emit(&mut self, text: &str) {
        let line = if self.ansi {
            format!("\r\x1b[2K{text}\r\n")
        } else {
            format!("{text}\r\n")
        };
        assert!(
            self.output.len() + line.len() <= QUEUE,
            "local output budget"
        );
        self.output.extend_from_slice(line.as_bytes());
    }
    fn flush(&mut self) {
        if self.output.is_empty() {
            return;
        }
        match self.tty.as_mut().unwrap().write(&self.output) {
            Ok(0) => panic!("local terminal closed"),
            Ok(n) => {
                self.output.drain(..n);
            }
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
                ) =>
            {
                ()
            }
            Err(e) => panic!("local write: {e}"),
        }
    }
}
/// Setup is deliberately outside the timed TLS scheduling interval.
pub(crate) struct Sessions {
    board: Option<Board>,
    terminals: [Terminal; 2],
    path: PathBuf,
    sweeps: usize,
}
impl Sessions {
    pub(crate) fn new() -> Self {
        assert_eq!(fs::read(env::temp_dir().join("OWNED")).unwrap(), b"489\n");
        let path = env::temp_dir().join("local489");
        assert!(!path.exists(), "fixture must be fresh");
        let mut board = Board::open(&path).unwrap();
        let secret = request_id().unwrap();
        board.bootstrap("sysop", &secret).unwrap();
        let root = board.authenticate("sysop", &secret).unwrap();
        board.chat_create(&root, CHANNEL, true).unwrap();
        let mut make = |i: usize| {
            let member = ["alice", "bob"][i];
            board.register(member, &secret).unwrap();
            board.set_status(&root, member, Status::Approved).unwrap();
            let session = board.authenticate(member, &secret).unwrap();
            let lease = board.chat_open(&session).unwrap();
            board.chat_allow(&root, CHANNEL, member, true).unwrap();
            board.chat_join(&lease, CHANNEL).unwrap();
            let private = ["#a", "#b"][i];
            board.chat_create(&root, private, true).unwrap();
            board.chat_allow(&root, private, member, true).unwrap();
            board.chat_join(&lease, private).unwrap();
            let device = env::var(["OWNER_PTY", "SUBSCRIBER_PTY"][i]).unwrap();
            let fd = open(
                device.as_str(),
                OFlags::RDWR | OFlags::NOCTTY | OFlags::NONBLOCK | OFlags::CLOEXEC,
                Mode::empty(),
            )
            .unwrap();
            let tty = File::from(fd);
            assert!(tty.is_terminal());
            Terminal {
                tty: Some(tty),
                editor: LineEditor::default(),
                lease,
                ansi: i == 1,
                cursor: 0,
                request: 0,
                sent: 0,
                received_peer: 0,
                private: false,
                output: Vec::new(),
            }
        };
        let terminals = [make(0), make(1)];
        for (i, t) in terminals.iter().enumerate() {
            assert!(board.chat_join(&t.lease, ["#b", "#a"][i]).is_err());
            assert!(board.chat_read(&t.lease, ["#b", "#a"][i], 0).is_err());
        }
        let mut s = Self {
            board: Some(board),
            terminals,
            path,
            sweeps: 0,
        };
        for t in &mut s.terminals {
            t.emit("READY");
            t.flush();
        }
        s
    }
    pub(crate) fn interests(&self) -> [PollFd<'_>; 2] {
        self.terminals.each_ref().map(|t| {
            let interest = if t.output.is_empty() {
                PollFlags::IN
            } else {
                PollFlags::OUT
            };
            PollFd::new(t.tty.as_ref().unwrap(), interest)
        })
    }
    pub(crate) fn step(&mut self, events: [PollFlags; 2]) {
        self.sweeps += 1;
        let board = self.board.as_mut().expect("finished sessions");
        for (i, t) in self.terminals.iter_mut().enumerate() {
            // Fixed bytes and one bounded Board page per sweep; never wait for readiness.
            let mut input = [0; 64];
            assert!(!events[i].intersects(PollFlags::ERR | PollFlags::HUP | PollFlags::NVAL));
            if events[i].contains(PollFlags::OUT) {
                t.flush();
            }
            let n = if events[i].contains(PollFlags::IN) {
                match t.tty.as_mut().unwrap().read(&mut input) {
                    Ok(0) => panic!("local input closed"),
                    Ok(n) => n,
                    Err(e)
                        if matches!(
                            e.kind(),
                            io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
                        ) =>
                    {
                        0
                    }
                    Err(e) => panic!("local read: {e}"),
                }
            } else {
                0
            };
            assert!(t.editor.expire(Instant::now()).is_none());
            for byte in &input[..n] {
                if let Some(event) = t.editor.feed(*byte, Instant::now()) {
                    let LineEvent::Submit(line) = event else {
                        panic!("discarded local input")
                    };
                    if let Some(body) = line.strip_prefix("/private ") {
                        assert!(!t.private);
                        assert_eq!(body, ["PRIVATE-A", "PRIVATE-B"][i]);
                        t.request += 1;
                        board
                            .chat_send(&t.lease, ["#a", "#b"][i], t.request, body, ChatKind::Say)
                            .unwrap();
                        let page = board.chat_read(&t.lease, ["#a", "#b"][i], 0).unwrap();
                        assert_eq!(page.messages.len(), 1);
                        assert_eq!(page.messages[0].body, body);
                        t.private = true;
                        t.emit(body);
                    } else if let Some(body) = line.strip_prefix("/say ") {
                        assert!(valid_marker(body, i));
                        t.request += 1;
                        board
                            .chat_send(&t.lease, CHANNEL, t.request, body, ChatKind::Say)
                            .unwrap();
                        t.sent += 1;
                    } else {
                        assert_eq!(line, "/poll");
                    }
                }
            }
            if n > 0 && t.ansi && !t.editor.text().is_empty() {
                t.emit(&format!("draft> {}", t.editor.viewport(60)));
            }
            let page = board.chat_read(&t.lease, CHANNEL, t.cursor).unwrap();
            assert!(!page.gap, "local reader fell behind");
            t.cursor = page.cursor;
            for message in page.messages {
                assert!(valid_marker(&message.body, 0) || valid_marker(&message.body, 1));
                if valid_marker(&message.body, 1 - i) {
                    t.received_peer += 1;
                }
                t.emit(&message.body);
            }
        }
    }
    pub(crate) fn finish(&mut self) {
        assert!(self.sweeps >= 8, "no local scheduling");
        let board = self.board.as_mut().unwrap();
        for (i, t) in self.terminals.iter_mut().enumerate() {
            assert!(
                t.private && t.sent >= 8 && t.received_peer >= 8,
                "no real cross-session activity"
            );
            assert!(t.editor.text().is_empty(), "unfinished local draft");
            assert!(board.chat_read(&t.lease, ["#b", "#a"][i], 0).is_err());
            board.chat_close(&t.lease).unwrap();
            assert!(board.chat_read(&t.lease, CHANNEL, 0).is_err());
            t.emit("CLOSED");
            t.flush();
            assert!(t.output.is_empty(), "undrained local output");
            drop(t.tty.take());
        }
        drop(self.board.take());
        fs::remove_dir_all(&self.path).unwrap();
        assert!(!self.path.exists());
    }
}
fn valid_marker(body: &str, side: usize) -> bool {
    body.strip_prefix(["LOCAL-A-", "LOCAL-B-"][side])
        .is_some_and(|n| !n.is_empty() && n.len() <= 5 && n.bytes().all(|b| b.is_ascii_digit()))
}
#[cfg(test)]
mod contract_tests {
    #[test]
    fn bounded_local_markers() {
        assert!(super::valid_marker("LOCAL-A-42", 0));
        for bad in [
            "PRIVATE-A",
            "LOCAL-B-42",
            "LOCAL-A-",
            "LOCAL-A-123456",
            "LOCAL-A-1\nPASS",
        ] {
            assert!(!super::valid_marker(bad, 0));
        }
    }
}
