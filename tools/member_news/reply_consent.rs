//! #609. Separate, single-use author decision for the saved local post.
use super::*;
use faction_core::{Session as Member, article_consent::Preview};
use std::rc::{Rc, Weak};

struct Offer {
    preview: Preview,
    wire: String,
    answer: String,
}

// Only the successful local write creates this one opportunity. The original
// login must still exist, even when another login is for the same account.
pub(super) struct Decision {
    author: Weak<Member>,
    post: i64,
    generation: Generation,
    source: String,
    offer: Option<Offer>,
}

impl Decision {
    fn current(&self, r: &mut Receipt, member: &Member) -> Option<()> {
        if !std::ptr::eq(self.author.upgrade()?.as_ref(), member)
            || !r.sharing()
            || r.generation != self.generation
            || r.id != self.source
            || r.saved.as_ref()?.id != self.post
            || r.saved.as_ref()?.room_id != 1
        {
            return None;
        }
        r.article_for(member)?;
        let active = r.reader.endpoint.active.as_ref()?;
        (active.pending.is_none() && active.publisher.exports().is_empty()).then_some(())
    }
}

impl Receipt {
    pub(crate) fn remember_author(&mut self, member: &Rc<Member>) {
        assert!(self.decision.is_none());
        self.decision = Some(Decision {
            author: Rc::downgrade(member),
            post: self.saved.as_ref().unwrap().id,
            generation: self.generation.clone(),
            source: self.id.clone(),
            offer: None,
        });
    }

    pub(crate) fn offer_reply(&mut self, member: &Member) -> Option<String> {
        let mut decision = self.decision.take()?;
        if decision.offer.is_some() {
            return None;
        }
        decision.current(self, member)?;
        let endpoint = &mut self.reader.endpoint;
        let invite = endpoint.active.as_ref()?.publisher.invitation();
        let preview = endpoint
            .site
            .board
            .preview_article(member, invite, decision.post)
            .ok()?;
        let (label, peer) = preview.peer();
        if (label, peer) != ("harbor", PEERS[A]) || !preview.headers().references.is_empty() {
            return None;
        }
        let peer = peer.iter().map(|b| format!("{b:02x}")).collect::<String>();
        let wire = Article::new(preview.headers().clone(), preview.body().into())
            .ok()?
            .to_wire()
            .ok()?;
        if wire.len() > 4096 || wire.contains("\r\n.\r\n") {
            return None;
        }
        let post = decision.post;
        let view = format!(
            "215 offer\r\nDestination: {label} {peer}\r\nRoom: 1\r\nLocal post: {post}\r\n{}\r\nSession only. Up to 16 articles of 4096 bytes per direction. Fresh consent after loss.\r\n\r\n{wire}.\r\n",
            preview.warning()
        );
        let answer = format!("SHARE {} {post} 1 {peer}\r\n", preview.headers().message_id);
        decision.offer = Some(Offer {
            preview,
            wire,
            answer,
        });
        self.decision = Some(decision);
        Some(view)
    }

    pub(super) fn authorize_reply(
        &mut self,
        member: &Member,
        line: &[u8],
    ) -> Option<(Grant, String)> {
        let mut decision = self.decision.take()?;
        let Some(offer) = decision.offer.take() else {
            self.decision = Some(decision);
            return None;
        };
        if line != offer.answer.as_bytes() {
            return None;
        }
        decision.current(self, member)?;
        let endpoint = &mut self.reader.endpoint;
        let invite = endpoint.active.as_ref()?.publisher.invitation();
        let grant = endpoint
            .site
            .board
            .consent_article(member, invite, offer.preview)
            .ok()?;
        Some((Grant(decision.post, grant), offer.wire))
    }

    pub(crate) fn decide_reply(&mut self, member: &Member, line: &[u8]) -> bool {
        let Some((Grant(post, grant), wire)) = self.authorize_reply(member, line) else {
            return false;
        };
        let endpoint = &mut self.reader.endpoint;
        let invite = endpoint.active.as_ref().unwrap().publisher.invitation();
        let board = &mut endpoint.site.board;
        // Inspect the permitted bytes locally. No grant goes to the publisher.
        let permitted = board.invited_article(member, invite, &grant);
        board.withdraw_article(member, invite, post).unwrap();
        assert!(board.invited_article(member, invite, &grant).is_err());
        assert_eq!(permitted.unwrap(), wire);
        self.check_local_only();
        true
    }

    pub(crate) fn change_invitation(&mut self, hold: bool) {
        let endpoint = &mut self.reader.endpoint;
        let invite = endpoint.active.as_ref().unwrap().publisher.invitation();
        let site = &mut endpoint.site;
        if hold {
            site.board
                .hold_article(&site.root, invite, self.saved.as_ref().unwrap().id)
                .unwrap();
        } else {
            self.reader.stop();
            assert!(!self.sharing());
        }
    }
}
