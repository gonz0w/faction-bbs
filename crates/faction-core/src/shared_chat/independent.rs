//! Local half of one invited conversation. Each process owns just its own
//! Board authority. The peer can assert its own member, never a local session.
//! There is no service adapter yet. Only module tests provide peer assertions.
use super::{Binding, Join, Line, Preview, SharedChat, Side, frame::Frame, label, shared_channel};
use crate::{Board, ChatLease, Error, Result, Session, request_id};
use std::time::{Duration, Instant};

#[cfg(test)]
mod incoming;
#[cfg(test)]
mod tests;

/// One operator-approved, immutable mapping. Nicks must equal service accounts.
pub struct Profile<'a> {
    pub side: Side,
    pub owner: &'a str,
    pub subscriber: &'a str,
    pub owner_account: &'a str,
    pub subscriber_account: &'a str,
    pub channel: &'a str,
}

/// The future transport must verify service identity, account tag, roster and
/// membership before constructing this value. No public synthetic constructor.
pub struct PeerFrame<'a> {
    account: &'a str,
    nick: &'a str,
    channel: &'a str,
    payload: &'a str,
}

/// One checked handoff to a trusted writer, never an acknowledgement or retry.
pub struct Outbound {
    channel: String,
    payload: String,
}
impl std::fmt::Debug for Outbound {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Outbound { .. }")
    }
}
impl Outbound {
    pub fn channel(&self) -> &str {
        &self.channel
    }
    pub fn payload(&self) -> &str {
        &self.payload
    }
}

/// Identity of one queued write. It grants no authority and exposes no bytes.
#[derive(PartialEq, Eq)]
pub struct WriteKey {
    instance: [u8; 16],
    generation: u64,
    sequence: u64,
}
impl std::fmt::Debug for WriteKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("WriteKey { .. }")
    }
}
#[derive(Debug, PartialEq, Eq)]
pub enum WriteProgress {
    Pending,
    Complete,
}

struct PendingWrite {
    key: WriteKey,
    line: Vec<u8>,
    offset: usize,
    started: Instant,
}

struct Live {
    owner: String,
    subscriber: String,
    started: Instant,
    join: Option<Join>,
    ready: bool,
    sent: u64,
    received: u64,
    last_sent: Option<Instant>,
    last_received: Option<Instant>,
    peer_handle: Option<String>,
    pending: Option<Line>,
    write: Option<PendingWrite>,
}
impl Live {
    fn new(owner: &str, subscriber: &str) -> Self {
        Self {
            owner: owner.into(),
            subscriber: subscriber.into(),
            started: Instant::now(),
            join: None,
            ready: false,
            sent: 0,
            received: 0,
            last_sent: None,
            last_received: None,
            peer_handle: None,
            pending: None,
            write: None,
        }
    }
    fn expired(&self) -> bool {
        ((!self.ready || self.join.is_none()) && self.started.elapsed() >= Duration::from_secs(120))
            || (self.pending.is_some()
                && self
                    .last_received
                    .is_some_and(|t| t.elapsed() >= Duration::from_secs(30)))
            || self.write.as_ref().is_some_and(|write| {
                !self.ready || write.started.elapsed() >= Duration::from_secs(5)
            })
    }
}

enum Link {
    Off,
    Offered(String, Instant),
    Paired(Box<Live>),
}

/// Uses only the local policy, preview and lease checks of SharedChat. Its
/// opposite slot stays empty. Never consult a simulated peer or sender counter.
pub struct LocalEndpoint {
    authority: SharedChat,
    side: Side,
    peer: String,
    link: Link,
}

