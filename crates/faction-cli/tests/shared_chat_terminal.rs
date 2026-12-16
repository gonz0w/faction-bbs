//! Test-only adapter. Launch through tools/smoke_shared_chat.py with two owned PTYs.
#![forbid(unsafe_code)]

use faction_core::shared_chat::{Event, SharedChat, Side};
use faction_core::{Board, ChatCommand, ChatKind, ChatLease, Session, Status, request_id};
use faction_pages::shared_chat::{Action, Prompt};
use faction_terminal::{LINE_BYTES, LineEditor, LineEvent};
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::termios::tcgetwinsize;
use std::{
    env, fs,
    fs::File,
    io::{self, IsTerminal, Read, Write},
    time::{Duration, Instant},
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const CHANNEL: &str = "#shared";

struct Terminal {
    tty: File,
    ansi: bool,
    open: bool,
    board: Board,
    root: Session,
    lease: ChatLease,
    observer: ChatLease,
    prompt: Prompt,
    local: LineEditor,
    shared: LineEditor,
    pending: Option<Event>,
    marker: &'static str,
}

impl Terminal {
    fn new(side: Side, ansi: bool) -> Result<Self> {
        let (name, device, marker) = match side {
            Side::Owner => ("blackout", "OWNER_PTY", "PRIVATE-A"),
            Side::Subscriber => ("vault", "SUBSCRIBER_PTY", "PRIVATE-B"),
        };
        let tty = File::options()
            .read(true)
            .write(true)
            .open(env::var(device)?)?;
        assert!(tty.is_terminal());
        let mut board = Board::open(&env::temp_dir().join(name))?;
        let secret = request_id()?;
        board.bootstrap("sysop", &secret)?;
        let root = board.authenticate("sysop", &secret)?;
        board.register("raven", &secret)?;
        board.set_status(&root, "raven", Status::Approved)?;
        let member = board.authenticate("raven", &secret)?;
        let lease = board.chat_open(&member)?;
        board.chat_create(&root, CHANNEL, true)?;
        board.chat_allow(&root, CHANNEL, "raven", true)?;
        board.chat_join(&lease, CHANNEL)?;
        // Rejoining advances the member's private history floor. Keep a
        // separate local witness from before the first send through teardown.
        let observer = board.chat_open(&root)?;
        board.chat_join(&observer, CHANNEL)?;
        Ok(Self {
            tty,
            ansi,
            open: true,
            board,
            root,
            lease,
            observer,
            prompt: Prompt::new(side),
            local: LineEditor::default(),
            shared: LineEditor::default(),
            pending: None,
            marker,
        })
    }

    fn close(&mut self, chat: &mut SharedChat) -> Result<()> {
        self.prompt.exit(&mut self.board, &self.lease, chat);
        self.pending = None;
        let history = self.board.chat_read(&self.observer, CHANNEL, 0)?;
        assert!(history.messages.len() == 1 && history.messages[0].body == self.marker);
        self.board.chat_leave_all(&self.lease)?;
        self.open = false;
        self.line("Chat closed")
    }

    fn line(&mut self, text: &str) -> Result<()> {
        if self.ansi {
            write!(self.tty, "\r\x1b[2K{}\r\n", text.replace('\n', "\r\n"))?;
        } else {
            writeln!(self.tty, "{text}")?;
        }
        Ok(())
    }

    fn editor(&mut self) -> &mut LineEditor {
        if self.prompt.label().is_some() {
            &mut self.shared
        } else {
            &mut self.local
        }
    }

    fn draw(&mut self) -> Result<()> {
        if !self.open {
            return Ok(());
        }
        let label = self.prompt.label().unwrap_or("chat[#shared]> ");
        if self.ansi {
            let width =
                usize::from(tcgetwinsize(&self.tty)?.ws_col).saturating_sub(label.len() + 2);
            let editor = if self.prompt.label().is_some() {
                &self.shared
            } else {
                &self.local
            };
            write!(self.tty, "\r\x1b[2K{label}{}", editor.viewport(width))?;
        } else {
            write!(self.tty, "{label}")?;
        }
        Ok(())
    }

    fn receive(&mut self, chat: &mut SharedChat, event: Event) -> Result<()> {
        let line = self
            .prompt
            .receive(&mut self.board, &self.lease, chat, event);
        if !self.prompt.joined() {
            self.shared.clear();
        }
        self.line(&line)
    }

    fn submit(&mut self, chat: &mut SharedChat, peer: &mut Terminal, input: &str) -> Result<()> {
        let action = self
            .prompt
            .submit(&mut self.board, &self.lease, chat, input);
        if !self.prompt.joined() {
            self.pending = None;
            self.shared.clear();
        }
        match action {
            Action::Quit => self.close(chat)?,
            Action::Notice(msg) => self.line(&msg)?,
            Action::Local if input == "/local" => (),
            Action::Local => match ChatCommand::parse(input)? {
                ChatCommand::Quit => self.close(chat)?,
                ChatCommand::Join(CHANNEL) => {
                    self.board.chat_join(&self.lease, CHANNEL)?;
                    self.line("Local channel")?;
                }
                ChatCommand::Say(text) => {
                    assert!(text == self.marker);
                    self.board
                        .chat_send(&self.lease, CHANNEL, 1, text, ChatKind::Say)?;
                    self.line("Local sent")?;
                }
                _ => return Err("unexpected local command".into()),
            },
            Action::Poll => {
                if let Some(event) = self.pending.take() {
                    self.receive(chat, event)?;
                }
            }
            Action::Send(event) => {
                if peer.ansi {
                    peer.receive(chat, event)?;
                    peer.draw()?;
                } else {
                    // One synchronous in-flight test line. Never retain a backlog.
                    assert!(peer.pending.replace(event).is_none());
                }
                self.line("Handed off")?;
            }
        }
        Ok(())
    }

    fn step(&mut self, chat: &mut SharedChat, peer: &mut Terminal, ready: bool) -> Result<()> {
        if !self.open {
            return Ok(());
        }
        if self.ansi {
            let size = tcgetwinsize(&self.tty)?;
            if !matches!((size.ws_col, size.ws_row), (40..=240, 18..=100)) {
                return self.close(chat);
            }
        }
        if !ready {
            if self.ansi && self.editor().expire(Instant::now()).is_some() {
                self.line("Input discarded")?;
                self.draw()?;
            }
            return Ok(());
        }
        let mut bytes = [0; LINE_BYTES + 2];
        let len = self.tty.read(&mut bytes)?;
        if len == 0 {
            return self.close(chat);
        }
        if self.ansi {
            for &byte in &bytes[..len] {
                match self.editor().feed(byte, Instant::now()) {
                    Some(LineEvent::Cancel) => return self.close(chat),
                    Some(LineEvent::Discarded) => self.line("Input discarded")?,
                    Some(LineEvent::Submit(input)) => {
                        self.submit(chat, peer, &input)?;
                        if !self.open {
                            return Ok(());
                        }
                    }
                    None => (),
                }
            }
        } else {
            // Canonical PTY reads one complete line. Fail closed on truncation.
            let input = std::str::from_utf8(&bytes[..len])?
                .strip_suffix('\n')
                .ok_or("incomplete line")?;
            if input.len() > LINE_BYTES {
                return self.close(chat);
            }
            self.submit(chat, peer, input)?;
        }
        self.draw()
    }
}

fn bind(chat: &mut SharedChat, a: &mut Terminal, b: &mut Terminal) -> Result<()> {
    let offer = chat.offer(
        &mut a.board,
        &a.root,
        &b.board,
        "blackout",
        "vault",
        CHANNEL,
    )?;
    chat.accept(&mut b.board, &b.root, offer)?;
    Ok(())
}

#[test]
fn ordinary_chat_has_no_shared_action() {
    assert!(ChatCommand::parse("/shared").is_err());
    assert!(matches!(
        ChatCommand::parse("/join #shared"),
        Ok(ChatCommand::Join(CHANNEL))
    ));
}

#[test]
#[ignore = "requires two disposable PTYs from tools/smoke_shared_chat.py"]
fn two_terminals() -> Result<()> {
    assert!(fs::read(env::temp_dir().join("OWNED"))? == b"478\n");
    let ansi = match env::var("CHAT_MODE")?.as_str() {
        "ansi" => true,
        "plain" => false,
        _ => return Err("unknown mode".into()),
    };
    let mut chat = SharedChat::new()?;
    let mut a = Terminal::new(Side::Owner, ansi)?;
    let mut b = Terminal::new(Side::Subscriber, ansi)?;
    bind(&mut chat, &mut a, &mut b)?;
    for (side, term) in [(Side::Owner, &mut a), (Side::Subscriber, &mut b)] {
        chat.set_eligibility(side, &mut term.board, &term.root, "raven", true)?;
        term.draw()?;
    }
    let admin = io::stdin();
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(45) {
        let mut fds = [
            PollFd::new(&admin, PollFlags::IN),
            PollFd::new(&a.tty, PollFlags::IN),
            PollFd::new(&b.tty, PollFlags::IN),
        ];
        poll(
            &mut fds,
            Some(&Timespec {
                tv_sec: 0,
                tv_nsec: 100_000_000,
            }),
        )?;
        let [control, left, right] = fds.map(|fd| !fd.revents().is_empty());
        a.step(&mut chat, &mut b, left)?;
        b.step(&mut chat, &mut a, right)?;
        if !control {
            continue;
        }
        let mut key = [0];
        admin.lock().read_exact(&mut key)?;
        match key[0] {
            b'r' => bind(&mut chat, &mut a, &mut b)?,
            b'd' => chat.disconnect()?,
            b'p' => {
                assert!(a.prompt.label().is_none() && a.ansi);
                a.submit(&mut chat, &mut b, "/shared")?;
                a.draw()?;
            }
            k @ (b'k' | b'g') => {
                chat.set_eligibility(Side::Owner, &mut a.board, &a.root, "raven", k == b'g')?
            }
            b'v' => {
                assert!(!a.open);
                a.board.chat_join(&a.lease, CHANNEL)?;
                assert!(a.board.chat_read(&a.lease, CHANNEL, 0)?.messages.is_empty());
                a.open = true;
                a.prompt = Prompt::new(Side::Owner);
                a.local.clear();
                a.shared.clear();
                a.draw()?;
            }
            b'q' => {
                assert!(!a.open && !b.open);
                a.board.chat_close(&a.lease)?;
                b.board.chat_close(&b.lease)?;
                a.board.chat_close(&a.observer)?;
                b.board.chat_close(&b.observer)?;
            }
            _ => return Err("unexpected fixture control".into()),
        }
        println!("SYNC");
        io::stdout().flush()?;
        if key[0] == b'q' {
            return Ok(());
        }
    }
    Err("fixture timed out".into())
}
