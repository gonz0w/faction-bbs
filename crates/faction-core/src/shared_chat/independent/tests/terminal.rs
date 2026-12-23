//! Two independent participants, synthetic service input, no listener.
use super::*;

#[test]
fn prompt_needs_a_live_preview_and_both_participants() {
    let mut a = Node::new(Side::Owner);
    let mut b = Node::new(Side::Subscriber);
    a.grant(true);
    b.grant(true);
    pair(&mut a, &mut b);
    let mut prompt = Interaction::new();
    assert!(matches!(
        prompt.submit(&mut a, "/shared"),
        Action::Notice(_)
    ));
    assert!(matches!(prompt.submit(&mut a, "no"), Action::Notice(_)));
    assert!(matches!(prompt.submit(&mut a, "JOIN"), Action::Notice(_)));
    assert!(!prompt.joined());
    assert!(matches!(
        prompt.submit(&mut a, "/shared"),
        Action::Notice(_)
    ));
    assert!(matches!(prompt.submit(&mut a, "JOIN"), Action::Notice(_)));
    assert!(prompt.joined());
    assert!(matches!(
        prompt.submit(&mut a, "no peer"),
        Action::Notice(_)
    ));
    a.private_only();
    b.private_only();
}

// Exercise the very same command routing as faction-pages without importing a
// second copy of core or exporting the synthetic service boundary.
type Event = WriteKey;
type Join = (); // LocalEndpoint retains the actual opaque join.
#[path = "../../../../../faction-pages/src/shared_chat/interaction.rs"]
mod interaction;
use interaction::{Action, Backend, Interaction};

impl Backend for Node {
    fn preview(&mut self) -> Option<Preview> {
        self.ep.preview(&mut self.board, &self.lease).ok()
    }
    fn decline(&mut self, _: Preview) {}
    fn confirm(&mut self, preview: Preview) -> Option<Join> {
        let ready = self
            .ep
            .confirm(&mut self.board, &self.lease, preview, "JOIN")
            .ok()?;
        self.control = Some(ready);
        Some(())
    }
    fn validate(&mut self, _: &Join) -> bool {
        self.ep
            .participant(&mut self.board, &self.lease, false)
            .is_ok()
    }
    fn leave(&mut self, _: &Join) {
        self.control = self.ep.leave(&mut self.board, &self.lease).ok();
    }
    fn send(&mut self, _: &Join, body: &str) -> Option<Event> {
        self.queue(body).ok()
    }
}

use rustix::termios::{QueueSelector, tcdrain, tcflush, tcgetwinsize};
use std::{
    env,
    fs::File,
    io::{IsTerminal, Read, Write},
};
use wire::{checked, control_line, server_line, wire_pair};

struct Terminal {
    node: Node,
    prompt: Interaction,
    tty: File,
    ansi: bool,
    draft: String,
    marker: &'static str,
    request: i64,
    interrupt_preview: bool,
}

impl Terminal {
    fn new(side: Side, device: &str, marker: &'static str) -> Self {
        let tty = File::options()
            .read(true)
            .write(true)
            .open(env::var(device).unwrap())
            .unwrap();
        assert!(tty.is_terminal());
        let mut node = Node::new(side);
        node.grant(true);
        let draft = marker.to_owned();
        let mut terminal = Self {
            node,
            prompt: Interaction::new(),
            tty,
            draft,
            marker,
            request: 2,
            interrupt_preview: false,
            ansi: env::var("ENDPOINT_MODE").unwrap() == "ansi",
        };
        terminal.draw("");
        terminal
    }

    fn draw(&mut self, notice: &str) {
        let size = tcgetwinsize(&self.tty).unwrap();
        assert_eq!((size.ws_col, size.ws_row), (40, 18));
        if self.ansi {
            self.tty.write_all(b"\x1b[2J\x1b[H").unwrap();
        }
        assert!(notice.is_ascii());
        for line in notice.lines() {
            for row in line.as_bytes().chunks(39) {
                self.tty.write_all(row).unwrap();
                self.tty.write_all(b"\r\n").unwrap();
                if std::mem::take(&mut self.interrupt_preview) {
                    assert!(matches!(self.prompt.state, interaction::State::Confirm(_)));
                    // Inject cancellation between rows. Consume the pending
                    // preview before displaying any further command prompt.
                    assert!(matches!(
                        self.prompt.submit(&mut self.node, ""),
                        Action::Notice(_)
                    ));
                    self.tty.write_all(b"Preview interrupted\r\n").unwrap();
                    self.tty
                        .write_all(self.prompt.label().unwrap().as_bytes())
                        .unwrap();
                    return;
                }
            }
        }
        if matches!(self.prompt.state, interaction::State::Confirm(_)) {
            tcdrain(&self.tty).unwrap();
            tcflush(&self.tty, QueueSelector::IFlush).unwrap();
        }
        self.tty
            .write_all(self.prompt.label().unwrap_or("chat[#shared]> ").as_bytes())
            .unwrap();
    }

