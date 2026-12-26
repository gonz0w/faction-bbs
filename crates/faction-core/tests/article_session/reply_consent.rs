//! #564 staged standalone reply publication. Source association is session-only.
use super::*;
use faction_core::article_consent::Preview;

struct Source {
    binding: Binding,
    index: usize,
    id: String,
    room: i64,
}

#[derive(Clone, Debug, PartialEq)]
struct Offer {
    peer: (&'static str, [u8; 16]),
    room: i64,
    post: i64,
    wire: String,
    notice: String,
}

struct PendingReply {
    source: Source,
    preview: Preview,
    offer: Offer,
}

impl Source {
    fn open(reader: &mut Offline, now: u64, index: usize, room: i64) -> Result<Self, Failure> {
        reader.check(now)?;
        let binding = reader.session.as_ref().ok_or(Stop)?.binding.clone();
        let active = reader.endpoint.active.as_ref().ok_or(Stop)?;
        let id = active.receipts.get(index).ok_or(Stop)?.0.clone();
        let source = Self {
            binding,
            index,
            id,
            room,
        };
        source.check(reader, now)?;
        Ok(source)
    }

    fn check(&self, reader: &mut Offline, now: u64) -> Result<(), Failure> {
        reader.check(now)?;
        if self.room != 1 || reader.session.as_ref().ok_or(Stop)?.binding != self.binding {
            return Err(Stop);
        }
        reader
            .endpoint
            .site
            .board
            .posts(&reader.endpoint.site.author, self.room, 0)
            .map_err(|_| Stop)?;
        let active = reader.endpoint.active.as_ref().ok_or(Stop)?;
        if active.publisher.generation() != &self.binding.generation {
            return Err(Stop);
        }
        let (id, wire) = active.receipts.get(self.index).ok_or(Stop)?;
        let wire = wire.as_ref().ok_or(Stop)?;
        if id != &self.id || identity(wire)? != self.id || wire.len() > 4096 {
            return Err(Stop);
        }
        Ok(())
    }

    // The caller supplies new text. A received article never enters this draft,
    // and no remote identity or local reply ID is mapped into its headers.
    fn compose(&self, reader: &mut Offline, now: u64, body: &str) -> Result<i64, Failure> {
        self.check(reader, now)?;
        let site = &mut reader.endpoint.site;
        site.board
            .post_article(
                &site.author,
                self.room,
                &request_id().map_err(|_| Stop)?,
                PostDraft {
                    subject: "Local answer",
                    body,
                    reply_to: None,
                },
            )
            .map(|post| post.id)
            .map_err(|_| Stop)
    }
}

impl PendingReply {
    fn open(source: Source, reader: &mut Offline, now: u64, post: i64) -> Result<Self, Failure> {
        source.check(reader, now)?;
        let active = reader.endpoint.active.as_ref().ok_or(Stop)?;
        if active.pending.is_some() {
            return Err(Stop);
        }
        let preview = reader
            .endpoint
            .site
            .board
            .preview_article(
                &reader.endpoint.site.author,
                active.publisher.invitation(),
                post,
            )
            .map_err(|_| Stop)?;
        if preview.peer() != ("harbor", PEERS[1 - reader.endpoint.side]) {
            return Err(Stop);
        }
        let wire = Article::new(preview.headers().clone(), preview.body().into())
            .map_err(|_| Stop)?
            .to_wire()
            .map_err(|_| Stop)?;
        if wire.len() > 4096 {
            return Err(Stop);
        }
        let offer = Offer {
            peer: ("harbor", PEERS[1 - reader.endpoint.side]),
            room: source.room,
            post,
            wire,
            notice: format!(
                "{} Session only; at most 16 articles of 4096 bytes per direction. Fresh future-only consent after loss.",
                preview.warning()
            ),
        };
        Ok(Self {
            source,
            preview,
            offer,
        })
    }

