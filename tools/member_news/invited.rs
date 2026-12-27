//! #577 member projection of one verified offline session receipt.
use super::*;

const BODY: &str = "First577Line\n.Dot577Line\nLast577Line";
const NOTICE: &str = "Either operator can read this. Blackout may misstate authorship or consent.\nSession only. Shared text can disappear. Anyone can keep a copy.";

pub(crate) struct Receipt {
    reader: Offline,
    publisher: Offline,
    generation: Generation,
    id: String,
    before: (Vec<Room>, Vec<Post>),
    cursor: i64,
    // Both boards close before their owned directory is removed.
    _owned: Owned,
}

impl Receipt {
    pub(crate) fn new() -> Self {
        let (mut a, mut b, owned) = super::super::super::boards();
        super::super::super::connect(&mut a, &mut b);
        let mut publisher = Offline::new(a, [0x77; 16], 0);
        let mut reader = Offline::new(b, [0x77; 16], 0);
        let first = reader.endpoint.site.post("local read577");
        let site = &mut reader.endpoint.site;
        site.board.mark_read(&site.author, 1, first).unwrap();
        site.post("local unread577");
        let before = site.local();
        let cursor = site.board.unread_cursor(&site.author, 1).unwrap();
        let post = publisher.endpoint.site.post(BODY);
        assert!(publisher.endpoint.stage(post));
        publisher.prepare(0).unwrap();
        while publisher.pending() {
            let chunk = publisher.send(0, 64).unwrap();
            reader.receive(0, &chunk).unwrap();
        }
        let active = reader.endpoint.active.as_ref().unwrap();
        assert_eq!(active.receipts.len(), 1);
        let generation = active.publisher.generation().clone();
        let id = active.receipts[0].0.clone();
        Self {
            reader,
            publisher,
            generation,
            id,
            before,
            cursor,
            _owned: owned,
        }
    }

    pub(crate) fn receiver(&mut self) -> &mut Board {
        &mut self.reader.endpoint.site.board
    }

    pub(crate) fn set_member_status(&mut self, name: &str, status: Status) {
        let site = &mut self.reader.endpoint.site;
        site.board.set_status(&site.root, name, status).unwrap();
    }

    pub(crate) fn article_for(&mut self, member: &faction_core::Session) -> Option<Article> {
        self.receiver().posts(member, 1, 0).ok()?;
        self.project()
    }

    // Original model-only tests retain their local author check.
    pub(crate) fn article(&mut self) -> Option<Article> {
        let site = &mut self.reader.endpoint.site;
        site.board.posts(&site.author, 1, 0).ok()?;
        self.project()
    }

    fn project(&mut self) -> Option<Article> {
        self.reader.check(0).ok()?;
        // The mapping comes from the verified carrier's configured peer.
        if PEERS[1 - self.reader.endpoint.side] != PEERS[A] {
            return None;
        }
        let active = self.reader.endpoint.active.as_ref()?;
        if active.publisher.generation() != &self.generation {
            return None;
        }
        let (id, wire) = active.receipts.first()?;
        if id != &self.id {
            return None;
        }
        let wire = wire.as_ref()?;
        if wire.len() > 4096 || identity(wire).ok()? != *id {
            return None;
        }
        let source = Article::parse(wire.as_bytes()).ok()?;
        let article = Article::new(
            faction_articles::Headers {
                message_id: "<receipt577@member.faction.invalid>".into(),
                from: "anonymous@blackout.invalid".into(),
                date: source.headers().date.clone(),
                subject: "Invited577Subject".into(),
                newsgroups: vec!["faction.local.r1".into()],
                path: "member.faction.invalid".into(),
                references: vec![],
            },
            format!("{NOTICE}\n{}", source.body()),
        )
        .ok()?;
        (article.to_wire().ok()?.len() <= 4096).then_some(article)
    }

    pub(crate) fn hide(&mut self) {
        self.reader.endpoint.hide(0);
    }

    pub(crate) fn expire(&mut self) {
        assert_eq!(self.reader.check(EXPIRY), Err(Stop));
    }
}

impl Drop for Receipt {
    fn drop(&mut self) {
        self.publisher.stop();
        self.reader.stop();
        // The transport is finished. Restore only the disposable model account
        // to inspect unchanged local content and its nonzero read cursor.
        let site = &mut self.reader.endpoint.site;
        site.board
            .set_status(&site.root, "raven", Status::Approved)
            .unwrap();
        site.author = site.board.authenticate("raven", &site.pass).unwrap();
        assert_eq!(site.local(), self.before);
        assert_eq!(
            site.board.unread_cursor(&site.author, 1).unwrap(),
            self.cursor
        );
    }
}

#[test]
fn invited_projection_contains_only_safe_origin_and_required_notice() {
    let mut receipt = Receipt::new();
    let article = receipt.article().expect("verified visible receipt");
    assert_eq!(article.headers().from, "anonymous@blackout.invalid");
    assert_eq!(article.headers().subject, "Invited577Subject");
    assert_eq!(article.headers().newsgroups, ["faction.local.r1"]);
    assert_eq!(article.headers().path, "member.faction.invalid");
    assert_eq!(
        article.headers().message_id,
        "<receipt577@member.faction.invalid>"
    );
    assert!(article.headers().references.is_empty());
    assert_eq!(
        article.body(),
        "Either operator can read this. Blackout may misstate authorship or consent.\nSession only. Shared text can disappear. Anyone can keep a copy.\nFirst577Line\n.Dot577Line\nLast577Line"
    );
    let wire = article.to_wire().unwrap();
    assert!(!wire.contains("author-") && !wire.contains("raven") && !wire.contains("P541"));
    assert!(!wire.contains(&receipt.id));
    assert!(wire.len() <= 4096);
}