    // Read one byte at a time. Never carry buffered answers across a preview.
    // The runner bounds every interaction and owns both terminals.
    fn step(&mut self) -> Option<WriteKey> {
        // The script supplies short ASCII lines in both modes. Do not
        // interpret editing or escape sequences as member commands here.
        let mut input = String::new();
        loop {
            let mut byte = [0];
            self.tty.read_exact(&mut byte).unwrap();
            match byte[0] {
                b'\n' => break,
                3 => {
                    assert!(matches!(self.prompt.state, interaction::State::Confirm(_)));
                    input.clear();
                    break;
                }
                32..=126 if input.len() < 768 => input.push(char::from(byte[0])),
                _ => panic!("invalid fixture input"),
            }
        }
        let notice = match self.prompt.submit(&mut self.node, &input) {
            Action::Notice(message) => message,
            Action::Poll => {
                let line = self.node.poll().unwrap();
                let display = format!("{}: {}", line.origin, line.body);
                assert!(display.bytes().all(|b| (32..=126).contains(&b)));
                display
            }
            Action::Send(key) => {
                self.draw("Queued");
                return Some(key);
            }
            Action::Local if input == "/local" => {
                assert_eq!(self.draft, self.marker);
                "Local draft restored".into()
            }
            Action::Local => {
                let mut body = std::mem::take(&mut self.draft);
                body.push_str(&input);
                assert_eq!(body, format!("{} kept", self.marker));
                self.node
                    .board
                    .chat_send(
                        &self.node.lease,
                        "#shared",
                        self.request,
                        &body,
                        ChatKind::Say,
                    )
                    .unwrap();
                "Local sent".into()
            }
            Action::Quit => panic!("unexpected exit"),
        };
        self.draw(&notice);
        None
    }

    fn no_text(&mut self) {
        assert!(self.step().is_none());
        assert!(self.node.control.is_none());
    }

    fn join(&mut self, account: &str) -> String {
        self.no_text();
        assert!(self.step().is_none());
        assert!(self.prompt.joined());
        control_line(account, &self.node.control.take().unwrap())
    }

    fn ready(&mut self, line: &str) {
        self.node
            .ep
            .ready(checked(&self.node, line).unwrap())
            .unwrap();
    }

    fn send(&mut self, account: &str) -> String {
        let key = self.step().unwrap();
        let mut bytes = Vec::new();
        assert_eq!(
            self.node
                .attempt(&key, |_| Err(std::io::ErrorKind::WouldBlock.into()))
                .unwrap(),
            WriteProgress::Pending
        );
        assert_eq!(
            self.node
                .attempt(&key, |data| {
                    bytes.extend_from_slice(data);
                    Ok(data.len())
                })
                .unwrap(),
            WriteProgress::Complete
        );
        assert!(self.node.attempt(&key, |_| panic!("replay")).is_err());
        server_line(account, std::str::from_utf8(&bytes).unwrap())
    }

    fn receive(&mut self, line: &str) {
        self.node
            .receive(checked(&self.node, line).unwrap())
            .unwrap();
        self.no_text();
        assert!(self.node.poll().is_err());
    }
}

