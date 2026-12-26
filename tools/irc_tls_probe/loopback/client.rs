//! Opt-in #524 transport. Use the original registration and message parser.
pub(super) use super::protocol::{Message, Registration};
use std::time::{Duration, Instant};
#[path = "live_tests.rs"]
mod live_tests;

fn allowed(cmd: &str, nick: &str) -> bool {
    let owner = nick == "blackbbs";
    let id = |s: &str| {
        s.len() == 32
            && s.bytes()
                .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
    };
    let pair = |a: &str, b: &str| a != b && id(a) && id(b);
    let Some(body) = cmd.strip_prefix("PRIVMSG #shared :F1 ") else {
        return matches!(cmd, "JOIN #shared" | "MODE #shared" | "NAMES #shared")
            || (owner && cmd == "INVITE vaultbbs #shared");
    };
    match body.split(' ').collect::<Vec<_>>().as_slice() {
        ["OFFER", a] => owner && id(a),
        ["ACCEPT", a, b] => !owner && pair(a, b),
        ["READY", a, b, side] => pair(a, b) && *side == if owner { "O" } else { "S" },
        ["WITHDRAW", a, b, "O"] => owner && pair(a, b),
        ["TEXT", a, b, "O", "1", "raven", "live", "owner"] => owner && pair(a, b),
        ["TEXT", a, b, "S", "1", "raven", "live", "subscriber"] => !owner && pair(a, b),
        _ => false,
    }
}

pub struct Client {
    pub(super) setup: Option<Vec<String>>,
    link: native_link::Link,
    nick: String,
    deadline: Instant,
    lines: usize,
}
impl Client {
    pub fn connect(nick: &str, f1: bool) -> Result<Self, &'static str> {
        Self::start(nick, f1, false)
    }
    pub(super) fn start(nick: &str, f1: bool, observe: bool) -> Result<Self, &'static str> {
        if !f1 || !observe || !matches!(nick, "blackbbs" | "vaultbbs") {
            return Err("only configured terminal trial");
        }
        let auth = std::env::var("FACTION_IRC_AUTH").map_err(|_| "missing proof")?;
        super::protocol::check_auth(nick, &auth)?;
        let mut client = Self {
            link: native_link::Link::connect()?,
            setup: Some(Vec::new()),
            nick: nick.into(),
            deadline: Instant::now() + Duration::from_secs(8),
            lines: 0,
        };
        client.command("CAP LS 302")?;
        client.command(&format!("NICK {nick}"))?;
        client.command(&format!("USER {nick} 0 * :Synthetic board"))?;
        let mut registration = Registration::new(nick);
        for _ in 0..200 {
            let (message, _) = client.read_message()?;
            if client.answer_ping(&message)? {
                continue;
            }
            for action in registration.observe(&message)? {
                if action == "AUTHENTICATE <payload>" {
                    client.command(&format!("AUTHENTICATE {auth}"))?;
                } else {
                    client.command(action)?;
                }
            }
            if registration.ready() {
                client.deadline = Instant::now() + Duration::from_secs(90);
                return Ok(client);
            }
        }
        Err("registration line budget exhausted")
    }

    pub fn send(&mut self, cmd: &str) -> Result<(), &'static str> {
        if !allowed(cmd, &self.nick) {
            return Err("unexpected synthetic command");
        }
        self.command(cmd)
    }

    fn command(&mut self, cmd: &str) -> Result<(), &'static str> {
        if Instant::now() >= self.deadline
            || cmd.is_empty()
            || cmd.len() > 510
            || !cmd.bytes().all(|b| (32..=126).contains(&b))
        {
            return Err("bad command");
        }
        let frame = format!("{cmd}\r\n");
        if !cmd.starts_with("PRIVMSG #shared :F1 TEXT ") {
            return self.link.send(frame.as_bytes(), None);
        }
        // Independent local fixture in this process. No local data enters TLS.
        let mut node = super::super::Node::new(crate::shared_chat::Side::Owner);
        let mut progress = |sweep: &mut faction_core::shared_chat::sweep::Sweep| {
            assert!(sweep.take_local());
            node.board
                .chat_send(
                    &node.lease,
                    "#shared",
                    2,
                    "local during retry",
                    crate::ChatKind::Say,
                )
                .unwrap();
            assert!(sweep.take_local());
            let page = node.board.chat_read(&node.lease, "#shared", 0).unwrap();
            assert_eq!(page.messages.len(), 2);
            assert_eq!(page.messages[1].body, "local during retry");
        };
        self.link.send(frame.as_bytes(), Some(&mut progress))
    }

    fn read_message(&mut self) -> Result<(Message, Vec<u8>), &'static str> {
        if self.lines >= 2000 {
            return Err("line budget");
        }
        self.lines += 1;
        let raw = self
            .link
            .receive(self.deadline.min(Instant::now() + Duration::from_secs(8)))?;
        let msg = Message::parse(&raw)?;
        if let Some(batch) = &mut self.setup {
            if batch.len() >= 64 {
                return Err("setup full");
            }
            batch.push(String::from_utf8(raw.clone()).map_err(|_| "setup bytes")?);
        }
        Ok((msg, raw))
    }
    fn answer_ping(&mut self, message: &Message) -> Result<bool, &'static str> {
        if message.command != "PING" {
            return Ok(false);
        }
        if message.nick.is_some() || message.params.len() != 1 || message.params[0].is_empty() {
            return Err("invalid IRC ping");
        }
        self.command(&format!("PONG :{}", message.params[0]))?;
        Ok(true)
    }

    pub fn next(&mut self) -> Result<Message, &'static str> {
        self.next_frame().map(|(message, _)| message)
    }

    /// Preserve the entire original server frame alongside the parsed message.
    pub fn next_frame(&mut self) -> Result<(Message, Vec<u8>), &'static str> {
        loop {
            let (message, raw) = self.read_message()?;
            if self.answer_ping(&message)? {
                continue;
            }
            if matches!(message.command.as_str(), "ERROR" | "NICK" | "ACCOUNT")
                || (message.command == "CAP"
                    && message
                        .params
                        .get(1)
                        .is_some_and(|p| p == "DEL" || p == "NAK"))
                || message.nick.as_deref().is_some_and(|n| {
                    ["blackbbs", "vaultbbs"]
                        .iter()
                        .any(|known| n.eq_ignore_ascii_case(known) && n != *known)
                        || (n == self.nick
                            && message.account.as_deref().is_some_and(|a| a != self.nick))
                })
            {
                return Err("IRC authenticated session changed");
            }
            return Ok((message, raw));
        }
    }
}
