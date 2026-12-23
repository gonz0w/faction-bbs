//! One endpoint. Only the test transport supplies authenticated facts.
//! No peer board, remote grant or shared mutable index enters this module.
use super::*;
use std::rc::Rc;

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

// The test transport presents both received data and its independent
// assertion. The second copy is transient and never enters the receipt store.
#[derive(Clone)]
pub(super) struct Delivery {
    pub(super) record: Record,
    authenticated: Option<Rc<Record>>,
    original: Option<Rc<Record>>,
}
impl Delivery {
    // Fault injection only. Model an authenticated peer returning local data.
    pub(super) fn with_authenticated_wire(&self, wire: &str) -> Self {
        let mut altered = self.clone();
        altered.record.wire = wire.into();
        altered.authenticated = Some(Rc::new(altered.record.clone()));
        altered
    }
    // Model conflicting assertions from an otherwise trusted publisher.
    pub(super) fn conflicting_claim(mut self) -> Self {
        self.original = self.authenticated.clone();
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
    generation: Generation,
    invitation: Invitation,
    pending: Option<Grant>,
    exports: Vec<(String, i64)>,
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
            generation: generation.clone(),
            invitation,
            pending: None,
            exports: Vec::new(),
            receipts: Vec::new(),
        });
        true
    }
    pub(super) fn stop(&mut self) {
        self.challenge = None;
        if let Some(run) = self.active.take() {
            self.site
                .board
                .remove_invitation(&self.site.root, &run.invitation)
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
        let Ok(preview) = s.board.preview_article(&s.author, &run.invitation, post) else {
            return false;
        };
        assert_eq!(preview.peer(), ("harbor", PEERS[1 - self.side]));
        let Ok(grant) = s.board.consent_article(&s.author, &run.invitation, preview) else {
            return false;
        };
        run.pending = Some(Grant(post, grant));
        true
    }
    pub(super) fn release(&mut self) -> Result<Delivery, Failure> {
        let run = self.active.as_mut().ok_or(Stop)?;
        let Grant(post, grant) = run.pending.take().ok_or(Stop)?;
        if run.exports.len() >= 16 {
            return Err(Full);
        }
        let s = &mut self.site;
        let Ok(wire) = s.board.invited_article(&s.author, &run.invitation, &grant) else {
            self.stop();
            return Err(Stop);
        };
        let Ok(id) = identity(&wire) else {
            self.stop();
            return Err(Stop);
        };
        if run.exports.iter().any(|(key, _)| key == &id)
            || run.receipts.iter().any(|(key, _)| key == &id)
        {
            self.stop();
            return Err(Stop);
        }
        run.exports.push((id, post));
        let record = Record {
            sender: PEERS[self.side],
            recipient: PEERS[1 - self.side],
            room: 1,
            generation: run.generation.clone(),
            position: Some(run.exports.len()),
            wire,
        };
        let evidence = Rc::new(record.clone());
        Ok(Delivery {
            authenticated: Some(evidence.clone()),
            record,
            original: Some(evidence),
        })
    }
    pub(super) fn publish(&mut self, body: &str) -> Delivery {
        let post = self.site.post(body);
        assert!(self.stage(post));
        self.release().unwrap()
    }
    pub(super) fn revoke(&mut self, post: i64) {
        let s = &mut self.site;
        let run = self.active.as_mut().unwrap();
        s.board
            .withdraw_article(&s.author, &run.invitation, post)
            .unwrap();
        if matches!(&run.pending, Some(Grant(id, _)) if *id == post) {
            run.pending = None;
        }
    }
    pub(super) fn withdraw(&mut self, index: usize) {
        let post = self.active.as_ref().unwrap().exports[index].1;
        self.revoke(post);
    }
    pub(super) fn exports(&self) -> usize {
        self.active.as_ref().unwrap().exports.len()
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
}

impl Active {
    fn accept(&mut self, side: usize, delivery: &Delivery) -> Result<Outcome, Failure> {
        let f = &delivery.record;
        if f.wire.len() > 4096
            || delivery.authenticated.as_deref() != Some(f)
            || f.sender != PEERS[1 - side]
            || f.recipient != PEERS[side]
            || f.room != 1
            || f.generation != self.generation
        {
            return Err(Stop);
        }
        let index = f.position.and_then(|p| p.checked_sub(1)).ok_or(Stop)?;
        if index > self.receipts.len() || index >= 16 {
            return Err(Stop);
        }
        let id = identity(&f.wire)?;
        if self.exports.iter().any(|(local, _)| local == &id) {
            return Ok(Reflected);
        }
        if delivery.original.as_deref() != Some(f) {
            return Err(Stop);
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
