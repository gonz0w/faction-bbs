//! #577 member projection of one verified offline session receipt.
use super::*;

const BODY: &str = "First577Line\n.Dot577Line\nLast577Line";
const NOTICE: &str = "Either operator can read this. Blackout may misstate authorship or consent.\nSession only. Shared text can disappear. Anyone can keep a copy.";

enum ReceiptEndpoint {
    Offline(Offline),
    #[cfg(peer_tls)]
    Live(super::native::Link),
}

impl std::ops::Deref for ReceiptEndpoint {
    type Target = Offline;

    fn deref(&self) -> &Self::Target {
        match self {
            Self::Offline(endpoint) => endpoint,
            #[cfg(peer_tls)]
            Self::Live(link) => link.offline(),
        }
    }
}

impl std::ops::DerefMut for ReceiptEndpoint {
    fn deref_mut(&mut self) -> &mut Self::Target {
        match self {
            Self::Offline(endpoint) => endpoint,
            #[cfg(peer_tls)]
            Self::Live(link) => link.offline_mut(),
        }
    }
}

impl ReceiptEndpoint {
    fn check(&mut self, now: u64) -> Result<(), Failure> {
        match self {
            Self::Offline(endpoint) => endpoint.check(now),
            #[cfg(peer_tls)]
            Self::Live(link) => link.check(now),
        }
    }

    fn stop(&mut self) {
        match self {
            Self::Offline(endpoint) => endpoint.stop(),
            #[cfg(peer_tls)]
            Self::Live(link) => link.stop(),
        }
    }
}

pub(crate) struct Receipt {
    #[cfg(reply_consent)]
    decision: Option<reply_consent::Decision>,
    #[cfg(bound_reader)]
    display: Option<binding::Display>,
    #[cfg(local_followup)]
    pub(crate) saved: Option<Post>,
    reader: ReceiptEndpoint,
    publisher: ReceiptEndpoint,
    generation: Generation,
    id: String,
    before: (Vec<Room>, Vec<Post>),
    cursor: i64,
    marker: Option<String>,
    // Both boards close before their owned directory is removed.
    _owned: Owned,
}

impl Receipt {
    pub(crate) fn new() -> Self {
        let (mut a, mut b, owned) = super::super::super::boards();
        super::super::super::connect(&mut a, &mut b);
        let publisher = ReceiptEndpoint::Offline(Offline::new(a, [0x77; 16], 0));
        let reader = ReceiptEndpoint::Offline(Offline::new(b, [0x77; 16], 0));
        Self::assemble(publisher, reader, owned, BODY, None)
    }

    #[cfg(peer_tls)]
    pub(crate) fn live(marker: &str) -> Self {
        let body = format!("{marker}\n{BODY}");
        assert!(bound_body(marker, &body));
        let (publisher, reader, owned) = super::native::Link::pair();
        Self::assemble(
            ReceiptEndpoint::Live(publisher),
            ReceiptEndpoint::Live(reader),
            owned,
            &body,
            Some(marker.into()),
        )
    }

