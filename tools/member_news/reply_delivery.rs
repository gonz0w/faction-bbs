//! #611. The original reader becomes the sender for one private pull.
use super::*;
use faction_core::Session as Member;

impl Receipt {
    pub(crate) fn received_reply(&self) -> Vec<&str> {
        self.publisher.endpoint.visible()
    }

    pub(crate) fn deliver_reply(
        &mut self,
        member: Rc<Member>,
        line: &[u8],
        case: &str,
    ) -> &'static str {
        let authorized = self.authorize_reply(&member, line);
        assert!(self.authorize_reply(&member, line).is_none());
        assert!(self.offer_reply(&member).is_none());
        self.check_local_only();
        let Some((grant, wire)) = authorized else {
            return "denied exports=0 visible=0";
        };
        let peer = &mut self.publisher.endpoint.site;
        let before = peer.local();
        let cursor = peer.board.unread_cursor(&peer.author, 1).unwrap();

        // Move the approving login into the carrier's author slot. Never
        // reauthenticate, create another article or obtain another grant.
        let post = self.saved.as_ref().unwrap().id;
        assert_eq!(grant.0, post);
        self.reader.endpoint.site.author = Rc::try_unwrap(member).ok().unwrap();
        self.reader.endpoint.active.as_mut().unwrap().pending = Some(grant);
        let now = self.reader.session.as_ref().unwrap().last;
        self.reader.prepare(now).unwrap();
        let record = &self
            .reader
            .session
            .as_ref()
            .unwrap()
            .pending
            .as_ref()
            .unwrap()
            .record;
        assert_eq!(
            (
                record.sender,
                record.recipient,
                record.room,
                record.position
            ),
            (PEERS[B], PEERS[A], 1, Some(1))
        );
        assert_eq!(record.wire, wire);
        assert_eq!(self.reader.endpoint.exports(), 1);
        if let (ReceiptEndpoint::Live(sender), ReceiptEndpoint::Live(peer)) =
            (&mut self.reader, &mut self.publisher)
        {
            super::super::native::Link::request_reply(sender, peer);
        }

        self.send_part().unwrap();
        assert!(self.reader.pending());
        assert!(self.received_reply().is_empty());
        match case {
            "withdrawn" => self.reader.endpoint.withdraw_at_source(post),
            "hidden" => self.hide(),
            _ => (),
        }
        let outcome = if matches!(case, "withdrawn" | "hidden") {
            assert_eq!(self.send_part(), Err(Stop));
            assert!(self.reader.off());
            assert!(self.received_reply().is_empty());
            match &mut self.publisher {
                ReceiptEndpoint::Offline(peer) => peer.stop(),
                ReceiptEndpoint::Live(peer) => peer.observe_stop(),
            }
            assert!(self.publisher.off());
            "stopped reserved=1 visible=0"
        } else {
            while self.reader.pending() {
                assert!(self.received_reply().is_empty());
                self.send_part().unwrap();
            }
            assert_eq!(self.received_reply(), vec![wire.as_str()]);
            assert_eq!(self.reader.endpoint.exports(), 1);
            "delivered exports=1 visible=1"
        };
        let peer = &mut self.publisher.endpoint.site;
        assert_eq!(peer.local(), before);
        assert_eq!(peer.board.unread_cursor(&peer.author, 1).unwrap(), cursor);
        outcome
    }

    fn send_part(&mut self) -> Result<(), Failure> {
        // In addition to the carrier's grant check before each write, require
        // the author to retain access to the original session receipt.
        if !self.sharing() || self.article().is_none() {
            self.reader.stop();
            return Err(Stop);
        }
        match (&mut self.reader, &mut self.publisher) {
            (ReceiptEndpoint::Offline(sender), ReceiptEndpoint::Offline(peer)) => {
                let chunk = sender.send(0, 64)?;
                assert_eq!(
                    peer.receive(0, &chunk),
                    Ok((!sender.pending()).then_some(New))
                );
                Ok(())
            }
            (ReceiptEndpoint::Live(sender), ReceiptEndpoint::Live(peer)) => {
                super::super::native::Link::reply_fragment(sender, peer)
            }
            _ => unreachable!(),
        }
    }
}
