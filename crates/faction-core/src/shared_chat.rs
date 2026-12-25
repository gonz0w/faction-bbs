//! Explicit consent for one shared destination, separate from every local channel.
//!
//! This bounded in-memory adapter models one mutually accepted owner/subscriber
//! pair and one active participant on each side. Board identities at setup stand
//! for verified peer configuration; display names are never credentials. It has
//! no network, transcript, offline queue, local-channel lookup or database schema.
//! Each action receives only its local Board. A real transport must authenticate
//! peer context independently; this adapter establishes no IRC interoperability.
use super::*;
use std::collections::BTreeMap;

mod frame;
pub mod independent;
pub mod sweep;

const POLICIES: usize = 256;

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
}

/// One-shot acceptance of the exact configured offer. Not a wire credential.
pub struct Offer {
    instance: [u8; 16],
    binding: u64,
}
/// An inert, one-shot preview. Dropping or declining it grants no participation.
pub struct Preview {
    join: Join,
    plain: String,
    channel: String,
}
impl Preview {
    /// The exact configured ASCII channel shown by this preview.
    pub fn channel(&self) -> &str {
        &self.channel
    }
    /// Plain terminals must show this scope and operator visibility before consent.
    pub fn plain(&self) -> &str {
        &self.plain
    }
}
/// Opaque consent for one exact live ChatLease and participation generation.
/// A second preview cannot replace this join. Explicit leave or local moderation
/// clears it; local chat_leave_all alone does not leave this shared destination.
pub struct Join {
    instance: [u8; 16],
    binding: u64,
    participation: u64,
    side: Side,
    board: [u8; 32],
    lease: [u8; 16],
}
macro_rules! opaque_debug {
    ($($name:ident),+) => { $(impl fmt::Debug for $name {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str(concat!(stringify!($name), " { .. }"))
        }
    })+ };
}
opaque_debug!(Offer, Preview, Join);

/// A live handoff only. Cloning allows a test adapter to exercise replay rejection;
/// fields cannot be changed to forge an origin, binding, direction or join.
#[derive(Clone)]
pub struct Event {
    instance: [u8; 16],
    binding: u64,
    participation: [u64; 2],
    source: Side,
    sequence: u64,
    origin: String,
    body: String,
}
opaque_debug!(Event);
impl Event {
    pub fn sequence(&self) -> u64 {
        self.sequence
    }
}
/// Checked live display. The qualified scope belongs at the shared send prompt
/// as well; body text must never be dispatched as a local slash command.
#[derive(Debug, PartialEq, Eq)]
pub struct Line {
    pub scope: String,
    pub channel: String,
    pub origin: String,
    pub body: String,
    pub sequence: u64,
}
impl Line {
    pub fn plain(&self) -> String {
        format!("{} | {}: {}", self.scope, self.origin, self.body)
    }
}
#[derive(Default)]
struct Policy {
    eligible: bool,
    banned: bool,
}
struct Participation {
    lease: [u8; 16],
    member: i64,
    epoch: i64,
}
#[derive(Default)]
struct Endpoint {
    board: Option<[u8; 32]>,
    policies: BTreeMap<i64, Policy>,
    generation: u64,
    joined: Option<Participation>,
}
#[derive(Default)]
struct Direction {
    sent: u64,
    received: u64,
}
#[derive(PartialEq, Eq)]
struct Binding {
    owner: String,
    subscriber: String,
    channel: String,
}
impl Binding {
    fn scope(&self) -> String {
        format!(
            "Shared {} | Owner {} | Invited board {} | Text is visible to participants and both operators",
            self.channel, self.owner, self.subscriber
        )
    }
    fn home(&self, side: Side) -> &str {
        match side {
            Side::Owner => &self.owner,
            Side::Subscriber => &self.subscriber,
        }
    }
}