    fn assemble(
        mut publisher: ReceiptEndpoint,
        mut reader: ReceiptEndpoint,
        owned: Owned,
        body: &str,
        marker: Option<String>,
    ) -> Self {
        let first = reader.endpoint.site.post("local read577");
        let site = &mut reader.endpoint.site;
        site.board.mark_read(&site.author, 1, first).unwrap();
        site.post("local unread577");
        let before = site.local();
        let cursor = site.board.unread_cursor(&site.author, 1).unwrap();
        match (&mut publisher, &mut reader) {
            (ReceiptEndpoint::Offline(publisher), ReceiptEndpoint::Offline(reader)) => {
                let post = publisher.endpoint.site.post(body);
                assert!(publisher.endpoint.stage(post));
                publisher.prepare(0).unwrap();
                while publisher.pending() {
                    let chunk = publisher.send(0, 64).unwrap();
                    reader.receive(0, &chunk).unwrap();
                }
            }
            #[cfg(peer_tls)]
            (ReceiptEndpoint::Live(publisher), ReceiptEndpoint::Live(reader)) => {
                super::native::Link::transfer(publisher, reader, body);
            }
            #[cfg(peer_tls)]
            _ => panic!("receipt endpoints must share one carrier"),
        }
        let active = reader.endpoint.active.as_ref().unwrap();
        assert_eq!(active.receipts.len(), 1);
        let generation = active.publisher.generation().clone();
        let id = active.receipts[0].0.clone();
        Self {
            #[cfg(reply_consent)]
            decision: None,
            #[cfg(bound_reader)]
            display: None,
            #[cfg(local_followup)]
            saved: None,
            reader,
            publisher,
            generation,
            id,
            before,
            cursor,
            marker,
            _owned: owned,
        }
    }

    #[cfg(followup)]
    pub(crate) fn followup_source(&self) -> &str {
        // Check the reverse direction before teardown discards the indexes.
        assert_eq!(self.reader.endpoint.exports(), 0);
        assert!(self.publisher.endpoint.visible().is_empty());
        &self.id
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
        #[cfg(bound_reader)]
        if let Some(display) = &self.display {
            let alias = display.alias_for(self, member)?;
            let source = self.project()?;
            let mut headers = source.headers().clone();
            headers.message_id = alias;
            return Article::new(headers, source.body().into()).ok();
        }
        self.project()
    }

    // Original model-only tests retain their local author check.
    pub(crate) fn article(&mut self) -> Option<Article> {
        let site = &mut self.reader.endpoint.site;
        site.board.posts(&site.author, 1, 0).ok()?;
        self.project()
    }

    #[cfg(peer_tls)]
    pub(crate) fn article_at(&mut self, now: u64) -> Option<Article> {
        let site = &mut self.reader.endpoint.site;
        site.board.posts(&site.author, 1, 0).ok()?;
        self.project_at(now)
    }

    fn project(&mut self) -> Option<Article> {
        // A projection without a new clock sample uses the last checked
        // instant. The live carrier also samples its own monotonic clock.
        let now = self.reader.session.as_ref()?.last;
        self.project_at(now)
    }