#[test]
fn hidden_receipt_reserves_identity_and_never_reappears() {
    let mut receipt = Receipt::new();
    assert!(receipt.article().is_some());
    receipt.hide();
    assert_eq!(
        receipt
            .reader
            .endpoint
            .active
            .as_ref()
            .unwrap()
            .receipts
            .len(),
        1
    );
    assert!(receipt.article().is_none());
    assert!(receipt.article().is_none());
}

#[test]
fn expired_session_discards_receipts_and_prevents_later_projection() {
    let mut receipt = Receipt::new();
    assert!(receipt.article().is_some());
    receipt.expire();
    assert!(receipt.reader.off());
    assert!(receipt.reader.endpoint.active.is_none());
    assert!(receipt.article().is_none());
    assert!(receipt.article().is_none());
}

#[test]
fn current_local_authority_is_required_before_every_projection() {
    for status in [Status::Pending, Status::Revoked] {
        let mut receipt = Receipt::new();
        assert!(receipt.article().is_some());
        let site = &mut receipt.reader.endpoint.site;
        site.board.set_status(&site.root, "raven", status).unwrap();
        assert!(receipt.article().is_none());
        assert!(receipt.article().is_none());
    }
}

#[test]
fn changed_receipt_identity_or_generation_cannot_reuse_the_view() {
    for change in 0..3 {
        let mut receipt = Receipt::new();
        assert!(receipt.article().is_some());
        match change {
            0 => receipt.id.push('0'),
            1 => receipt.generation[0].push('0'),
            _ => {
                receipt.reader.endpoint.active.as_mut().unwrap().receipts[0].1 =
                    Some("x".repeat(4097))
            }
        }
        assert!(receipt.article().is_none());
    }
}

#[test]
fn member_projection_requires_the_actual_receiving_board_session() {
    let mut receipt = Receipt::new();
    let secret = "a".repeat(32);
    receipt.receiver().register("member579", &secret).unwrap();
    receipt.set_member_status("member579", Status::Approved);
    let member = receipt
        .receiver()
        .authenticate("member579", &secret)
        .unwrap();
    assert!(receipt.article_for(&member).is_some());

    let site = &mut receipt.publisher.endpoint.site;
    site.board.register("member579", &secret).unwrap();
    site.board
        .set_status(&site.root, "member579", Status::Approved)
        .unwrap();
    let foreign = site.board.authenticate("member579", &secret).unwrap();
    assert!(receipt.article_for(&foreign).is_none());
    assert!(receipt.article_for(&member).is_some());
}

#[test]
fn member_projection_rechecks_status_and_rejects_an_old_session_after_reapproval() {
    for status in [Status::Pending, Status::Revoked] {
        let mut receipt = Receipt::new();
        let secret = "b".repeat(32);
        receipt.receiver().register("member579", &secret).unwrap();
        receipt.set_member_status("member579", Status::Approved);
        let member = receipt
            .receiver()
            .authenticate("member579", &secret)
            .unwrap();
        assert!(receipt.article_for(&member).is_some());
        receipt.set_member_status("member579", status);
        assert!(receipt.article_for(&member).is_none());
        receipt.set_member_status("member579", Status::Approved);
        assert!(receipt.article_for(&member).is_none());
        let fresh = receipt
            .receiver()
            .authenticate("member579", &secret)
            .unwrap();
        assert!(receipt.article_for(&fresh).is_some());
    }
}

#[test]
fn approved_member_does_not_depend_on_the_surrogate_model_account() {
    let mut receipt = Receipt::new();
    let secret = "c".repeat(32);
    receipt.receiver().register("member579", &secret).unwrap();
    receipt.set_member_status("member579", Status::Approved);
    let member = receipt
        .receiver()
        .authenticate("member579", &secret)
        .unwrap();
    receipt.set_member_status("raven", Status::Revoked);
    assert!(receipt.article().is_none());
    let article = receipt
        .article_for(&member)
        .expect("actual approved receiver member");
    assert_eq!(article.headers().from, "anonymous@blackout.invalid");
    assert!(article.body().ends_with(BODY));
}

#[test]
fn actual_member_still_cannot_read_hidden_or_expired_receipts() {
    for expired in [false, true] {
        let mut receipt = Receipt::new();
        let secret = "d".repeat(32);
        receipt.receiver().register("member579", &secret).unwrap();
        receipt.set_member_status("member579", Status::Approved);
        let member = receipt
            .receiver()
            .authenticate("member579", &secret)
            .unwrap();
        assert!(receipt.article_for(&member).is_some());
        if expired {
            receipt.expire();
        } else {
            receipt.hide();
        }
        assert!(receipt.article_for(&member).is_none());
        assert!(receipt.article_for(&member).is_none());
    }
}