impl LocalEndpoint {
    /// A different mapping requires a new endpoint and fresh grants.
    pub fn new(board: &mut Board, actor: &Session, profile: Profile<'_>) -> Result<Self> {
        SharedChat::operator(board, actor)?;
        let binding = Binding {
            owner: label(profile.owner)?,
            subscriber: label(profile.subscriber)?,
            channel: shared_channel(profile.channel)?,
        };
        let owner = label(profile.owner_account)?;
        let subscriber = label(profile.subscriber_account)?;
        if owner == subscriber
            || binding.owner == binding.subscriber
            || owner != profile.owner_account
            || subscriber != profile.subscriber_account
            || binding.channel != profile.channel
        {
            return Err(Error::Invalid("invalid shared peer mapping"));
        }
        let side = profile.side;
        let mut authority = SharedChat::new()?;
        authority.ends[side.index()].board = Some(board.identity);
        authority.binding = Some(binding);
        Ok(Self {
            authority,
            side,
            link: Link::Off,
            peer: match side {
                Side::Owner => subscriber,
                Side::Subscriber => owner,
            },
        })
    }
    fn binding(&self) -> &Binding {
        self.authority
            .binding
            .as_ref()
            .expect("immutable endpoint binding")
    }
    fn operator(&self, board: &mut Board, actor: &Session) -> Result<()> {
        self.authority.local_board(self.side, board)?;
        SharedChat::operator(board, actor)
    }
    fn decode<'a>(&self, input: PeerFrame<'a>) -> Result<(&'a str, &'a str, Frame<'a>)> {
        if input.account != self.peer
            || input.nick != self.peer
            || input.channel != self.binding().channel
        {
            return Err(Error::Denied);
        }
        Frame::parse(input.channel, input.payload)
    }
    fn encode(&self, frame: Frame<'_>, owner: &str, subscriber: &str) -> Result<Outbound> {
        let channel = &self.binding().channel;
        Ok(Outbound {
            payload: frame.encode(channel, owner, subscriber)?,
            channel: channel.clone(),
        })
    }
    fn outbound(&self, frame: Frame<'_>) -> Result<Outbound> {
        let Link::Paired(live) = &self.link else {
            return Err(Error::Denied);
        };
        self.encode(frame, &live.owner, &live.subscriber)
    }
    fn live_mut(&mut self) -> Result<&mut Live> {
        if matches!(&self.link, Link::Paired(live) if live.expired()) {
            self.disconnect();
        }
        match &mut self.link {
            Link::Paired(live) => Ok(live),
            _ => Err(Error::Denied),
        }
    }
    fn current_frame<'a>(&mut self, input: PeerFrame<'a>) -> Result<Frame<'a>> {
        let (owner, subscriber, frame) = self.decode(input)?;
        let live = self.live_mut()?;
        if owner != live.owner || subscriber != live.subscriber {
            return Err(Error::Denied);
        }
        Ok(frame)
    }
    pub fn offer(&mut self, board: &mut Board, actor: &Session) -> Result<Outbound> {
        self.operator(board, actor)?;
        if self.side != Side::Owner || !matches!(self.link, Link::Off) {
            return Err(Error::Denied);
        }
        let owner = request_id()?;
        let offer = self.encode(Frame::Offer, &owner, "")?;
        self.link = Link::Offered(owner, Instant::now());
        Ok(offer)
    }
    pub fn accept(
        &mut self,
        board: &mut Board,
        actor: &Session,
        input: PeerFrame<'_>,
    ) -> Result<Outbound> {
        self.operator(board, actor)?;
        if self.side != Side::Subscriber || !matches!(self.link, Link::Off) {
            return Err(Error::Denied);
        }
        let (owner, _, Frame::Offer) = self.decode(input)? else {
            return Err(Error::Denied);
        };
        let subscriber = request_id()?;
        let response = self.encode(Frame::Accept, owner, &subscriber)?;
        self.pair(owner, &subscriber);
        Ok(response)
    }
    pub fn accepted(&mut self, input: PeerFrame<'_>) -> Result<()> {
        let (owner, subscriber, Frame::Accept) = self.decode(input)? else {
            return Err(Error::Denied);
        };
        let Link::Offered(sent, started) = &self.link else {
            return Err(Error::Denied);
        };
        if started.elapsed() >= Duration::from_secs(15) {
            self.disconnect();
            return Err(Error::Denied);
        }
        if owner != sent {
            return Err(Error::Denied);
        }
        self.pair(owner, subscriber);
        Ok(())
    }
    fn pair(&mut self, owner: &str, subscriber: &str) {
        self.authority.accepted = true;
        self.link = Link::Paired(Box::new(Live::new(owner, subscriber)));
    }
    pub fn preview(&mut self, board: &mut Board, lease: &ChatLease) -> Result<Preview> {
        if self.live_mut()?.join.is_some() {
            return Err(Error::Denied);
        }
        self.authority.preview(self.side, board, lease)
    }
    pub fn confirm(
        &mut self,
        board: &mut Board,
        lease: &ChatLease,
        preview: Preview,
        answer: &str,
    ) -> Result<Outbound> {
        if answer != "JOIN" || self.live_mut()?.join.is_some() {
            return Err(Error::Denied);
        }
        let ready = self.outbound(Frame::Ready(self.side))?;
        let join = self.authority.confirm(board, lease, preview)?;
        self.live_mut()?.join = Some(join);
        Ok(ready)
    }
    pub fn ready(&mut self, input: PeerFrame<'_>) -> Result<()> {
        let Frame::Ready(side) = self.current_frame(input)? else {
            return Err(Error::Denied);
        };
        if side != self.side.peer() || self.live_mut()?.ready {
            return Err(Error::Denied);
        }
        self.live_mut()?.ready = true;
        Ok(())
    }

    /// A wrong caller cannot take over or evict the current participant.
    fn participant(
        &mut self,
        board: &mut Board,
        lease: &ChatLease,
        require_peer: bool,
    ) -> Result<String> {
        let Link::Paired(live) = &self.link else {
            return Err(Error::Denied);
        };
        let join = live.join.as_ref().ok_or(Error::Denied)?;
        if join.board != board.identity
            || join.lease != lease.id
            || lease.session.board != board.identity
        {
            return Err(Error::Denied);
        }
        // Only the actual caller can trigger retirement here. A stale
        // binding or participation generation is a loss of authority.
        if live.expired() {
            self.disconnect();
            return Err(Error::Denied);
        }
        match self.authority.joined(board, lease, join) {
            Ok(member) if live.ready || !require_peer => Ok(member.handle),
            Ok(_) => Err(Error::Denied),
            Err(err) => {
                self.disconnect();
                Err(err)
            }
        }
    }
    /// The returned frame is for immediate handoff. On loss or an uncertain
    /// write the caller must disconnect, never resend or reroute locally.
    pub fn send(&mut self, board: &mut Board, lease: &ChatLease, body: &str) -> Result<Outbound> {
        let handle = self.participant(board, lease, true)?;
        let live = self.live_mut()?;
        if live.write.is_some() {
            return Err(Error::Busy);
        }
        let Some(sequence) = live.sent.checked_add(1) else {
            self.disconnect();
            return Err(Error::Invalid("shared sequence exhausted"));
        };
        if live
            .last_sent
            .is_some_and(|t| t.elapsed() < Duration::from_secs(1))
        {
            return Err(Error::Busy);
        }
        let frame = self.outbound(Frame::Text {
            side: self.side,
            sequence,
            handle: &handle,
            body,
        })?;
        let live = self.live_mut()?;
        live.sent = sequence;
        live.last_sent = Some(Instant::now());
        Ok(frame)
    }

    /// Queue one deliberate text for a trusted nonblocking writer. No other
    /// send can replace it. Retries keep the encoded bytes and original clock.
    pub fn queue_write(
        &mut self,
        board: &mut Board,
        lease: &ChatLease,
        body: &str,
    ) -> Result<WriteKey> {
        let started = Instant::now();
        let outbound = self.send(board, lease, body)?;
        let sequence = self.live_mut()?.sent;
        let key = WriteKey {
            instance: self.authority.instance,
            generation: self.authority.generation,
            sequence,
        };
        self.live_mut()?.write = Some(PendingWrite {
            key: WriteKey { ..key },
            line: format!("PRIVMSG {} :{}\r\n", outbound.channel(), outbound.payload())
                .into_bytes(),
            offset: 0,
            started,
        });
        // Board work is inside the original deadline too.
        self.poll_write(board, lease, &key)?;
        Ok(key)
    }

    /// Call every scheduler sweep, even without socket readiness. A key only
    /// identifies pending state; each actual write must still use write_pending.
    pub fn poll_write(
        &mut self,
        board: &mut Board,
        lease: &ChatLease,
        key: &WriteKey,
    ) -> Result<()> {
        let Link::Paired(live) = &self.link else {
            return Err(Error::Denied);
        };
        if &live.write.as_ref().ok_or(Error::Denied)?.key != key {
            return Err(Error::Denied);
        }
        self.participant(board, lease, true)?;
        // Check expiry again after consulting SQLite, including on quiet sweeps.
        self.live_mut()?;
        Ok(())
    }

    /// Perform at most one trusted nonblocking write of the borrowed remaining
    /// bytes. Count accepted plaintext only. WouldBlock preserves this exact
    /// slice. Zero, excessive counts and other errors retire the exchange.
    /// The adapter must verify live service/account/roster identity and close
    /// the matching transport on retirement. Stale callbacks cannot retire it.
    pub fn write_pending(
        &mut self,
        board: &mut Board,
        lease: &ChatLease,
        key: &WriteKey,
        writer: impl FnOnce(&[u8]) -> std::io::Result<usize>,
    ) -> Result<WriteProgress> {
        self.poll_write(board, lease, key)?;
        let pending = self.live_mut()?.write.as_mut().ok_or(Error::Denied)?;
        let remaining = &pending.line[pending.offset..];
        match writer(remaining) {
            Ok(count) if count > 0 && count <= remaining.len() => {
                pending.offset += count;
                if pending.offset == pending.line.len() {
                    self.live_mut()?.write = None;
                    Ok(WriteProgress::Complete)
                } else {
                    Ok(WriteProgress::Pending)
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => Ok(WriteProgress::Pending),
            _ => {
                self.disconnect();
                Err(Error::Denied)
            }
        }
    }

    /// Admit at most one line. The receiver advances its own counter only.
    pub fn receive(
        &mut self,
        board: &mut Board,
        lease: &ChatLease,
        input: PeerFrame<'_>,
    ) -> Result<()> {
        let Frame::Text {
            side,
            sequence,
            handle,
            body,
        } = self.current_frame(input)?
        else {
            return Err(Error::Denied);
        };
        if side != self.side.peer() {
            return Err(Error::Denied);
        }
        self.participant(board, lease, true)?;
        let live = self.live_mut()?;
        let Some(expected) = live.received.checked_add(1) else {
            self.disconnect();
            return Err(Error::Invalid("shared sequence exhausted"));
        };
        if sequence < expected {
            return Err(Error::Denied);
        }
        if sequence > expected
            || live.pending.is_some()
            || live
                .peer_handle
                .as_deref()
                .is_some_and(|name| name != handle)
            || live
                .last_received
                .is_some_and(|t| t.elapsed() < Duration::from_secs(1))
        {
            self.disconnect();
            return Err(Error::Denied);
        }
        let binding = self.binding();
        let line = Line {
            scope: binding.scope(),
            channel: binding.channel.clone(),
            origin: format!("{}@{}", handle, binding.home(side)),
            body: body.to_owned(),
            sequence,
        };
        let live = self.live_mut()?;
        live.peer_handle = Some(handle.to_owned());
        live.received = sequence;
        live.last_received = Some(Instant::now());
        live.pending = Some(line);
        Ok(())
    }
    pub fn display(&mut self, board: &mut Board, lease: &ChatLease) -> Result<Line> {
        self.participant(board, lease, true)?;
        self.live_mut()?.pending.take().ok_or(Error::Denied)
    }

    /// Drop both challenges, all participation and any undelivered line.
    /// Keep immutable policy and local bans. Never reuse the last generation.
    pub fn disconnect(&mut self) {
        self.link = Link::Off;
        // A saturated generation must permanently prevent new offers.
        if self.authority.disconnect().is_err() {
            self.authority.ends[self.side.index()].board = None;
        }
    }
    fn retire(&mut self) -> Result<Outbound> {
        let notice = self.outbound(Frame::Withdraw(self.side));
        self.disconnect();
        notice
    }
    pub fn leave(&mut self, board: &mut Board, lease: &ChatLease) -> Result<Outbound> {
        self.participant(board, lease, false)?;
        self.retire()
    }
    pub fn withdraw(&mut self, board: &mut Board, actor: &Session) -> Result<Outbound> {
        self.operator(board, actor)?;
        self.retire()
    }
    pub fn withdrawn(&mut self, input: PeerFrame<'_>) -> Result<()> {
        let Frame::Withdraw(side) = self.current_frame(input)? else {
            return Err(Error::Denied);
        };
        if side != self.side.peer() {
            return Err(Error::Denied);
        }
        self.disconnect();
        Ok(())
    }
    pub fn kick(&mut self, board: &mut Board, actor: &Session) -> Result<()> {
        self.authority.kick(self.side, board, actor)?;
        self.disconnect();
        Ok(())
    }
    // Changing an unrelated member's policy must not interrupt a speaker.
    fn policy_changed(&mut self) {
        if self.authority.ends[self.side.index()].joined.is_none()
            && matches!(&self.link, Link::Paired(live) if live.join.is_some())
        {
            self.disconnect();
        }
    }
    pub fn set_eligibility(
        &mut self,
        board: &mut Board,
        actor: &Session,
        who: &str,
        eligible: bool,
    ) -> Result<()> {
        self.authority
            .set_eligibility(self.side, board, actor, who, eligible)?;
        self.policy_changed();
        Ok(())
    }
    pub fn ban(
        &mut self,
        board: &mut Board,
        actor: &Session,
        who: &str,
        banned: bool,
    ) -> Result<()> {
        self.authority.ban(self.side, board, actor, who, banned)?;
        self.policy_changed();
        Ok(())
    }
}