    fn project_at(&mut self, now: u64) -> Option<Article> {
        self.reader.check(now).ok()?;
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
        if self
            .marker
            .as_ref()
            .is_some_and(|marker| !bound_body(marker, source.body()))
        {
            return None;
        }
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

    fn idle_step(&mut self, now: u64, silent: bool) -> Result<[Option<(u64, u64)>; 2], Failure> {
        // Evaluate both independent deadlines even when one has already expired.
        let publisher = self.publisher.check(now);
        let reader = self.reader.check(now);
        publisher.and(reader)?;
        match (&mut self.publisher, &mut self.reader) {
            (ReceiptEndpoint::Offline(publisher), ReceiptEndpoint::Offline(reader)) => {
                let sent = [publisher.challenge(now)?, reader.challenge(now)?];
                if !silent {
                    if let Some(challenge) = &sent[0] {
                        let reply = reader.answer(now, challenge)?;
                        publisher.reply(now, &reply)?;
                    }
                    if let Some(challenge) = &sent[1] {
                        let reply = publisher.answer(now, challenge)?;
                        reader.reply(now, &reply)?;
                    }
                }
                Ok([
                    sent[0]
                        .as_ref()
                        .map(|challenge| (challenge.sent, publisher.deadline().unwrap())),
                    sent[1]
                        .as_ref()
                        .map(|challenge| (challenge.sent, reader.deadline().unwrap())),
                ])
            }
            #[cfg(peer_tls)]
            (ReceiptEndpoint::Live(publisher), ReceiptEndpoint::Live(reader)) => {
                super::native::Link::idle_step(publisher, reader, now, silent)
            }
            #[cfg(peer_tls)]
            _ => panic!("receipt endpoints must share one carrier"),
        }
    }

    #[cfg(peer_tls)]
    pub(crate) fn sharing(&self) -> bool {
        !self.publisher.off() && !self.reader.off()
    }

    #[cfg(peer_tls)]
    pub(crate) fn service(&mut self, now: u64, silent: bool, discarded: &mut [bool; 2]) -> bool {
        match self.idle_step(now, silent) {
            Ok(events) => {
                for (side, event) in ["publisher", "receiver"].into_iter().zip(events) {
                    if let Some((sent, deadline)) = event {
                        assert_eq!(deadline, if silent { EXPIRY } else { sent + EXPIRY });
                        eprintln!("idle583={side} {sent} {deadline}");
                    }
                }
            }
            Err(Stop) => {
                assert!(silent, "healthy member session expired");
                for (index, (side, endpoint)) in
                    [("publisher", &self.publisher), ("receiver", &self.reader)]
                        .into_iter()
                        .enumerate()
                {
                    if endpoint.off() && !discarded[index] {
                        let observed = match endpoint {
                            ReceiptEndpoint::Live(link) => link.discarded_at(),
                            ReceiptEndpoint::Offline(_) => u128::from(now),
                        };
                        assert!(observed >= u128::from(EXPIRY));
                        assert!(endpoint.endpoint.active.is_none());
                        eprintln!("idle583=discard {side} {observed}");
                        discarded[index] = true;
                    }
                }
            }
            Err(error) => panic!("unexpected member session failure: {error:?}"),
        }
        discarded.iter().all(|value| *value)
    }

    #[cfg(peer_tls)]
    pub(crate) fn idle(&mut self, silent: bool) {
        use std::time::{Duration, Instant};
        assert!(matches!(self.reader, ReceiptEndpoint::Live(_)));
        let original = (!silent).then(|| {
            self.reader
                .endpoint
                .active
                .as_ref()
                .unwrap()
                .receipts
                .clone()
        });
        let deadlines = [
            self.publisher.deadline().unwrap(),
            self.reader.deadline().unwrap(),
        ];
        let mut discarded = [false; 2];
        let start = Instant::now();
        loop {
            self.service(0, silent, &mut discarded);
            if start.elapsed() >= Duration::from_secs(16) {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        if silent {
            assert_eq!(deadlines, [EXPIRY, EXPIRY]);
            assert!(self.publisher.off() && self.reader.off());
            assert!(self.publisher.endpoint.active.is_none());
            assert!(self.reader.endpoint.active.is_none());
        } else {
            assert!(!self.publisher.off() && !self.reader.off());
            assert!(self.publisher.deadline().unwrap() > deadlines[0]);
            assert!(self.reader.deadline().unwrap() > deadlines[1]);
            assert_eq!(
                Some(&self.reader.endpoint.active.as_ref().unwrap().receipts),
                original.as_ref()
            );
        }
        let result = if silent { "expired" } else { "healthy" };
        eprintln!("idle583={result} {}", start.elapsed().as_millis());
    }

    #[cfg(peer_tls)]
    pub(crate) fn disconnect(&mut self) {
        let (ReceiptEndpoint::Live(publisher), ReceiptEndpoint::Live(reader)) =
            (&mut self.publisher, &mut self.reader)
        else {
            panic!("live receipt required")
        };
        super::native::Link::disconnect(publisher, reader);
    }

    pub(crate) fn expire(&mut self) {
        assert_eq!(self.reader.check(EXPIRY), Err(Stop));
    }
}

fn bound_body(marker: &str, body: &str) -> bool {
    let Some(suffix) = marker.strip_prefix("Transfer581-") else {
        return false;
    };
    suffix.len() == 16
        && suffix
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        && body == format!("{marker}\n{BODY}")
}

#[cfg(peer_tls)]
pub(crate) fn rejected_peer() {
    super::native::Link::reject_untrusted();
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
        #[cfg(local_followup)]
        if let Some(post) = self.saved.take() {
            self.before
                .0
                .iter_mut()
                .find(|room| room.id == 1)
                .unwrap()
                .unread += 1;
            self.before.1.push(post);
        }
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

#[test]
fn unique_transfer_marker_binds_the_complete_original_body() {
    let marker = "Transfer581-0123456789abcdef";
    let body = format!("{marker}\n{BODY}");
    assert!(bound_body(marker, &body));
    for altered in [
        BODY.into(),
        body.replace("0123456789abcdef", "fedcba9876543210"),
        body.replace("Last577Line", "substituted"),
        format!("{body}\nextra"),
    ] {
        assert!(!bound_body(marker, &altered));
    }
    for invalid in [
        "",
        "Transfer581-short",
        "Transfer581-0123456789abcdeF",
        "Transfer581-0123456789abcdef\n",
    ] {
        assert!(!bound_body(invalid, &body));
    }
}

#[test]
fn idle_heartbeats_keep_the_receipt_beyond_the_initial_deadline_without_input() {
    let mut receipt = Receipt::new();
    let original = receipt
        .reader
        .endpoint
        .active
        .as_ref()
        .unwrap()
        .receipts
        .clone();
    for now in [0, 4_999] {
        assert_eq!(receipt.idle_step(now, false), Ok([None, None]));
        assert_eq!(receipt.reader.deadline(), Some(EXPIRY));
    }
    for now in [5_000, 10_000, 15_000] {
        assert_eq!(
            receipt.idle_step(now, false),
            Ok([Some((now, now + EXPIRY)), Some((now, now + EXPIRY))])
        );
    }
    assert_eq!(receipt.idle_step(16_000, false), Ok([None, None]));
    assert_eq!(receipt.reader.deadline(), Some(30_000));
    assert_eq!(receipt.publisher.deadline(), Some(30_000));
    assert_eq!(
        receipt.reader.endpoint.active.as_ref().unwrap().receipts,
        original
    );
}

#[test]
fn silent_idle_expires_and_discards_both_sessions_before_another_member_command() {
    let mut receipt = Receipt::new();
    for now in [5_000, 10_000] {
        assert_eq!(
            receipt.idle_step(now, true),
            Ok([Some((now, EXPIRY)), Some((now, EXPIRY))])
        );
    }
    assert_eq!(receipt.idle_step(EXPIRY - 1, true), Ok([None, None]));
    assert!(receipt.reader.endpoint.active.is_some());
    assert_eq!(receipt.idle_step(EXPIRY, true), Err(Stop));
    assert!(receipt.reader.off() && receipt.publisher.off());
    assert!(receipt.reader.endpoint.active.is_none());
    assert!(receipt.publisher.endpoint.active.is_none());
    assert!(receipt.article().is_none());
}

#[cfg(peer_tls)]
#[test]
fn live_receipt_uses_the_verified_transfer_and_observes_publisher_loss() {
    let marker = "Transfer581-0123456789abcdef";
    let mut receipt = Receipt::live(marker);
    let secret = "e".repeat(32);
    receipt.receiver().register("member581", &secret).unwrap();
    receipt.set_member_status("member581", Status::Approved);
    let member = receipt
        .receiver()
        .authenticate("member581", &secret)
        .unwrap();
    let article = receipt.article_for(&member).expect("verified live receipt");
    assert_eq!(article.body(), format!("{NOTICE}\n{marker}\n{BODY}"));
    receipt.disconnect();
    assert!(receipt.reader.off());
    assert!(receipt.reader.endpoint.active.is_none());
    assert!(receipt.article_for(&member).is_none());
    assert!(receipt.article_for(&member).is_none());
}

#[cfg(peer_tls)]
#[test]
fn untrusted_peer_cannot_create_a_receipt() {
    rejected_peer();
}
