//! #581 bridge to the existing verified native private-pull carrier.
use super::*;

pub(in super::super) struct Link(Native);

impl Link {
    pub(in super::super) fn pair() -> (Self, Self, Owned) {
        let (publisher, reader, owned) = super::pair();
        (Self(publisher), Self(reader), owned)
    }

    pub(in super::super) fn offline(&self) -> &Offline {
        &self.0.endpoint
    }

    pub(in super::super) fn offline_mut(&mut self) -> &mut Offline {
        &mut self.0.endpoint
    }

    pub(in super::super) fn check(&mut self, now: u64) -> Result<(), Failure> {
        self.0.check(now)
    }

    pub(in super::super) fn stop(&mut self) {
        self.0.stop();
    }

    pub(in super::super) fn transfer(publisher: &mut Self, reader: &mut Self, body: &str) {
        super::stage(&mut publisher.0, body);
        let pending = publisher
            .0
            .endpoint
            .session
            .as_ref()
            .unwrap()
            .pending
            .as_ref()
            .unwrap();
        let expected_wire = pending.record.wire.clone();
        let expected_size = pending.bytes.len();
        assert_eq!(
            Article::parse(expected_wire.as_bytes()).unwrap().body(),
            body
        );
        reader.0.pull(0).unwrap();
        assert_eq!(publisher.0.read(0), Ok(None));
        while publisher.0.endpoint.pending() {
            publisher.0.fragment(0).unwrap();
            let complete = !publisher.0.endpoint.pending();
            assert_eq!(
                reader.0.read(0),
                Ok(if complete { Some(New) } else { None })
            );
            assert_eq!(
                reader.0.endpoint.endpoint.visible().len(),
                usize::from(complete)
            );
        }
        assert_eq!(publisher.0.bytes_sent, expected_size);
        let active = reader.0.endpoint.endpoint.active.as_ref().unwrap();
        assert_eq!(active.receipts.len(), 1);
        assert_eq!(
            active.receipts[0].1.as_deref(),
            Some(expected_wire.as_str())
        );
        assert_eq!(reader.0.tls.ssl().version_str(), "TLSv1.3");
        eprintln!("peer581=verified");
    }

    pub(in super::super) fn disconnect(publisher: &mut Self, reader: &mut Self) {
        publisher.0.stop();
        assert_eq!(reader.0.read(0), Err(Stop));
        assert!(reader.0.endpoint.off());
        assert!(reader.0.endpoint.endpoint.active.is_none());
        eprintln!("peer581=lost");
    }

    pub(in super::super) fn reject_untrusted() {
        // The inherited negative matrix verifies missing/wrong client identity,
        // unrelated server trust, and refusal after each listener closes.
        super::missing_or_mismatched_client_certificate_or_server_trust_cannot_reach_the_greeting();
        eprintln!("peer581=rejected");
    }
}
