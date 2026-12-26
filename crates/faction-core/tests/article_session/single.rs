//! #552 offline private response. Carrier identity is injected, never inferred
//! from framing. This test does not authenticate a network or adopt a protocol.
use super::*;

const MAX_RESPONSE: usize = 2 + 4 + 16 + 1 + 255 + stream::MAX_FRAME;
const HEARTBEAT: u64 = 5_000;
const EXPIRY: u64 = 15_000;

#[derive(Clone, Debug, PartialEq)]
struct Binding {
    sender: [u8; 16],
    recipient: [u8; 16],
    connection: [u8; 16],
    generation: Generation,
}

#[derive(Clone)]
pub(super) struct Chunk {
    binding: Binding,
    bytes: Vec<u8>,
    transfer: usize,
    offset: usize,
    authenticated: Rc<Fragment>,
}

// This immutable fact represents the injected carrier's integrity guarantee.
// It is never encoded or sent. A live implementation must obtain the same
// guarantee from its authenticated transport, independently of response data.
struct Fragment {
    binding: Binding,
    bytes: Vec<u8>,
    transfer: usize,
    offset: usize,
}

impl Chunk {
    fn authenticated(binding: Binding, transfer: usize, offset: usize, bytes: Vec<u8>) -> Self {
        let authenticated = Rc::new(Fragment {
            binding: binding.clone(),
            bytes: bytes.clone(),
            transfer,
            offset,
        });
        Self {
            binding,
            bytes,
            transfer,
            offset,
            authenticated,
        }
    }
    fn intact(&self) -> bool {
        self.binding == self.authenticated.binding
            && self.bytes == self.authenticated.bytes
            && self.transfer == self.authenticated.transfer
            && self.offset == self.authenticated.offset
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Challenge {
    binding: Binding,
    serial: u64,
    sent: u64,
}

#[derive(Clone)]
pub(super) struct Reply {
    binding: Binding,
    challenge: Challenge,
}

struct Pending {
    grant: Grant,
    record: Record,
    bytes: Vec<u8>,
    offset: usize,
}

struct Session {
    binding: Binding,
    deadline: u64,
    next: u64,
    last: u64,
    serial: u64,
    acknowledged: u64,
    challenges: Vec<Challenge>,
    pending: Option<Pending>,
    incoming: Vec<u8>,
    receiving: Option<usize>,
}

pub(super) struct Offline {
    pub(super) endpoint: Endpoint,
    session: Option<Session>,
}

impl Offline {
    // Both independently approved endpoints receive this connection identity
    // from a synthetic mutually authenticated carrier, outside received bytes.
    pub(super) fn new(endpoint: Endpoint, connection: [u8; 16], now: u64) -> Self {
        let run = endpoint.active.as_ref().unwrap();
        let binding = Binding {
            sender: PEERS[endpoint.side],
            recipient: PEERS[1 - endpoint.side],
            connection,
            generation: run.publisher.generation().clone(),
        };
        Self {
            endpoint,
            session: Some(Session {
                binding,
                deadline: now.checked_add(EXPIRY).unwrap(),
                next: now.checked_add(HEARTBEAT).unwrap(),
                last: now,
                serial: 0,
                acknowledged: 0,
                challenges: Vec::new(),
                pending: None,
                incoming: Vec::new(),
                receiving: None,
            }),
        }
    }

    pub(super) fn stop(&mut self) {
        // The model owns both directions on this endpoint. Transport-held
        // fragments are outside it and cannot authorize a later connection.
        if let Some(mut run) = self.session.take() {
            run.incoming.fill(0);
            if let Some(mut pending) = run.pending.take() {
                pending.bytes.fill(0);
                pending.record.wire.clear();
            }
        }
        self.endpoint.stop();
    }

    pub(super) fn off(&self) -> bool {
        assert_eq!(self.session.is_none(), self.endpoint.off());
        self.session.is_none()
    }

    pub(super) fn deadline(&self) -> Option<u64> {
        self.session.as_ref().map(|run| run.deadline)
    }

    // A backward, overflowing or expired clock is uncertain history. Checking
    // before every action prevents a late reply from reviving the session.
    pub(super) fn check(&mut self, now: u64) -> Result<(), Failure> {
        let valid = self.session.as_mut().is_some_and(|run| {
            if now < run.last || now >= run.deadline || self.endpoint.off() {
                return false;
            }
            run.last = now;
            true
        });
        if !valid {
            self.stop();
            return Err(Stop);
        }
        Ok(())
    }

    pub(super) fn prepare(&mut self, now: u64) -> Result<(), Failure> {
        self.check(now)?;
        let result = (|| {
            let session = self.session.as_mut().ok_or(Stop)?;
            if session.pending.is_some() {
                return Err(Stop);
            }
            let run = self.endpoint.active.as_mut().ok_or(Stop)?;
            let grant = run.pending.take().ok_or(Stop)?;
            let (delivery, grant) =
                run.publisher
                    .release_retained(&mut self.endpoint.site, grant, &run.receipts)?;
            let bytes = response(&delivery.record, session.binding.connection)?;
            session.pending = Some(Pending {
                grant,
                record: delivery.record,
                bytes,
                offset: 0,
            });
            Ok(())
        })();
        if matches!(result, Err(Stop)) {
            self.stop();
        }
        result
    }

    pub(super) fn pending(&self) -> bool {
        self.session
            .as_ref()
            .is_some_and(|run| run.pending.is_some())
    }

    // One bounded byte handoff. Recheck the retained exact local grant before
    // every fragment, including when a moderation callback has been delayed.
    pub(super) fn send(&mut self, now: u64, count: usize) -> Result<Chunk, Failure> {
        self.check(now)?;
        let result = (|| {
            if !(1..=64).contains(&count) {
                return Err(Stop);
            }
            let run = self.session.as_mut().ok_or(Stop)?;
            let pending = run.pending.as_mut().ok_or(Stop)?;
            let active = self.endpoint.active.as_ref().ok_or(Stop)?;
            let wire = self
                .endpoint
                .site
                .board
                .invited_article(
                    &self.endpoint.site.author,
                    active.publisher.invitation(),
                    &pending.grant.1,
                )
                .map_err(|_| Stop)?;
            if wire != pending.record.wire
                || response(&pending.record, run.binding.connection)? != pending.bytes
            {
                return Err(Stop);
            }
            let offset = pending.offset;
            let transfer = pending.record.position.ok_or(Stop)?;
            let end = pending.bytes.len().min(pending.offset + count);
            let bytes = pending.bytes[pending.offset..end].to_vec();
            pending.offset = end;
            if end == pending.bytes.len() {
                run.pending = None;
            }
            Ok(Chunk::authenticated(
                run.binding.clone(),
                transfer,
                offset,
                bytes,
            ))
        })();
        if result.is_err() {
            self.stop();
        }
        result
    }

    pub(super) fn receive(&mut self, now: u64, chunk: &Chunk) -> Result<Option<Outcome>, Failure> {
        self.check(now)?;
        let result = (|| {
            let run = self.session.as_mut().ok_or(Stop)?;
            if !chunk.intact()
                || !run.binding.peer(&chunk.binding)
                || chunk.bytes.is_empty()
                || chunk.bytes.len() > 64
                || chunk.offset != run.incoming.len()
                || run
                    .receiving
                    .is_some_and(|transfer| transfer != chunk.transfer)
            {
                return Err(Stop);
            }
            if run.incoming.len() + chunk.bytes.len() > MAX_RESPONSE {
                return Err(Stop);
            }
            run.receiving = Some(chunk.transfer);
            run.incoming.extend_from_slice(&chunk.bytes);
            if run.incoming.len() < 2 {
                return Ok(None);
            }
            let length = u16::from_be_bytes(run.incoming[..2].try_into().unwrap()) as usize + 2;
            if !(2 + 4 + 16 + 1 + 111..=MAX_RESPONSE).contains(&length)
                || run.incoming.len() > length
            {
                return Err(Stop);
            }
            if run.incoming.len() < length {
                return Ok(None);
            }
            let mut bytes = std::mem::take(&mut run.incoming);
            let transfer = run.receiving.take().ok_or(Stop)?;
            let outcome = (|| {
                if &bytes[2..6] != b"S552" || bytes[6..22] != run.binding.connection {
                    return Err(Stop);
                }
                let end = 23 + bytes[22] as usize;
                let id = std::str::from_utf8(bytes.get(23..end).ok_or(Stop)?).map_err(|_| Stop)?;
                let record = stream::decode(&mut bytes.get(end..).ok_or(Stop)?, false)?;
                if record.position != Some(transfer) || identity(&record.wire)? != id {
                    return Err(Stop);
                }
                self.endpoint
                    .active
                    .as_mut()
                    .ok_or(Stop)?
                    .accept_verified(self.endpoint.side, &record)
                    .map(Some)
            })();
            bytes.fill(0);
            outcome
        })();
        if result.is_err() {
            self.stop();
        }
        result
    }

    pub(super) fn challenge(&mut self, now: u64) -> Result<Option<Challenge>, Failure> {
        self.check(now)?;
        let run = self.session.as_mut().ok_or(Stop)?;
        if now < run.next {
            return Ok(None);
        }
        // At most three unacknowledged challenges fit in a live 15s window.
        if run.challenges.len() == 3 {
            self.stop();
            return Err(Stop);
        }
        let Some(next) = now.checked_add(HEARTBEAT) else {
            self.stop();
            return Err(Stop);
        };
        let Some(serial) = run.serial.checked_add(1) else {
            self.stop();
            return Err(Stop);
        };
        run.serial = serial;
        run.next = next;
        let challenge = Challenge {
            binding: run.binding.clone(),
            serial,
            sent: now,
        };
        run.challenges.push(challenge.clone());
        Ok(Some(challenge))
    }

    pub(super) fn answer(&mut self, now: u64, challenge: &Challenge) -> Result<Reply, Failure> {
        self.check(now)?;
        let run = self.session.as_ref().ok_or(Stop)?;
        if !run.binding.peer(&challenge.binding) {
            self.stop();
            return Err(Stop);
        }
        Ok(Reply {
            binding: run.binding.clone(),
            challenge: challenge.clone(),
        })
    }

    pub(super) fn reply(&mut self, now: u64, reply: &Reply) -> Result<(), Failure> {
        self.check(now)?;
        let run = self.session.as_mut().ok_or(Stop)?;
        let challenge = &reply.challenge;
        if !run.binding.peer(&reply.binding)
            || challenge.binding != run.binding
            || challenge.serial <= run.acknowledged
            || !run.challenges.contains(challenge)
        {
            self.stop();
            return Err(Stop);
        }
        let Some(deadline) = challenge.sent.checked_add(EXPIRY) else {
            self.stop();
            return Err(Stop);
        };
        if now >= deadline {
            self.stop();
            return Err(Stop);
        }
        run.deadline = deadline;
        run.acknowledged = challenge.serial;
        run.challenges.retain(|old| old.serial > challenge.serial);
        Ok(())
    }
}

fn response(record: &Record, connection: [u8; 16]) -> Result<Vec<u8>, Failure> {
    let id = identity(&record.wire)?;
    let mut bytes = vec![0; 2];
    bytes.extend_from_slice(b"S552");
    bytes.extend_from_slice(&connection);
    bytes.push(u8::try_from(id.len()).map_err(|_| Stop)?);
    bytes.extend_from_slice(id.as_bytes());
    bytes.extend_from_slice(&stream::encode(record)?);
    if bytes.len() > MAX_RESPONSE {
        return Err(Stop);
    }
    let count = u16::try_from(bytes.len() - 2).map_err(|_| Stop)?;
    bytes[..2].copy_from_slice(&count.to_be_bytes());
    Ok(bytes)
}

impl Binding {
    fn peer(&self, other: &Self) -> bool {
        self.sender == other.recipient
            && self.recipient == other.sender
            && self.connection == other.connection
            && self.generation == other.generation
    }
}

#[path = "single_tests.rs"]
mod tests;
