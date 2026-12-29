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

    pub(in super::super) fn discarded_at(&self) -> u128 {
        assert!(self.0.endpoint.off());
        assert!(self.0.endpoint.endpoint.active.is_none());
        self.0.origin.elapsed().as_millis()
    }

    pub(in super::super) fn idle_step(
        publisher: &mut Self,
        reader: &mut Self,
        now: u64,
        silent: bool,
    ) -> Result<[Option<(u64, u64)>; 2], Failure> {
        fn pulse(
            source: &mut Native,
            destination: &mut Native,
            now: u64,
            silent: bool,
        ) -> Result<Option<(u64, u64)>, Failure> {
            if !source.probe(now)? {
                return Ok(None);
            }
            let sent = source
                .endpoint
                .session
                .as_ref()
                .unwrap()
                .challenges
                .last()
                .unwrap()
                .sent;
            if !silent {
                assert_eq!(destination.read(now), Ok(None));
                assert_eq!(source.read(now), Ok(None));
                let run = source.endpoint.session.as_ref().unwrap();
                assert!(run.challenges.is_empty());
                assert_eq!(run.deadline, sent + EXPIRY);
            }
            Ok(Some((sent, source.endpoint.deadline().unwrap())))
        }
        Ok([
            pulse(&mut publisher.0, &mut reader.0, now, silent)?,
            pulse(&mut reader.0, &mut publisher.0, now, silent)?,
        ])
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

#[cfg(deliver_reply)]
impl Link {
    pub(in super::super) fn request_reply(sender: &mut Self, peer: &mut Self) {
        assert_eq!(sender.0.bytes_sent, 0);
        peer.0.pull(0).unwrap();
        assert_eq!(sender.0.read(0), Ok(None));
    }

    pub(in super::super) fn reply_fragment(
        sender: &mut Self,
        peer: &mut Self,
    ) -> Result<(), Failure> {
        let before = sender.0.bytes_sent;
        if let Err(error) = sender.0.fragment(0) {
            assert_eq!(sender.0.bytes_sent, before);
            return Err(error);
        }
        assert!(sender.0.bytes_sent > before);
        let complete = !sender.0.endpoint.pending();
        assert_eq!(peer.0.read(0), Ok(complete.then_some(New)));
        assert_eq!(peer.0.tls.ssl().version_str(), "TLSv1.3");
        Ok(())
    }

    pub(in super::super) fn observe_stop(&mut self) {
        assert_eq!(self.0.read(0), Err(Stop));
        assert!(self.0.endpoint.off());
    }
}
