//! Local publisher for the offline pair. Only this module can issue evidence.
//! Transport data cannot construct or alter a publication.
use super::*;

#[derive(Clone)]
pub(super) struct Publication(Rc<Record>);

impl Publication {
    pub(super) fn matches(&self, record: &Record) -> bool {
        self.0.as_ref() == record
    }
}

pub(super) struct Publisher {
    side: usize,
    generation: Generation,
    invitation: Invitation,
    exports: Vec<(String, i64)>,
}

impl Publisher {
    // Called only after Endpoint::begin verifies both independent approvals.
    pub(super) fn new(side: usize, generation: Generation, invitation: Invitation) -> Self {
        Self {
            side,
            generation,
            invitation,
            exports: Vec::new(),
        }
    }

    pub(super) fn invitation(&self) -> &Invitation {
        &self.invitation
    }

    pub(super) fn generation(&self) -> &Generation {
        &self.generation
    }

    pub(super) fn exports(&self) -> &[(String, i64)] {
        &self.exports
    }

    pub(super) fn exported(&self, id: &str) -> bool {
        self.exports.iter().any(|(key, _)| key == id)
    }

    pub(super) fn release(
        &mut self,
        site: &mut Site,
        Grant(post, grant): Grant,
        receipts: &[(String, Option<String>)],
    ) -> Result<Delivery, Failure> {
        if self.exports.len() >= 16 {
            return Err(Full);
        }
        // This snapshot rechecks authorship, grant, destination, moderation,
        // invitation, current approval and complete canonical bytes.
        let wire = site
            .board
            .invited_article(&site.author, &self.invitation, &grant)
            .map_err(|_| Stop)?;
        let id = identity(&wire)?;
        if self.exported(&id) || receipts.iter().any(|(key, _)| key == &id) {
            return Err(Stop);
        }
        // Reserve the ID before any byte or evidence leaves the publisher.
        self.exports.push((id, post));
        let record = Record {
            sender: PEERS[self.side],
            recipient: PEERS[1 - self.side],
            room: 1,
            generation: self.generation.clone(),
            position: Some(self.exports.len()),
            wire,
        };
        let original = Publication(Rc::new(record.clone()));
        Ok(Delivery {
            authenticated: Some(Rc::new(record.clone())),
            record,
            original: Some(original),
        })
    }
}
