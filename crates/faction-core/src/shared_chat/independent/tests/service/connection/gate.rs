//! One test connection. Only this test module supplies transport results.
//! Each batch represents replies from one socket, never commands from a member.
use super::super::{
    channel::*,
    transport::{Message, Registration},
    *,
};
use crate::shared_chat::Line;

type Check<T> = std::result::Result<T, &'static str>;

#[derive(Clone, Copy)]
pub(super) enum Service {
    Synthetic,
    Ergo,
}

struct Replies<'a> {
    lines: std::slice::Iter<'a, String>,
    service: Service,
}

impl Replies<'_> {
    fn next(&mut self) -> Check<Message> {
        loop {
            let line = self.lines.next().ok_or("incomplete setup")?;
            let m = Message::parse(line.as_bytes())?;
            // Require a complete server token chosen before reading the socket.
            let prefix = match self.service {
                Service::Synthetic => ":s ",
                Service::Ergo => ":ergo.test ",
            };
            if m.nick.is_none() && !line.starts_with(prefix) && line != "AUTHENTICATE +\r\n" {
                return Err("unexpected server origin");
            }
            if m.command != "PING" {
                return Ok(m);
            }
            if m.nick.is_some() || m.params.len() != 1 || m.params[0].is_empty() {
                return Err("invalid ping");
            }
        }
    }

    fn names(&mut self, nick: &str, expected: &[&str], initial: bool) -> Check<()> {
        let mut roster = Roster::new(nick, expected);
        for index in 0..8 {
            let m = self.next()?;
            if initial
                && index == 0
                && m.command == "331"
                && m.nick.is_none()
                && m.params.len() == 3
                && m.params[..2] == [nick, CHANNEL]
            {
                continue;
            }
            if roster.observe(&m)? {
                return Ok(());
            }
        }
        Err("roster bound")
    }

    fn verify(&mut self, side: Side) -> Check<()> {
        if self.lines.len() > 64 {
            return Err("setup bound");
        }
        let nick = if side == Side::Owner {
            OWNER
        } else {
            SUBSCRIBER
        };
        let mut registration = Registration::new(nick);
        while !registration.ready() {
            let msg = self.next()?;
            // Observe proof order. No responses or credential bytes are sent.
            registration.observe(&msg)?;
        }
        user_modes(&self.next()?, nick)?;
        if side == Side::Owner {
            joined(&self.next()?, OWNER)?;
            self.names(OWNER, &[OWNER], true)?;
            let invited = self.next()?;
            if invited.command != "341"
                || invited.nick.is_some()
                || invited.params != [OWNER, SUBSCRIBER, CHANNEL]
            {
                return Err("unconfirmed invitation");
            }
            joined(&self.next()?, SUBSCRIBER)?;
        } else {
            let denied = self.next()?;
            if denied.command != "473"
                || denied.nick.is_some()
                || denied.params.len() != 3
                || denied.params[..2] != [SUBSCRIBER, CHANNEL]
            {
                return Err("missing invite-only refusal");
            }
            let invite = self.next()?;
            if invite.command != "INVITE"
                || invite.nick.as_deref() != Some(OWNER)
                || invite.account.as_deref() != Some(OWNER)
                || invite.params != [SUBSCRIBER, CHANNEL]
            {
                return Err("unexpected invitation");
            }
            joined(&self.next()?, SUBSCRIBER)?;
            self.names(nick, &[OWNER, SUBSCRIBER], true)?;
        }
        channel_modes(&self.next()?, nick)?;
        creation_time(&self.next()?, nick)?;
        self.names(nick, &[OWNER, SUBSCRIBER], false)?;
        if self.lines.len() != 0 {
            return Err("unexpected trailing setup event");
        }
        Ok(())
    }
}

#[derive(Eq, PartialEq, Clone, Copy)]
pub(super) struct Socket([u8; 16]);

#[derive(PartialEq)]
enum State {
    Closed,
    Unverified(Socket),
    Active(Socket),
}

pub(super) struct Connection {
    state: State,
    service: Service,
    local: Node,
    failure: Option<(usize, String)>,
}