#[test]
#[ignore = "requires two disposable PTYs from tools/smoke_endpoint_chat.py"]
fn two_terminals() {
    let mut a = Terminal::new(Side::Owner, "OWNER_PTY", "DRAFT-A");
    let mut b = Terminal::new(Side::Subscriber, "SUBSCRIBER_PTY", "DRAFT-B");
    assert_ne!(a.node._temp.0, b.node._temp.0);
    wire_pair(&mut a.node, &mut b.node);
    for _ in 0..5 {
        a.no_text();
    }
    a.interrupt_preview = true;
    a.no_text();
    a.no_text();
    b.ready(&a.join("blackbbs"));
    a.no_text();
    a.ready(&b.join("vaultbbs"));
    b.receive(&a.send("blackbbs"));
    a.receive(&b.send("vaultbbs"));

    for reason in ["part", "revoke", "loss", "withdraw", "expiry", "lease"] {
        a.node.ep.disconnect();
        b.node.ep.disconnect();
        wire_pair(&mut a.node, &mut b.node);
        a.no_text();
        b.ready(&a.join("blackbbs"));
        b.no_text();
        a.ready(&b.join("vaultbbs"));
        let key = a.step().unwrap();
        assert_eq!(
            a.node.attempt(&key, |_| Ok(7)).unwrap(),
            WriteProgress::Pending
        );
        assert_eq!(
            a.node
                .attempt(&key, |_| Err(std::io::ErrorKind::WouldBlock.into()))
                .unwrap(),
            WriteProgress::Pending
        );
        a.no_text();
        match reason {
            "part" => {
                assert!(a.step().is_none());
                let line = control_line("blackbbs", &a.node.control.take().unwrap());
                b.node
                    .ep
                    .withdrawn(checked(&b.node, &line).unwrap())
                    .unwrap();
                a.no_text();
            }
            "revoke" => {
                a.node.grant(false);
                a.node.grant(true);
            }
            "loss" => a.node.ep.disconnect(),
            "withdraw" => {
                let message = b.node.ep.withdraw(&mut b.node.board, &b.node.root).unwrap();
                let line = control_line("vaultbbs", &message);
                a.node
                    .ep
                    .withdrawn(checked(&a.node, &line).unwrap())
                    .unwrap();
            }
            "expiry" => a.node.age_write(),
            "lease" => {
                a.node.private_only();
                a.node.board.chat_close(&a.node.lease).unwrap();
            }
            _ => unreachable!(),
        }
        assert!(a.node.attempt(&key, |_| panic!("stale write")).is_err());
        assert!(b.node.poll().is_err());
        if reason == "lease" {
            a.node.lease = a.node.board.chat_open(&a.node.member).unwrap();
            a.node.board.chat_join(&a.node.lease, "#shared").unwrap();
            a.request = 1;
        } else {
            a.node.private_only();
        }
        b.node.private_only();
    }
    // The peer observes a transport close, never the remote lease table.
    b.node.ep.disconnect();
    for terminal in [&mut a, &mut b] {
        terminal.no_text();
        terminal.no_text();
        terminal.no_text();
        let page = terminal
            .node
            .board
            .chat_read(&terminal.node.lease, "#shared", 0)
            .unwrap();
        let bodies: Vec<_> = page.messages.iter().map(|m| m.body.as_str()).collect();
        if terminal.request == 1 {
            assert_eq!(bodies, ["DRAFT-A kept"]);
        } else {
            assert_eq!(bodies, ["private only", "DRAFT-B kept"]);
        }
    }
}

// The live fixture borrows the gate's current node for each command. It
// must not create a second board or issue its own membership assertions.
pub(super) struct LivePrompt {
    prompt: Interaction,
    tty: File,
    ansi: bool,
}

impl LivePrompt {
    pub(super) fn open() -> Self {
        let tty = File::options()
            .read(true)
            .write(true)
            .open(env::var("ENDPOINT_PTY").unwrap())
            .unwrap();
        assert!(tty.is_terminal());
        let size = tcgetwinsize(&tty).unwrap();
        assert_eq!((size.ws_col, size.ws_row), (40, 18));
        let mut p = Self {
            prompt: Interaction::new(),
            tty,
            ansi: env::var("ENDPOINT_MODE").unwrap() == "ansi",
        };
        p.draw("");
        p
    }

    fn draw(&mut self, notice: &str) {
        if self.ansi {
            self.tty.write_all(b"\x1b[2J\x1b[H").unwrap();
        }
        for line in notice.lines() {
            assert!(line.bytes().all(|b| (32..=126).contains(&b)));
            for row in line.as_bytes().chunks(39) {
                self.tty.write_all(row).unwrap();
                self.tty.write_all(b"\r\n").unwrap();
            }
        }
        if matches!(self.prompt.state, interaction::State::Confirm(_)) {
            tcdrain(&self.tty).unwrap();
            tcflush(&self.tty, QueueSelector::IFlush).unwrap();
        }
        self.tty
            .write_all(self.prompt.label().unwrap_or("chat[#shared]> ").as_bytes())
            .unwrap();
    }

    pub(super) fn step(&mut self, node: &mut Node) -> Option<WriteKey> {
        let mut input = String::new();
        loop {
            let mut byte = [0];
            self.tty.read_exact(&mut byte).unwrap();
            match byte[0] {
                b'\n' => break,
                32..=126 if input.len() < 64 => input.push(char::from(byte[0])),
                _ => panic!("invalid fixture input"),
            }
        }
        match self.prompt.submit(node, &input) {
            Action::Notice(message) => self.draw(&message),
            Action::Send(key) => {
                self.draw("Queued");
                return Some(key);
            }
            Action::Poll => {
                let line = node.poll().unwrap();
                self.draw(&format!("{}: {}", line.origin, line.body));
            }
            _ => panic!("unexpected live command"),
        }
        None
    }
}