    // Consumes the pending preview for both cancellation and affirmation.
    // Confirmation is a separate decision matching the whole displayed offer.
    fn confirm(
        self,
        reader: &mut Offline,
        now: u64,
        approval: Option<&Offer>,
    ) -> Result<Delivery, Failure> {
        if approval != Some(&self.offer) {
            return Err(Stop);
        }
        self.source.check(reader, now)?;
        let active = reader.endpoint.active.as_mut().ok_or(Stop)?;
        if active.pending.is_some()
            || active
                .publisher
                .exports()
                .iter()
                .any(|(_, post)| *post == self.offer.post)
        {
            return Err(Stop);
        }
        let site = &mut reader.endpoint.site;
        let consent = site
            .board
            .consent_article(&site.author, active.publisher.invitation(), self.preview)
            .map_err(|_| Stop)?;
        let delivery =
            active
                .publisher
                .release(site, Grant(self.offer.post, consent), &active.receipts)?;
        if delivery.record.wire != self.offer.wire {
            return Err(Stop);
        }
        Ok(delivery)
    }
}

fn pair() -> (Offline, Offline, Owned) {
    let (mut a, mut b, owned) = super::super::super::boards();
    super::super::super::connect(&mut a, &mut b);
    (
        Offline::new(a, [0x64; 16], 0),
        Offline::new(b, [0x64; 16], 0),
        owned,
    )
}

fn deliver(a: &mut Offline, b: &mut Offline, text: &str) {
    let post = a.endpoint.site.post(text);
    assert!(a.endpoint.stage(post));
    a.prepare(0).unwrap();
    while a.pending() {
        let chunk = a.send(0, 64).unwrap();
        b.receive(0, &chunk).unwrap();
    }
}

fn source(b: &mut Offline) -> Source {
    Source::open(b, 0, 0, 1).unwrap()
}

fn pending(b: &mut Offline, text: &str) -> PendingReply {
    let source = source(b);
    let post = source.compose(b, 0, text).unwrap();
    PendingReply::open(source, b, 0, post).unwrap()
}

#[test]
fn reading_composition_and_local_posting_never_offer_without_confirmation() {
    let (mut a, mut b, _owned) = pair();
    assert!(Source::open(&mut b, 0, 0, 1).is_err());
    deliver(&mut a, &mut b, "REMOTE564 private text");
    let before = b.endpoint.site.local();
    let source = source(&mut b);
    let text = "only the author's deliberate answer";
    assert_eq!(b.endpoint.exports(), 0);
    assert!(!b.pending());
    assert_eq!(b.endpoint.site.local(), before);
    let post = source.compose(&mut b, 0, text).unwrap();
    assert_eq!(b.endpoint.exports(), 0);
    let reply = PendingReply::open(source, &mut b, 0, post).unwrap();
    assert_eq!(b.endpoint.exports(), 0);
    assert!(!b.pending());
    let article = Article::parse(reply.offer.wire.as_bytes()).unwrap();
    assert_eq!(article.body(), text);
    assert!(article.headers().references.is_empty());
    assert!(!reply.offer.wire.contains("REMOTE564"));
    assert!(!article.headers().from.contains("raven"));
    assert_eq!(reply.offer.peer, ("harbor", PEERS[A]));
    assert!(reply.offer.notice.contains("operators"));
    assert!(reply.offer.notice.contains("Session only"));
    assert!(reply.confirm(&mut b, 0, None).is_err());
    assert_eq!(b.endpoint.exports(), 0);
    assert_eq!(b.endpoint.site.local().1.last().unwrap().id, post);
    assert_eq!(a.endpoint.visible().len(), 0);
}

#[test]
fn exact_affirmative_reply_is_one_new_local_publication() {
    let (mut a, mut b, _owned) = pair();
    let read = b.endpoint.site.post("local already read564");
    b.endpoint
        .site
        .board
        .mark_read(&b.endpoint.site.author, 1, read)
        .unwrap();
    b.endpoint.site.post("local still unread564");
    deliver(&mut a, &mut b, "source");
    let reply = pending(&mut b, "new local answer");
    let approved = reply.offer.clone();
    let before = b.endpoint.site.local();
    let unread = b
        .endpoint
        .site
        .board
        .unread_cursor(&b.endpoint.site.author, 1)
        .unwrap();
    assert!(unread > 0);
    let delivery = reply.confirm(&mut b, 0, Some(&approved)).unwrap();
    assert_eq!(delivery.record.wire, approved.wire);
    assert_eq!(delivery.record.position, Some(1));
    assert_eq!(b.endpoint.exports(), 1);
    assert_eq!(a.endpoint.read(&delivery), Ok(New));
    assert_eq!(a.endpoint.read(&delivery), Ok(Duplicate));
    assert_eq!(a.endpoint.visible().len(), 1);
    assert_eq!(b.endpoint.site.local(), before);
    assert_eq!(
        b.endpoint
            .site
            .board
            .unread_cursor(&b.endpoint.site.author, 1)
            .unwrap(),
        unread
    );
    let again = PendingReply::open(source(&mut b), &mut b, 0, approved.post).unwrap();
    let new_approval = again.offer.clone();
    assert!(again.confirm(&mut b, 0, Some(&new_approval)).is_err());
    assert_eq!(b.endpoint.exports(), 1);
    b.endpoint.withdraw_at_source(approved.post);
    let again = PendingReply::open(source(&mut b), &mut b, 0, approved.post).unwrap();
    let new_approval = again.offer.clone();
    assert!(again.confirm(&mut b, 0, Some(&new_approval)).is_err());
    assert_eq!(b.endpoint.exports(), 1);
}

#[test]
fn confirmation_must_match_every_displayed_field_and_cancellation_grants_nothing() {
    for changed in 0..6 {
        let (mut a, mut b, _owned) = pair();
        deliver(&mut a, &mut b, "source");
        let reply = pending(&mut b, "local answer");
        let post = reply.offer.post;
        let mut wrong = reply.offer.clone();
        match changed {
            0 => wrong.wire.push('x'),
            1 => wrong.peer.1 = PEERS[B],
            2 => wrong.peer.0 = "another board",
            3 => wrong.room = 2,
            4 => wrong.post += 1,
            _ => wrong.notice.clear(),
        }
        assert!(reply.confirm(&mut b, 0, Some(&wrong)).is_err());
        assert_eq!(b.endpoint.exports(), 0);
        let cancelled = PendingReply::open(source(&mut b), &mut b, 0, post).unwrap();
        let cancelled_approval = cancelled.offer.clone();
        assert!(cancelled.confirm(&mut b, 0, None).is_err());
        assert_eq!(b.endpoint.exports(), 0);
        let fresh = PendingReply::open(source(&mut b), &mut b, 0, post).unwrap();
        assert!(fresh.confirm(&mut b, 0, Some(&cancelled_approval)).is_err());
        let fresh = PendingReply::open(source(&mut b), &mut b, 0, post).unwrap();
        let approval = fresh.offer.clone();
        assert!(fresh.confirm(&mut b, 0, Some(&approval)).is_ok());
        assert_eq!(b.endpoint.exports(), 1);
    }
}

#[test]
fn stale_source_authority_or_connection_cannot_authorize_a_pending_reply() {
    for event in 0..10 {
        let (mut a, mut b, owned) = pair();
        deliver(&mut a, &mut b, "source");
        let reply = pending(&mut b, "pending answer");
        let approval = reply.offer.clone();
        let mut now = 0;
        match event {
            0 => b.endpoint.hide(0),
            1 => b
                .endpoint
                .site
                .board
                .set_status(&b.endpoint.site.root, "raven", Status::Pending)
                .unwrap(),
            2 => b.stop(),
            3 => now = EXPIRY,
            4 => {
                let snapshot = owned.0.join("snapshot");
                let restored = owned.0.join("restored");
                b.endpoint.site.board.export_local(&snapshot).unwrap();
                b.endpoint.restore(&snapshot, &restored);
            }
            5 => b.session.as_mut().unwrap().binding.connection = [0x65; 16],
            6 => b.endpoint.active.as_mut().unwrap().receipts[0].0.push('x'),
            7 => b.endpoint.active.as_mut().unwrap().receipts[0].1 = Some("changed source".into()),
            8 => b.endpoint.moderate_at_source(approval.post),
            _ => {
                let invitation = b.endpoint.active.as_ref().unwrap().publisher.invitation();
                b.endpoint
                    .site
                    .board
                    .remove_invitation(&b.endpoint.site.root, invitation)
                    .unwrap();
            }
        }
        assert!(
            reply.confirm(&mut b, now, Some(&approval)).is_err(),
            "event {event}"
        );
        if !b.endpoint.off() {
            assert_eq!(b.endpoint.exports(), 0);
        }
        assert_eq!(a.endpoint.visible().len(), 0);
    }
}

#[test]
fn source_is_checked_before_composition_and_preview() {
    let (mut a, mut b, _owned) = pair();
    deliver(&mut a, &mut b, "source");
    assert!(Source::open(&mut b, 0, 0, 2).is_err());
    assert!(Source::open(&mut b, 0, 1, 1).is_err());
    let source = source(&mut b);
    let before = b.endpoint.site.local();
    b.endpoint.hide(0);
    assert!(source.compose(&mut b, 0, "local draft").is_err());
    assert_eq!(b.endpoint.site.local(), before);
    let post = b.endpoint.site.post("local only");
    assert!(PendingReply::open(source, &mut b, 0, post).is_err());
    assert_eq!(b.endpoint.exports(), 0);
}

#[test]
fn fresh_bilateral_invitation_requires_new_source_new_post_and_new_consent() {
    let (mut a, mut b, _owned) = pair();
    deliver(&mut a, &mut b, "old source");
    let old = pending(&mut b, "old pending answer");
    let approval = old.offer.clone();
    a.stop();
    b.stop();
    super::super::super::connect(&mut a.endpoint, &mut b.endpoint);
    let mut a = Offline::new(a.endpoint, [0x66; 16], 0);
    let mut b = Offline::new(b.endpoint, [0x66; 16], 0);
    assert!(old.confirm(&mut b, 0, Some(&approval)).is_err());
    assert!(Source::open(&mut b, 0, 0, 1).is_err());
    deliver(&mut a, &mut b, "future source");
    assert!(PendingReply::open(source(&mut b), &mut b, 0, approval.post).is_err());
    let fresh = pending(&mut b, "future answer");
    let fresh_approval = fresh.offer.clone();
    assert!(fresh.confirm(&mut b, 0, Some(&approval)).is_err());
    let fresh = PendingReply::open(source(&mut b), &mut b, 0, fresh_approval.post).unwrap();
    let fresh_approval = fresh.offer.clone();
    assert!(fresh.confirm(&mut b, 0, Some(&fresh_approval)).is_ok());
}

#[test]
fn limits_local_authorship_and_existing_local_reads_are_preserved() {
    let (mut a, mut b, _owned) = pair();
    deliver(&mut a, &mut b, "source");
    let source = source(&mut b);
    assert!(source.compose(&mut b, 0, &"x".repeat(1025)).is_err());
    let other = b
        .endpoint
        .site
        .board
        .post_article(
            &b.endpoint.site.root,
            1,
            &request_id().unwrap(),
            PostDraft {
                subject: "Another author",
                body: "not raven's",
                reply_to: None,
            },
        )
        .unwrap()
        .id;
    assert!(PendingReply::open(source, &mut b, 0, other).is_err());
    for count in 1..=16 {
        let reply = pending(&mut b, "deliberately authored bounded answer");
        assert!(reply.offer.wire.len() <= 4096);
        let approval = reply.offer.clone();
        let delivery = reply.confirm(&mut b, 0, Some(&approval)).unwrap();
        assert_eq!(a.endpoint.read(&delivery), Ok(New));
        assert_eq!(b.endpoint.exports(), count);
    }
    let overflow = pending(&mut b, "seventeenth reply");
    let approval = overflow.offer.clone();
    assert!(overflow.confirm(&mut b, 0, Some(&approval)).is_err());
    assert_eq!(b.endpoint.exports(), 16);
    b.endpoint.hide(0);
    assert!(Source::open(&mut b, 0, 0, 1).is_err());
    assert_eq!(b.endpoint.exports(), 16);
    assert_eq!(a.endpoint.visible().len(), 16);
}
