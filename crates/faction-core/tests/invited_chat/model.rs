//! Synthetic in-process policy model, compiled only by this integration test.
//! Fixed side labels stand for configured boards; references stand for live
//! sessions. Neither is a peer credential or a proposed transport interface.
use faction_core::{Board, Member, Role, Session, Status};
use std::sync::atomic::{AtomicU64, Ordering};

pub const CHANNEL: &str = "#shared";
pub const MAX_BODY: usize = 512;
type Result<T> = std::result::Result<T, &'static str>;
static GENERATION: AtomicU64 = AtomicU64::new(1);

fn generation() -> u64 {
    GENERATION
        .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(1))
        .expect("test model generation exhausted")
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Owner,
    Subscriber,
}
impl Side {
    fn index(self) -> usize {
        match self {
            Self::Owner => 0,
            Self::Subscriber => 1,
        }
    }
    fn peer(self) -> Self {
        match self {
            Self::Owner => Self::Subscriber,
            Self::Subscriber => Self::Owner,
        }
    }
    fn name(self) -> &'static str {
        match self {
            Self::Owner => "owner-board",
            Self::Subscriber => "subscriber-board",
        }
    }
}
#[derive(Clone, Debug)]
pub struct Event<'a> {
    pub source: Side,
    pub channel: &'static str,
    pub sequence: u64,
    pub body: String,
    // No supplied author or origin label is accepted. A synthetic event carries
    // its issuing session reference; delivery consults that board again.
    session: &'a Session,
    generation: u64,
}
#[derive(Debug)]
pub struct Delivery {
    pub origin: String,
    pub channel: &'static str,
    pub body: String,
}
#[derive(Default)]
struct Direction {
    sent: u64,
    received: u64,
}

pub struct Link<'boards, 'a> {
    boards: [&'boards mut Board; 2],
    joined: [Option<&'a Session>; 2],
    directions: [Direction; 2],
    generation: u64,
    connected: bool,
    invited: bool,
    accepted: bool,
}
impl<'boards, 'a> Link<'boards, 'a> {
    pub fn new(owner: &'boards mut Board, subscriber: &'boards mut Board) -> Self {
        Self {
            boards: [owner, subscriber],
            joined: [None, None],
            directions: [Direction::default(), Direction::default()],
            generation: generation(),
            connected: true,
            invited: false,
            accepted: false,
        }
    }
    // Harness access to the real local authority, for local-chat and revocation
    // controls. The model neither reads local chat nor writes remote text to it.
    pub fn board(&mut self, side: Side) -> &mut Board {
        self.boards[side.index()]
    }
    fn approved(&mut self, side: Side, session: &Session) -> Result<Member> {
        let member = self
            .board(side)
            .whoami(session)
            .map_err(|_| "current local session required")?;
        if member.status != Status::Approved {
            return Err("local approval required");
        }
        Ok(member)
    }
    fn operator(&mut self, side: Side, session: &Session) -> Result<()> {
        if self.approved(side, session)?.role != Role::Sysop {
            return Err("local sysop required");
        }
        Ok(())
    }
    fn invalidate(&mut self) {
        self.generation = generation();
        self.invited = false;
        self.accepted = false;
        self.joined = [None, None];
        self.directions = [Direction::default(), Direction::default()];
    }
    pub fn invite(&mut self, side: Side, actor: &Session) -> Result<()> {
        if !self.connected || side != Side::Owner {
            return Err("connected owner invitation required");
        }
        self.operator(side, actor)?;
        self.invalidate();
        self.invited = true;
        Ok(())
    }
    pub fn accept(&mut self, side: Side, actor: &Session) -> Result<()> {
        if !self.connected || !self.invited || self.accepted || side != Side::Subscriber {
            return Err("distinct subscriber acceptance required");
        }
        self.operator(side, actor)?;
        self.accepted = true;
        Ok(())
    }
    pub fn join(&mut self, side: Side, session: &'a Session) -> Result<()> {
        if !self.connected || !self.accepted || self.joined[side.index()].is_some() {
            return Err("fresh invitation, acceptance and per-session join required");
        }
        self.approved(side, session)?;
        self.joined[side.index()] = Some(session);
        Ok(())
    }
    fn current_pair(&mut self) -> Result<[Member; 2]> {
        if !self.connected || !self.accepted {
            return Err("shared link unavailable");
        }
        let [Some(owner), Some(subscriber)] = self.joined else {
            return Err("both sessions must join");
        };
        let owner = self.approved(Side::Owner, owner);
        let subscriber = self.approved(Side::Subscriber, subscriber);
        match (owner, subscriber) {
            (Ok(owner), Ok(subscriber)) => Ok([owner, subscriber]),
            _ => {
                // Observed approval/epoch loss invalidates the whole live context.
                // Reapproval cannot revive either join or an outstanding event.
                self.invalidate();
                Err("local authority lost; fresh consent required")
            }
        }
    }
    pub fn send(&mut self, source: Side, session: &Session, body: &str) -> Result<Event<'a>> {
        self.current_pair()?;
        let joined = self.joined[source.index()].ok_or("sender must join")?;
        if !std::ptr::eq(joined, session) {
            return Err("this sending session has not joined");
        }
        valid_body(body)?;
        let direction = &mut self.directions[source.index()];
        let sequence = direction
            .sent
            .checked_add(1)
            .ok_or("sequence exhausted; fresh link required")?;
        direction.sent = sequence;
        Ok(Event {
            source,
            channel: CHANNEL,
            sequence,
            body: body.into(),
            session: joined,
            generation: self.generation,
        })
    }
    pub fn deliver(
        &mut self,
        target: Side,
        receiver: &Session,
        event: Event<'_>,
    ) -> Result<Delivery> {
        let members = self.current_pair()?;
        if event.generation != self.generation
            || event.source.peer() != target
            || event.channel != CHANNEL
        {
            return Err("stale, reflected or wrong destination event");
        }
        let sender = self.joined[event.source.index()].ok_or("sender must join")?;
        let recipient = self.joined[target.index()].ok_or("receiver must join")?;
        if !std::ptr::eq(sender, event.session) || !std::ptr::eq(recipient, receiver) {
            return Err("event and recipient must match current joined sessions");
        }
        valid_body(&event.body)?;
        let direction = &mut self.directions[event.source.index()];
        let expected = direction
            .received
            .checked_add(1)
            .ok_or("sequence exhausted")?;
        if event.sequence != expected || event.sequence > direction.sent {
            return Err("duplicate, missing or out-of-order sequence");
        }
        // Every rejection above leaves sequence state unchanged. The receiver
        // returns this one live delivery; there is no history or outbound queue.
        direction.received = event.sequence;
        Ok(Delivery {
            origin: format!(
                "{}@{}",
                members[event.source.index()].handle,
                event.source.name()
            ),
            channel: CHANNEL,
            body: event.body,
        })
    }
    pub fn remove(&mut self, side: Side, actor: &Session) -> Result<()> {
        self.operator(side, actor)?;
        self.invalidate();
        Ok(())
    }
    pub fn disconnect(&mut self) {
        self.connected = false;
        self.invalidate();
    }
    pub fn reconnect(&mut self) {
        self.invalidate();
        self.connected = true;
    }
}
fn valid_body(body: &str) -> Result<()> {
    if body.is_empty() || body.len() > MAX_BODY || body.chars().any(char::is_control) {
        return Err("body must be nonempty, bounded UTF-8 without controls");
    }
    Ok(())
}
