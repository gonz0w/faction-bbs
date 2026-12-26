// Appended only to the staged core. All member operations borrow the actual
// service Board and Client lease. This adapter never authenticates or opens one.
use super::*;
use crate::{Board, ChatLease, Error, Result, Session};
use channel::*;
use transport::{Message, Registration};

// The witness stays opaque outside core and is never formatted or serialized.
// It detects replacement even when the Client stores a new value in the same slot.
pub struct MemberIdentity {
    board: [u8; 32],
    member: i64,
    epoch: i64,
    lease: [u8; 16],
}
impl MemberIdentity {
    pub fn capture(session: &Session, lease: &ChatLease) -> Option<Self> {
        let witness = Self {
            board: session.board,
            member: session.member,
            epoch: session.epoch,
            lease: lease.id,
        };
        witness.matches(session, lease).then_some(witness)
    }
    pub fn matches(&self, session: &Session, lease: &ChatLease) -> bool {
        self.board == session.board
            && self.member == session.member
            && self.epoch == session.epoch
            && self.lease == lease.id
            && self.board == lease.session.board
            && self.member == lease.session.member
            && self.epoch == lease.session.epoch
            && session.roaming.is_none()
            && lease.session.roaming.is_none()
    }
}
#[path = "../../../tests/verified_irc/channel.rs"]
mod channel;
#[path = "../../../tests/verified_irc/transport.rs"]
mod transport;

// OWNER_REPLIES

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Socket([u8; 16]);
enum State {
    Closed,
    Unverified(Socket),
    Active(Socket),
}
pub struct MemberGate {
    ep: LocalEndpoint,
    actor: Session,
    state: State,
}
impl MemberGate {
    pub fn new(board: &mut Board, actor: Session, side: Side) -> Result<Self> {
        let mut ep = LocalEndpoint::new(
            board,
            &actor,
            Profile {
                side,
                owner: "blackout",
                subscriber: "vault",
                owner_account: "blackbbs",
                subscriber_account: "vaultbbs",
                channel: "#shared",
            },
        )?;
        ep.set_eligibility(board, &actor, "raven", true)?;
        Ok(Self {
            ep,
            actor,
            state: State::Closed,
        })
    }
    pub fn open(&mut self) -> Socket {
        self.retire();
        let mut bytes = [0; 16];
        getrandom::fill(&mut bytes).unwrap();
        let id = Socket(bytes);
        self.state = State::Unverified(id);
        id
    }
    pub fn close(&mut self, id: Socket) {
        if matches!(self.state, State::Active(x) | State::Unverified(x) if x == id) {
            self.retire();
        }
    }
    fn retire(&mut self) {
        self.ep.disconnect();
        self.state = State::Closed;
    }
    fn active(&self, id: Socket) -> Result<()> {
        if matches!(self.state, State::Active(x) if x == id) {
            Ok(())
        } else {
            Err(Error::Denied)
        }
    }
    pub fn establish(&mut self, id: Socket, verified: bool, lines: &[String]) -> Result<()> {
        if !matches!(self.state, State::Unverified(x) if x == id) || !verified {
            self.close(id);
            return Err(Error::Denied);
        }
        let mut replies = Replies {
            lines: lines.iter(),
            service: Service::Ergo,
        };
        if replies.verify(self.ep.side).is_err() {
            self.retire();
            return Err(Error::Denied);
        }
        self.state = State::Active(id);
        Ok(())
    }
    pub fn offer(&mut self, board: &mut Board, id: Socket) -> Result<Outbound> {
        self.active(id)?;
        self.ep.offer(board, &self.actor)
    }
    pub fn withdraw(&mut self, board: &mut Board, id: Socket) -> Result<Outbound> {
        self.active(id)?;
        let result = self.ep.withdraw(board, &self.actor);
        self.retire();
        result
    }
    pub fn incoming(
        &mut self,
        board: &mut Board,
        lease: &ChatLease,
        id: Socket,
        raw: &str,
    ) -> Result<Option<Outbound>> {
        self.active(id)?;
        let result = (|| {
            let frame = incoming::checked(&self.ep, raw.as_bytes())?;
            match self.ep.decode(PeerFrame { ..frame })?.2 {
                Frame::Offer => return self.ep.accept(board, &self.actor, frame).map(Some),
                Frame::Accept => self.ep.accepted(frame)?,
                Frame::Ready(_) => self.ep.ready(frame)?,
                Frame::Text { .. } => self.ep.receive(board, lease, frame)?,
                Frame::Withdraw(_) => self.ep.withdrawn(frame)?,
            }
            Ok(None)
        })();
        if result.is_err() || matches!(self.ep.link, Link::Off) {
            self.retire();
        }
        result
    }
    pub fn preview(&mut self, board: &mut Board, lease: &ChatLease, id: Socket) -> Result<Preview> {
        self.active(id)?;
        self.ep.preview(board, lease)
    }
    pub fn confirm(
        &mut self,
        board: &mut Board,
        lease: &ChatLease,
        id: Socket,
        preview: Preview,
    ) -> Result<Outbound> {
        self.active(id)?;
        self.ep.confirm(board, lease, preview, "JOIN")
    }
    pub fn current(&mut self, board: &mut Board, lease: &ChatLease, id: Socket) -> bool {
        let ok = self.active(id).is_ok() && self.ep.participant(board, lease, false).is_ok();
        if !ok {
            self.close(id);
        }
        ok
    }
    pub fn queue(
        &mut self,
        board: &mut Board,
        lease: &ChatLease,
        id: Socket,
        body: &str,
    ) -> Result<WriteKey> {
        self.active(id)?;
        self.ep.queue_write(board, lease, body)
    }
    pub fn write(
        &mut self,
        board: &mut Board,
        lease: &ChatLease,
        id: Socket,
        key: &WriteKey,
        writer: impl FnOnce(&[u8]) -> std::io::Result<usize>,
    ) -> Result<WriteProgress> {
        self.active(id)?;
        let result = self.ep.write_pending(board, lease, key, writer);
        if matches!(self.ep.link, Link::Off) {
            self.retire();
        }
        result
    }
    pub fn display(&mut self, board: &mut Board, lease: &ChatLease, id: Socket) -> Result<Line> {
        self.active(id)?;
        self.ep.display(board, lease)
    }
    pub fn retired(&self) -> bool {
        matches!(self.state, State::Closed) && matches!(self.ep.link, Link::Off)
    }
}
