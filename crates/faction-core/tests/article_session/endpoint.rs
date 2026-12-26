//! One endpoint. Only the test transport supplies authenticated facts.
//! No peer board, remote grant or shared mutable index enters this module.
use super::*;
use std::rc::Rc;
#[path = "publisher.rs"]
mod publisher;
use publisher::{Assertion, Publication, Publisher};
#[path = "stream.rs"]
mod stream;

type Generation = [String; 2];

#[derive(Clone)]
pub(super) struct Approval {
    side: usize,
    generation: Generation,
}

#[derive(Clone, PartialEq)]
pub(super) struct Record {
    pub(super) sender: [u8; 16],
    pub(super) recipient: [u8; 16],
    pub(super) room: i64,
    generation: Generation,
    pub(super) position: Option<usize>,
    pub(super) wire: String,
}

// The test transport presents received data and its independent assertion.
// Original publication comes only from the local publisher's sealed handoff.
#[derive(Clone)]
pub(super) struct Delivery {
    pub(super) record: Record,
    authenticated: Option<Rc<Record>>,
    original: Option<Publication>,
}
impl Delivery {
    pub(super) fn streams(&self) -> Result<(Vec<u8>, Assertion), Failure> {
        Ok((
            stream::encode(&self.record)?,
            self.original.as_ref().ok_or(Stop)?.stream()?,
        ))
    }
    // Fault injection only. Model an authenticated peer returning local data.
    pub(super) fn with_authenticated_wire(&self, wire: &str) -> Self {
        let mut altered = self.clone();
        altered.record.wire = wire.into();
        altered.authenticated = Some(Rc::new(altered.record.clone()));
        altered
    }
    // A peer can repeat its transport claim, but cannot mint publication
    // evidence for substituted bytes. A dishonest issuer remains a trust risk.
    pub(super) fn conflicting_claim(mut self) -> Self {
        self.authenticated = Some(Rc::new(self.record.clone()));
        self
    }
    pub(super) fn without_origin(mut self) -> Self {
        self.original = None;
        self
    }
    pub(super) fn without_transport(mut self) -> Self {
        self.authenticated = None;
        self
    }
}

struct Active {
    publisher: Publisher,
    pending: Option<Grant>,
    receipts: Vec<(String, Option<String>)>,
}

pub(super) struct Endpoint {
    pub(super) site: Site,
    side: usize,
    challenge: Option<String>,
    active: Option<Active>,
}