/// Default off: new() offers no destination or participation. Mutating this
/// adapter is trusted setup, not remote member authority. Setup/moderation still
/// requires the current sysop of the appropriate local board.
///
/// Up to 256 local member policies per side and one joined lease per side are
/// retained in memory. Ban policy survives disconnect and same-pair replacement.
/// No account, role, password or session is sent to the other board. Already
/// authorized in-flight output cannot be recalled. Remote revocation becomes
/// known only when that side checks its local state; display never opens its DB.
/// A held Event belongs to the caller, not a queue or history retained here.
pub struct SharedChat {
    instance: [u8; 16],
    generation: u64,
    binding: Option<Binding>,
    accepted: bool,
    ends: [Endpoint; 2],
    directions: [Direction; 2],
}
impl SharedChat {
    pub fn new() -> Result<Self> {
        let mut instance = [0; 16];
        getrandom::fill(&mut instance).map_err(|_| Error::Entropy)?;
        Ok(Self {
            instance,
            generation: 0,
            binding: None,
            accepted: false,
            ends: [Endpoint::default(), Endpoint::default()],
            directions: [Direction::default(), Direction::default()],
        })
    }
    fn operator(board: &mut Board, actor: &Session) -> Result<()> {
        let tx = board.db.transaction()?;
        current(&tx, &board.identity, actor, true, true)?;
        Ok(())
    }
    fn local_board(&self, side: Side, board: &Board) -> Result<()> {
        if self.ends[side.index()].board != Some(board.identity) {
            return Err(Error::Denied);
        }
        Ok(())
    }
    fn reset_directions(&mut self) {
        self.directions = [Direction::default(), Direction::default()];
    }
    fn invalidate_side(&mut self, side: Side) -> Result<()> {
        let end = &mut self.ends[side.index()];
        end.joined = None;
        let next = end.generation.checked_add(1);
        self.reset_directions();
        match next {
            Some(next) => {
                self.ends[side.index()].generation = next;
                Ok(())
            }
            None => {
                self.accepted = false;
                Err(Error::Invalid("shared participation exhausted"))
            }
        }
    }
    /// Trusted link loss: old offers, previews, joins and lines cannot resume.
    /// A fresh offer, independent acceptance and each local consent are required.
    pub fn disconnect(&mut self) -> Result<()> {
        self.accepted = false;
        self.ends[0].joined = None;
        self.ends[1].joined = None;
        self.reset_directions();
        self.generation = self
            .generation
            .checked_add(1)
            .ok_or(Error::Invalid("shared binding exhausted"))?;
        Ok(())
    }
    /// Offer exactly one distinct shared channel to a specific configured board.
    /// The peer reference supplies only its opaque board identity at setup; it is
    /// never retained or used for remote database queries. A fresh offer may
    /// restart the same conversation. A different pair or scope needs its own
    /// adapter so that neither side inherits another destination's grants.
    pub fn offer(
        &mut self,
        owner: &mut Board,
        actor: &Session,
        invited: &Board,
        owner_name: &str,
        invited_name: &str,
        channel: &str,
    ) -> Result<Offer> {
        Self::operator(owner, actor)?;
        if owner.identity == invited.identity {
            return Err(Error::Denied);
        }
        let owner_name = label(owner_name)?;
        let invited_name = label(invited_name)?;
        if owner_name == invited_name {
            return Err(Error::Invalid("distinct board labels required"));
        }
        let proposed = Binding {
            owner: owner_name,
            subscriber: invited_name,
            channel: shared_channel(channel)?,
        };
        if let Some(existing) = &self.binding {
            self.local_board(Side::Owner, owner)?;
            self.local_board(Side::Subscriber, invited)?;
            if existing != &proposed {
                return Err(Error::Denied);
            }
        }
        self.disconnect()?;
        self.ends[0].board = Some(owner.identity);
        self.ends[1].board = Some(invited.identity);
        self.binding = Some(proposed);
        Ok(Offer {
            instance: self.instance,
            binding: self.generation,
        })
    }
    /// Consume the exact offer on the invited board with its independent sysop.
    pub fn accept(&mut self, board: &mut Board, actor: &Session, offer: Offer) -> Result<()> {
        self.local_board(Side::Subscriber, board)?;
        Self::operator(board, actor)?;
        if self.binding.is_none()
            || self.accepted
            || offer.instance != self.instance
            || offer.binding != self.generation
        {
            return Err(Error::Denied);
        }
        self.accepted = true;
        Ok(())
    }
    pub fn withdraw(&mut self, side: Side, board: &mut Board, actor: &Session) -> Result<()> {
        self.local_board(side, board)?;
        Self::operator(board, actor)?;
        self.disconnect()
    }
    fn change_policy(
        &mut self,
        side: Side,
        board: &mut Board,
        actor: &Session,
        who: &str,
    ) -> Result<&mut Policy> {
        self.local_board(side, board)?;
        Self::operator(board, actor)?;
        let who = handle(who)?;
        let member = board
            .db
            .query_row("SELECT id FROM members WHERE handle=?1", [who], |r| {
                r.get(0)
            })
            .optional()?
            .ok_or(Error::NotFound)?;
        let policies = &self.ends[side.index()].policies;
        if !policies.contains_key(&member) && policies.len() >= POLICIES {
            return Err(Error::Invalid("shared policy limit reached"));
        }
        // With a single occupied slot, every pending preview expires when
        // that occupant leaves. A policy edit for someone else cannot let
        // them take it over, and must not interrupt the current speaker.
        if self.ends[side.index()]
            .joined
            .as_ref()
            .is_none_or(|p| p.member == member)
        {
            self.invalidate_side(side)?;
        }
        Ok(self.ends[side.index()].policies.entry(member).or_default())
    }
    /// Eligibility never joins. Deny then regrant cannot restore an old join.
    pub fn set_eligibility(
        &mut self,
        side: Side,
        board: &mut Board,
        actor: &Session,
        who: &str,
        eligible: bool,
    ) -> Result<()> {
        self.change_policy(side, board, actor, who)?.eligible = eligible;
        Ok(())
    }
    /// A ban is independent of eligibility. Unban permits a fresh explicit join.
    pub fn ban(
        &mut self,
        side: Side,
        board: &mut Board,
        actor: &Session,
        who: &str,
        banned: bool,
    ) -> Result<()> {
        self.change_policy(side, board, actor, who)?.banned = banned;
        Ok(())
    }
    /// Remove the single active local participant. Also clears a closed/stale
    /// occupant so a fresh eligible lease can preview and explicitly consent.
    pub fn kick(&mut self, side: Side, board: &mut Board, actor: &Session) -> Result<()> {
        self.local_board(side, board)?;
        Self::operator(board, actor)?;
        self.invalidate_side(side)
    }
    fn active(&self) -> Result<&Binding> {
        if !self.accepted {
            return Err(Error::Denied);
        }
        self.binding.as_ref().ok_or(Error::Denied)
    }
    fn local_member(&mut self, side: Side, board: &mut Board, lease: &ChatLease) -> Result<Member> {
        self.active()?;
        self.local_board(side, board)?;
        if lease.session.board != board.identity {
            return Err(Error::Denied);
        }
        let result = {
            let tx = board.db.transaction()?;
            chat::lease_current(&tx, &board.identity, lease)
        };
        let eligible = self.ends[side.index()]
            .policies
            .get(&lease.session.member)
            .is_some_and(|p| p.eligible && !p.banned);
        if result.is_err() || !eligible {
            if self.ends[side.index()]
                .joined
                .as_ref()
                .is_some_and(|p| p.lease == lease.id)
            {
                self.invalidate_side(side)?;
            }
            return result.and(Err(Error::Denied));
        }
        result
    }
    /// Preview is read-only with respect to participation and never sends text.
    pub fn preview(&mut self, side: Side, board: &mut Board, lease: &ChatLease) -> Result<Preview> {
        self.local_member(side, board, lease)?;
        Ok(Preview {
            plain: self.active()?.scope(),
            channel: self.active()?.channel.clone(),
            join: Join {
                instance: self.instance,
                binding: self.generation,
                participation: self.ends[side.index()].generation,
                side,
                board: board.identity,
                lease: lease.id,
            },
        })
    }
    pub fn decline(&self, _preview: Preview) {}
    fn token(&self, board: &Board, lease: &ChatLease, join: &Join) -> Result<()> {
        self.active()?;
        self.local_board(join.side, board)?;
        if join.instance != self.instance
            || join.binding != self.generation
            || join.participation != self.ends[join.side.index()].generation
            || join.board != board.identity
            || join.lease != lease.id
            || lease.session.board != board.identity
        {
            return Err(Error::Denied);
        }
        Ok(())
    }
    /// Consuming a current preview is the only join path. A new preview never
    /// displaces an existing participation, including one whose lease went stale.
    pub fn confirm(
        &mut self,
        board: &mut Board,
        lease: &ChatLease,
        preview: Preview,
    ) -> Result<Join> {
        let join = preview.join;
        self.token(board, lease, &join)?;
        self.local_member(join.side, board, lease)?;
        let end = &mut self.ends[join.side.index()];
        if end.joined.is_some() {
            return Err(Error::Denied);
        }
        end.joined = Some(Participation {
            lease: lease.id,
            member: lease.session.member,
            epoch: lease.session.epoch,
        });
        Ok(join)
    }
    fn joined(&mut self, board: &mut Board, lease: &ChatLease, join: &Join) -> Result<Member> {
        self.token(board, lease, join)?;
        let member = self.local_member(join.side, board, lease)?;
        if !self.ends[join.side.index()]
            .joined
            .as_ref()
            .is_some_and(|p| {
                p.lease == lease.id
                    && p.member == lease.session.member
                    && p.epoch == lease.session.epoch
            })
        {
            return Err(Error::Denied);
        }
        Ok(member)
    }
    /// Check current participation without sending, receiving or changing local channels.
    pub fn validate(&mut self, board: &mut Board, lease: &ChatLease, join: &Join) -> Result<()> {
        self.joined(board, lease, join).map(|_| ())
    }
    /// Call explicitly on shared chat exit; this does not alter local channels.
    pub fn leave(&mut self, board: &mut Board, lease: &ChatLease, join: &Join) -> Result<()> {
        self.joined(board, lease, join)?;
        self.invalidate_side(join.side)
    }
    /// Only this deliberate body crosses the handoff. No history/draft/presence,
    /// credential, local file reference or caller-supplied author is consulted.
    pub fn send(
        &mut self,
        board: &mut Board,
        lease: &ChatLease,
        join: &Join,
        body: &str,
    ) -> Result<Event> {
        let member = self.joined(board, lease, join)?;
        if self.ends[join.side.peer().index()].joined.is_none() {
            return Err(Error::Denied);
        }
        live_text(body)?;
        let origin = format!("{}@{}", member.handle, self.active()?.home(join.side));
        let direction = &mut self.directions[join.side.index()];
        let Some(sequence) = direction.sent.checked_add(1) else {
            self.disconnect()?;
            return Err(Error::Invalid("shared sequence exhausted"));
        };
        direction.sent = sequence;
        Ok(Event {
            instance: self.instance,
            binding: self.generation,
            participation: [self.ends[0].generation, self.ends[1].generation],
            source: join.side,
            sequence,
            origin,
            body: body.into(),
        })
    }
    /// Recheck only receiving local authority, then accept exactly the next line
    /// from the other side of this binding and both current participations.
    /// Never forwards the received line or writes it into local chat history.
    pub fn display(
        &mut self,
        board: &mut Board,
        lease: &ChatLease,
        join: &Join,
        event: Event,
    ) -> Result<Line> {
        self.joined(board, lease, join)?;
        if event.instance != self.instance
            || event.binding != self.generation
            || event.source != join.side.peer()
            || event.participation != [self.ends[0].generation, self.ends[1].generation]
            || self.ends[event.source.index()].joined.is_none()
        {
            return Err(Error::Denied);
        }
        live_text(&event.body)?;
        let direction = &mut self.directions[event.source.index()];
        let Some(next) = direction.received.checked_add(1) else {
            self.disconnect()?;
            return Err(Error::Invalid("shared sequence exhausted"));
        };
        if event.sequence != next || event.sequence > direction.sent {
            return Err(Error::Denied);
        }
        direction.received = next;
        let binding = self.active()?;
        Ok(Line {
            scope: binding.scope(),
            channel: binding.channel.clone(),
            origin: event.origin,
            body: event.body,
            sequence: event.sequence,
        })
    }
}
fn label(value: &str) -> Result<String> {
    if !(1..=64).contains(&value.len())
        || !value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
    {
        return Err(Error::Invalid(
            "board label needs 1-64 ASCII letters, digits, dots, underscores or hyphens",
        ));
    }
    Ok(value.to_ascii_lowercase())
}
fn shared_channel(value: &str) -> Result<String> {
    if !(2..=32).contains(&value.len())
        || !value.starts_with('#')
        || !value[1..]
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
    {
        return Err(Error::Invalid(
            "shared channel needs # plus 1-31 ASCII letters, digits, underscores or hyphens",
        ));
    }
    Ok(value.to_ascii_lowercase())
}
fn live_text(body: &str) -> Result<()> {
    text(body, chat::CHAT_BODY_BYTES, false)?;
    let lower = body.to_ascii_lowercase();
    // Includes faction-file: and [File: ...], but permits words such as profile:.
    let file_reference = lower
        .match_indices("file:")
        .any(|(offset, _)| !lower[..offset].ends_with(|c: char| c.is_ascii_alphanumeric()));
    if body.trim_start().starts_with('/') || file_reference {
        return Err(Error::Invalid(
            "shared live text excludes commands and file references",
        ));
    }
    Ok(())
}