impl Connection {
    pub(super) fn new(side: Side) -> Self {
        Self::configured(side, Service::Synthetic)
    }
    pub(super) fn configured(side: Side, service: Service) -> Self {
        let mut local = Node::new(side);
        local.grant(true);
        Self {
            state: State::Closed,
            local,
            failure: None,
            service,
        }
    }
    fn retire(&mut self) {
        self.state = State::Closed;
        self.local.ep.disconnect();
    }
    pub(super) fn open(&mut self) -> Socket {
        self.retire();
        self.failure = None;
        let mut nonce = [0; 16];
        getrandom::fill(&mut nonce).unwrap();
        let id = Socket(nonce);
        self.state = State::Unverified(id);
        id
    }
    pub(super) fn close(&mut self, id: Socket) {
        if self.state == State::Active(id) || self.state == State::Unverified(id) {
            self.retire();
        }
    }
    pub(super) fn establish(
        &mut self,
        id: Socket,
        verified: bool,
        replies: &[String],
    ) -> Check<()> {
        if self.state != State::Unverified(id) || !verified {
            self.close(id);
            return Err("wrong connection or unverified transport");
        }
        self.state = State::Closed;
        let mut batch = Replies {
            lines: replies.iter(),
            service: self.service,
        };
        if let Err(reason) = batch.verify(self.local.ep.side) {
            let consumed = replies.len() - batch.lines.len();
            let index = match reason {
                "setup bound" => 64,
                "unexpected trailing setup event" | "incomplete setup" => consumed,
                _ => consumed.saturating_sub(1),
            };
            let kind = replies
                .get(index)
                .and_then(|line| Message::parse(line.as_bytes()).ok())
                .map(|m| m.command)
                .filter(|s| s.len() <= 16)
                .unwrap_or_else(|| "UNKNOWN".into());
            self.failure = Some((index + 1, kind));
            return Err(reason);
        }
        self.state = State::Active(id);
        Ok(())
    }
    pub(super) fn failure(&self) -> Option<(usize, &str)> {
        self.failure
            .as_ref()
            .map(|(index, kind)| (*index, kind.as_str()))
    }
    pub(super) fn active(&mut self, id: Socket) -> Result<&mut Node> {
        if self.state != State::Active(id) {
            return Err(Error::Denied);
        }
        Ok(&mut self.local)
    }

    // The caller gets an immediate control response, never a reusable input
    // assertion. Unknown service events on this socket end the exchange.
    pub(super) fn incoming(&mut self, id: Socket, line: &str) -> Result<Option<Outbound>> {
        let result = self.active(id).and_then(|n| {
            let frame = incoming::checked(&n.ep, line.as_bytes())?;
            match n.ep.decode(PeerFrame { ..frame })?.2 {
                Frame::Offer => return n.ep.accept(&mut n.board, &n.root, frame).map(Some),
                Frame::Accept => n.ep.accepted(frame)?,
                Frame::Ready(_) => n.ep.ready(frame)?,
                Frame::Text { .. } => n.receive(frame)?,
                Frame::Withdraw(_) => n.ep.withdrawn(frame)?,
            }
            Ok(None)
        });
        if result.is_err() || matches!(self.local.ep.link, Link::Off) {
            self.close(id);
        }
        result
    }

    pub(super) fn offer(&mut self, id: Socket) -> Result<Outbound> {
        let n = self.active(id)?;
        n.ep.offer(&mut n.board, &n.root)
    }
    pub(super) fn withdraw(&mut self, id: Socket) -> Result<Outbound> {
        let n = self.active(id)?;
        let notice = n.ep.withdraw(&mut n.board, &n.root)?;
        self.retire();
        Ok(notice)
    }
    pub(super) fn consent(&mut self, id: Socket) -> Result<Outbound> {
        let n = self.active(id)?;
        let preview = n.ep.preview(&mut n.board, &n.lease)?;
        n.ep.confirm(&mut n.board, &n.lease, preview, "JOIN")
    }
    pub(super) fn queue(&mut self, id: Socket, body: &str) -> Result<WriteKey> {
        self.active(id)?.queue(body)
    }
    pub(super) fn write(
        &mut self,
        id: Socket,
        key: &WriteKey,
        writer: impl FnOnce(&[u8]) -> std::io::Result<usize>,
    ) -> Result<WriteProgress> {
        let local = self.active(id)?;
        // A stale callback before pairing cannot close a new transport.
        if !matches!(local.ep.link, Link::Paired(_)) {
            return Err(Error::Denied);
        }
        let result = local.attempt(key, writer);
        if matches!(local.ep.link, Link::Off) {
            self.retire();
        }
        result
    }
    pub(super) fn display(&mut self, id: Socket) -> Result<Line> {
        self.active(id)?.poll()
    }
    pub(super) fn private_only(&mut self) {
        self.local.private_only();
    }
    pub(super) fn assert_retired(&self) {
        assert!(self.state == State::Closed && matches!(self.local.ep.link, Link::Off));
    }
}

mod sweep;