impl Endpoint {
    pub(super) fn new(site: Site, side: usize) -> Self {
        Self {
            site,
            side,
            challenge: None,
            active: None,
        }
    }
    pub(super) fn challenge(&mut self) -> String {
        assert!(self.active.is_none());
        let nonce = request_id().unwrap();
        self.challenge = Some(nonce.clone());
        nonce
    }
    pub(super) fn approve(&self, generation: &Generation) -> Approval {
        assert_eq!(self.challenge.as_ref(), Some(&generation[self.side]));
        Approval {
            side: self.side,
            generation: generation.clone(),
        }
    }
    pub(super) fn begin(&mut self, approvals: &[Approval; 2]) -> bool {
        let generation = &approvals[A].generation;
        if self.active.is_some()
            || approvals[A].side != A
            || approvals[B].side != B
            || generation != &approvals[B].generation
            || generation[A] == generation[B]
            || self.challenge.take().as_ref() != Some(&generation[self.side])
        {
            return false;
        }
        let s = &mut self.site;
        let invitation = s
            .board
            .invite_room(&s.root, 1, "harbor", PEERS[1 - self.side])
            .unwrap();
        self.active = Some(Active {
            publisher: Publisher::new(self.side, generation.clone(), invitation),
            pending: None,
            receipts: Vec::new(),
        });
        true
    }
    pub(super) fn stop(&mut self) {
        self.challenge = None;
        if let Some(run) = self.active.take() {
            self.site
                .board
                .remove_invitation(&self.site.root, run.publisher.invitation())
                .unwrap();
        }
    }
    pub(super) fn restore(&mut self, snapshot: &Path, dest: &Path) {
        self.stop();
        faction_core::restore_local(snapshot, dest).unwrap();
        self.site = Site::open(dest, &self.site.pass);
    }
    pub(super) fn off(&self) -> bool {
        self.active.is_none()
    }
    pub(super) fn stage(&mut self, post: i64) -> bool {
        let Some(run) = self.active.as_mut() else {
            return false;
        };
        if run.pending.is_some() {
            return false;
        }
        let s = &mut self.site;
        let Ok(preview) = s
            .board
            .preview_article(&s.author, run.publisher.invitation(), post)
        else {
            return false;
        };
        assert_eq!(preview.peer(), ("harbor", PEERS[1 - self.side]));
        let Ok(grant) = s
            .board
            .consent_article(&s.author, run.publisher.invitation(), preview)
        else {
            return false;
        };
        run.pending = Some(Grant(post, grant));
        true
    }
    pub(super) fn release(&mut self) -> Result<Delivery, Failure> {
        let run = self.active.as_mut().ok_or(Stop)?;
        let grant = run.pending.take().ok_or(Stop)?;
        let result = run.publisher.release(&mut self.site, grant, &run.receipts);
        if matches!(result, Err(Stop)) {
            self.stop();
        }
        result
    }
    pub(super) fn publish(&mut self, body: &str) -> Delivery {
        let post = self.site.post(body);
        assert!(self.stage(post));
        self.release().unwrap()
    }
    pub(super) fn revoke(&mut self, post: i64) {
        self.withdraw_at_source(post);
        let run = self.active.as_mut().unwrap();
        if matches!(&run.pending, Some(Grant(id, _)) if *id == post) {
            run.pending = None;
        }
    }
    // Delay the adapter's cancellation callback to exercise a stale grant.
    pub(super) fn withdraw_at_source(&mut self, post: i64) {
        let s = &mut self.site;
        let run = self.active.as_mut().unwrap();
        s.board
            .withdraw_article(&s.author, run.publisher.invitation(), post)
            .unwrap();
    }
    pub(super) fn moderate_at_source(&mut self, post: i64) {
        let s = &mut self.site;
        let run = self.active.as_mut().unwrap();
        s.board
            .hold_article(&s.root, run.publisher.invitation(), post)
            .unwrap();
    }
    pub(super) fn withdraw(&mut self, index: usize) {
        let post = self.active.as_ref().unwrap().publisher.exports()[index].1;
        self.revoke(post);
    }
    pub(super) fn exports(&self) -> usize {
        self.active.as_ref().unwrap().publisher.exports().len()
    }
    pub(super) fn exported(&self, wire: &str) -> bool {
        let id = identity(wire).unwrap();
        self.active.as_ref().unwrap().publisher.exported(&id)
    }
    pub(super) fn hide(&mut self, index: usize) {
        self.active.as_mut().unwrap().receipts[index].1 = None;
    }
    pub(super) fn visible(&self) -> Vec<&str> {
        self.active
            .as_ref()
            .unwrap()
            .receipts
            .iter()
            .filter_map(|(_, text)| text.as_deref())
            .collect()
    }
    pub(super) fn read(&mut self, f: &Delivery) -> Result<Outcome, Failure> {
        let result = self.active.as_mut().ok_or(Stop)?.accept(self.side, f);
        if result.is_err() {
            self.stop()
        }
        result
    }
    // The fixture supplies the peer established independently of both streams.
    // A real carrier must authenticate and bind the assertion stream itself.
    pub(super) fn read_streams(
        &mut self,
        article: &mut impl std::io::Read,
        assertion: &mut Assertion,
    ) -> Result<Outcome, Failure> {
        let result = (|| {
            let active = self.active.as_mut().ok_or(Stop)?;
            if assertion.peer() != PEERS[1 - self.side] {
                return Err(Stop);
            }
            let record = stream::decode(article, false)?;
            let original = stream::decode(assertion, true)?;
            if record != original {
                return Err(Stop);
            }
            active.accept_verified(self.side, &record)
        })();
        if result.is_err() {
            self.stop();
        }
        result
    }
}

impl Active {
    fn accept(&mut self, side: usize, delivery: &Delivery) -> Result<Outcome, Failure> {
        let f = &delivery.record;
        if delivery.authenticated.as_deref() != Some(f)
            || !delivery.original.as_ref().ok_or(Stop)?.matches(f)
        {
            return Err(Stop);
        }
        self.accept_verified(side, f)
    }
    fn accept_verified(&mut self, side: usize, f: &Record) -> Result<Outcome, Failure> {
        if f.wire.len() > 4096
            || f.sender != PEERS[1 - side]
            || f.recipient != PEERS[side]
            || f.room != 1
            || &f.generation != self.publisher.generation()
        {
            return Err(Stop);
        }
        let index = f.position.and_then(|p| p.checked_sub(1)).ok_or(Stop)?;
        if index > self.receipts.len() || index >= 16 {
            return Err(Stop);
        }
        let id = identity(&f.wire)?;
        if self.publisher.exported(&id) {
            return Ok(Reflected);
        }
        if let Some((saved, copy)) = self.receipts.get(index) {
            if saved != &id {
                return Err(Stop);
            }
            return match copy {
                None => Ok(Reserved),
                Some(previous) if previous == &f.wire => Ok(Duplicate),
                _ => Err(Stop),
            };
        }
        if self.receipts.iter().any(|(key, _)| key == &id) {
            return Err(Stop);
        }
        self.receipts.push((id, Some(f.wire.clone())));
        Ok(New)
    }
}

#[path = "single.rs"]
mod single;
