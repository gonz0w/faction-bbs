//! Local publisher for the offline pair. Only this module can issue evidence.
//! Transport data cannot construct or alter a publication.
use super::*;

#[derive(Clone)]
pub(super) struct Publication {
    record: Rc<Record>,
    peer: [u8; 16],
}

impl Publication {
    pub(super) fn stream(&self) -> Result<Assertion, Failure> {
        let mut bytes = stream::encode(&self.record)?;
        bytes[..4].copy_from_slice(b"P541");
        Ok(Assertion {
            peer: self.peer,
            bytes: std::io::Cursor::new(bytes),
            chunk: 3,
        })
    }
    pub(super) fn matches(&self, record: &Record) -> bool {
        self.record.as_ref() == record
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
        grant: Grant,
        receipts: &[(String, Option<String>)],
    ) -> Result<Delivery, Failure> {
        self.release_retained(site, grant, receipts)
            .map(|(delivery, _)| delivery)
    }

    // The native test carrier keeps this original local grant while sending
    // the article and proof in separate operations. It never crosses the wire.
    pub(super) fn release_retained(
        &mut self,
        site: &mut Site,
        Grant(post, grant): Grant,
        receipts: &[(String, Option<String>)],
    ) -> Result<(Delivery, Grant), Failure> {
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
        let original = Publication {
            record: Rc::new(record.clone()),
            peer: PEERS[self.side],
        };
        Ok((
            Delivery {
                authenticated: Some(Rc::new(record.clone())),
                record,
                original: Some(original),
            },
            Grant(post, grant),
        ))
    }
}

// Owned bytes plus the publisher identity supplied by the synthetic carrier.
// Only Publication::stream can construct this reader. It holds no board/grant
// or shared pointer. A real carrier must establish this binding independently.
pub(in crate::model::independent) struct Assertion {
    peer: [u8; 16],
    bytes: std::io::Cursor<Vec<u8>>,
    chunk: usize,
}
impl Assertion {
    pub(super) fn peer(&self) -> [u8; 16] {
        self.peer
    }
    // Narrow fault injection never issues a new carrier or publication.
    pub(in crate::model::independent) fn fault(&mut self, fault: usize) {
        let bytes = self.bytes.get_mut();
        match fault {
            0 => bytes.clear(),
            1 => {
                bytes.pop();
            }
            2 => bytes.push(0),
            3 => bytes[..4].copy_from_slice(b"A541"),
            4 => self.peer = [0; 16],
            5 => bytes[111] ^= 1,
            _ => panic!("unknown test fault"),
        }
    }
}
impl std::io::Read for Assertion {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        assert!(buffer.len() <= 111);
        let limit = buffer.len().min(self.chunk);
        std::io::Read::read(&mut self.bytes, &mut buffer[..limit])
    }
}
