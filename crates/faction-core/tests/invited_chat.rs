//! Test-only policy and opt-in wire research; no production integration or trust claim.
#[path = "invited_chat/model.rs"]
mod model;
#[path = "invited_chat/wire.rs"]
mod wire;

use faction_core::{Board, ChatKind, Session, Status, request_id};
use model::{CHANNEL, Link, MAX_BODY, Side};
use std::{fs, os::unix::fs::DirBuilderExt, path::PathBuf};

struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("faction-invited-{}", request_id().unwrap()));
        fs::DirBuilder::new().mode(0o700).create(&path).unwrap();
        fs::write(path.join("OWNED"), b"disposable invited-chat test state\n").unwrap();
        Self(path)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        assert!(self.0.join("OWNED").is_file());
        fs::remove_dir_all(&self.0).unwrap();
        assert!(!self.0.exists(), "owned board state must be removed");
    }
}
struct Fixture {
    // Drop the database before removing its private directory.
    board: Board,
    root: Session,
    member: Session,
    pending: Session,
    secret: String,
    _dir: Temp,
}
impl Fixture {
    fn new() -> Self {
        let dir = Temp::new();
        let mut board = Board::open(&dir.0).unwrap();
        let secret = request_id().unwrap();
        board.bootstrap("sysop", &secret).unwrap();
        let root = board.authenticate("sysop", &secret).unwrap();
        board.register("same", &secret).unwrap();
        board.set_status(&root, "same", Status::Approved).unwrap();
        let member = board.authenticate("same", &secret).unwrap();
        board.register("pending", &secret).unwrap();
        let pending = board.authenticate("pending", &secret).unwrap();
        Self {
            board,
            root,
            member,
            pending,
            secret,
            _dir: dir,
        }
    }
}
fn consent<'a>(
    link: &mut Link<'_, 'a>,
    owner: &Session,
    subscriber: &Session,
    a: &'a Session,
    b: &'a Session,
) {
    link.invite(Side::Owner, owner).unwrap();
    link.accept(Side::Subscriber, subscriber).unwrap();
    link.join(Side::Owner, a).unwrap();
    link.join(Side::Subscriber, b).unwrap();
}

#[test]
fn distinct_invitation_acceptance_and_each_session_join_are_required() {
    let (mut a, mut b) = (Fixture::new(), Fixture::new());
    let second = a.board.authenticate("same", &a.secret).unwrap();
    let mut link = Link::new(&mut a.board, &mut b.board);
    assert!(link.accept(Side::Subscriber, &b.root).is_err());
    assert!(link.invite(Side::Subscriber, &b.root).is_err());
    assert!(link.invite(Side::Owner, &a.member).is_err());
    assert!(link.invite(Side::Owner, &b.root).is_err());
    assert!(link.join(Side::Owner, &a.member).is_err());
    link.invite(Side::Owner, &a.root).unwrap();
    assert!(link.accept(Side::Owner, &a.root).is_err());
    assert!(link.accept(Side::Subscriber, &b.member).is_err());
    assert!(link.join(Side::Owner, &a.member).is_err());
    link.accept(Side::Subscriber, &b.root).unwrap();
    assert!(link.join(Side::Owner, &a.pending).is_err());
    assert!(link.join(Side::Owner, &b.member).is_err());
    link.join(Side::Owner, &a.member).unwrap();
    assert!(
        link.send(Side::Owner, &a.member, "before receiver join")
            .is_err()
    );
    link.join(Side::Subscriber, &b.member).unwrap();
    assert!(link.send(Side::Owner, &second, "not this session").is_err());
    let event = link.send(Side::Owner, &a.member, "wrong end").unwrap();
    assert!(link.deliver(Side::Owner, &a.member, event).is_err());
}

#[test]
fn both_directions_have_authoritative_visible_origin_and_no_history() {
    let (mut a, mut b) = (Fixture::new(), Fixture::new());
    let mut link = Link::new(&mut a.board, &mut b.board);
    consent(&mut link, &a.root, &b.root, &a.member, &b.member);
    for (source, sender, target, receiver, origin) in [
        (
            Side::Owner,
            &a.member,
            Side::Subscriber,
            &b.member,
            "same@owner-board",
        ),
        (
            Side::Subscriber,
            &b.member,
            Side::Owner,
            &a.member,
            "same@subscriber-board",
        ),
    ] {
        let event = link.send(source, sender, "live only").unwrap();
        assert_eq!(event.sequence, 1);
        let copy = event.clone();
        let delivered = link.deliver(target, receiver, event).unwrap();
        assert_eq!(delivered.origin, origin);
        assert_eq!(delivered.channel, CHANNEL);
        assert_eq!(delivered.body, "live only");
        assert!(link.deliver(target, receiver, copy).is_err());
    }
    link.disconnect();
    link.reconnect();
    assert!(link.send(Side::Owner, &a.member, "old join").is_err());
    consent(&mut link, &a.root, &b.root, &a.member, &b.member);
    let event = link.send(Side::Owner, &a.member, "only new text").unwrap();
    assert_eq!(event.sequence, 1);
    assert_eq!(
        link.deliver(Side::Subscriber, &b.member, event)
            .unwrap()
            .body,
        "only new text"
    );
}

#[test]
fn actual_same_named_public_and_private_channels_never_bridge() {
    let (mut a, mut b) = (Fixture::new(), Fixture::new());
    let mut leases = Vec::new();
    for (f, private) in [(&mut a, true), (&mut b, false)] {
        f.board.chat_create(&f.root, CHANNEL, private).unwrap();
        if private {
            f.board.chat_allow(&f.root, CHANNEL, "same", true).unwrap();
        }
        f.board.chat_create(&f.root, "#private", true).unwrap();
        let lease = f.board.chat_open(&f.member).unwrap();
        f.board.chat_join(&lease, CHANNEL).unwrap();
        leases.push(lease);
    }
    a.board
        .chat_allow(&a.root, "#private", "same", true)
        .unwrap();
    a.board.chat_join(&leases[0], "#private").unwrap();
    assert!(b.board.chat_join(&leases[1], "#private").is_err());
    let mut link = Link::new(&mut a.board, &mut b.board);
    consent(&mut link, &a.root, &b.root, &a.member, &b.member);
    for (side, lease, body) in [
        (Side::Owner, &leases[0], "owner local"),
        (Side::Subscriber, &leases[1], "subscriber local"),
    ] {
        link.board(side)
            .chat_send(lease, CHANNEL, 1, body, ChatKind::Say)
            .unwrap();
        let rows = link.board(side).chat_read(lease, CHANNEL, 0).unwrap();
        assert_eq!(rows.messages.len(), 1);
        assert_eq!(rows.messages[0].body, body);
    }
    link.board(Side::Owner)
        .chat_send(&leases[0], "#private", 2, "private local", ChatKind::Say)
        .unwrap();
    assert_eq!(
        link.board(Side::Owner)
            .chat_read(&leases[0], "#private", 0)
            .unwrap()
            .messages[0]
            .body,
        "private local"
    );
    assert!(
        link.board(Side::Subscriber)
            .chat_read(&leases[1], "#private", 0)
            .is_err()
    );
    let event = link
        .send(Side::Owner, &a.member, "shared explicit")
        .unwrap();
    link.deliver(Side::Subscriber, &b.member, event).unwrap();
    for (side, lease) in [(Side::Owner, &leases[0]), (Side::Subscriber, &leases[1])] {
        assert_eq!(
            link.board(side)
                .chat_read(lease, CHANNEL, 0)
                .unwrap()
                .messages
                .len(),
            1
        );
    }
    link.disconnect();
    assert!(
        link.send(Side::Owner, &a.member, "no offline queue")
            .is_err()
    );
    for (side, lease) in [(Side::Owner, &leases[0]), (Side::Subscriber, &leases[1])] {
        link.board(side)
            .chat_send(
                lease,
                CHANNEL,
                if side == Side::Owner { 3 } else { 2 },
                "local during outage",
                ChatKind::Say,
            )
            .unwrap();
        assert_eq!(
            link.board(side)
                .chat_read(lease, CHANNEL, 0)
                .unwrap()
                .messages[1]
                .body,
            "local during outage"
        );
    }
}

#[test]
fn current_sender_and_receiver_approval_reject_stale_joins_after_reapproval() {
    for revoked in [Side::Owner, Side::Subscriber] {
        let (mut a, mut b) = (Fixture::new(), Fixture::new());
        let mut link = Link::new(&mut a.board, &mut b.board);
        consent(&mut link, &a.root, &b.root, &a.member, &b.member);
        let event = link.send(Side::Owner, &a.member, "in flight").unwrap();
        let root = if revoked == Side::Owner {
            &a.root
        } else {
            &b.root
        };
        link.board(revoked)
            .set_status(root, "same", Status::Revoked)
            .unwrap();
        assert!(
            link.deliver(Side::Subscriber, &b.member, event.clone())
                .is_err()
        );
        assert!(
            link.send(Side::Owner, &a.member, "must fail closed")
                .is_err()
        );
        link.board(revoked)
            .set_status(root, "same", Status::Approved)
            .unwrap();
        let fresh = link
            .board(revoked)
            .authenticate(
                "same",
                if revoked == Side::Owner {
                    &a.secret
                } else {
                    &b.secret
                },
            )
            .unwrap();
        assert!(link.send(Side::Owner, &a.member, "old consent").is_err());
        assert!(link.deliver(Side::Subscriber, &b.member, event).is_err());
        assert!(link.join(revoked, &fresh).is_err());
        let (sender, receiver) = if revoked == Side::Owner {
            (&fresh, &b.member)
        } else {
            (&a.member, &fresh)
        };
        consent(&mut link, &a.root, &b.root, sender, receiver);
        let next = link.send(Side::Owner, sender, "fresh consent").unwrap();
        link.deliver(Side::Subscriber, receiver, next).unwrap();
    }
}

#[test]
fn receiver_requires_its_current_join_and_removal_or_partition_invalidates_inflight() {
    let (mut a, mut b) = (Fixture::new(), Fixture::new());
    let second = b.board.authenticate("same", &b.secret).unwrap();
    let mut link = Link::new(&mut a.board, &mut b.board);
    for removed in [Side::Owner, Side::Subscriber] {
        consent(&mut link, &a.root, &b.root, &a.member, &b.member);
        let event = link.send(Side::Owner, &a.member, "not retained").unwrap();
        assert!(
            link.deliver(Side::Subscriber, &second, event.clone())
                .is_err()
        );
        assert!(
            link.deliver(Side::Subscriber, &a.member, event.clone())
                .is_err()
        );
        assert!(
            link.deliver(Side::Subscriber, &b.pending, event.clone())
                .is_err()
        );
        let root = if removed == Side::Owner {
            &a.root
        } else {
            &b.root
        };
        assert!(
            link.remove(
                removed,
                if removed == Side::Owner {
                    &a.member
                } else {
                    &b.member
                }
            )
            .is_err()
        );
        link.remove(removed, root).unwrap();
        assert!(
            link.deliver(Side::Subscriber, &b.member, event.clone())
                .is_err()
        );
        assert!(
            link.join(
                removed,
                if removed == Side::Owner {
                    &a.member
                } else {
                    &b.member
                }
            )
            .is_err()
        );
        consent(&mut link, &a.root, &b.root, &a.member, &b.member);
        assert!(link.deliver(Side::Subscriber, &b.member, event).is_err());
        let event = link
            .send(Side::Subscriber, &b.member, "partitioned")
            .unwrap();
        link.disconnect();
        assert!(link.deliver(Side::Owner, &a.member, event.clone()).is_err());
        link.reconnect();
        consent(&mut link, &a.root, &b.root, &a.member, &b.member);
        assert!(link.deliver(Side::Owner, &a.member, event).is_err());
    }
}

#[test]
fn ordered_bounded_sequences_reject_replay_reflection_and_wrong_destination() {
    let (mut a, mut b) = (Fixture::new(), Fixture::new());
    let mut link = Link::new(&mut a.board, &mut b.board);
    consent(&mut link, &a.root, &b.root, &a.member, &b.member);
    let one = link.send(Side::Owner, &a.member, "one").unwrap();
    let two = link.send(Side::Owner, &a.member, "two").unwrap();
    assert!(
        link.deliver(Side::Subscriber, &b.member, two.clone())
            .is_err()
    );
    assert!(link.deliver(Side::Owner, &a.member, one.clone()).is_err());
    let mut wrong = one.clone();
    wrong.channel = "#private";
    assert!(link.deliver(Side::Subscriber, &b.member, wrong).is_err());
    let reverse_pending = link
        .send(Side::Subscriber, &b.member, "reverse outstanding")
        .unwrap();
    let mut reflected = one.clone();
    reflected.source = Side::Subscriber;
    assert!(link.deliver(Side::Owner, &a.member, reflected).is_err());
    let mut future = one.clone();
    future.sequence = u64::MAX;
    assert!(link.deliver(Side::Subscriber, &b.member, future).is_err());
    assert_eq!(
        link.deliver(Side::Subscriber, &b.member, one.clone())
            .unwrap()
            .body,
        "one"
    );
    assert_eq!(
        link.deliver(Side::Subscriber, &b.member, two).unwrap().body,
        "two"
    );
    assert!(link.deliver(Side::Subscriber, &b.member, one).is_err());
    // A long stream uses the same two directional counters, with no message log.
    for n in 3..=128 {
        let event = link.send(Side::Owner, &a.member, "live").unwrap();
        assert_eq!(event.sequence, n);
        link.deliver(Side::Subscriber, &b.member, event).unwrap();
    }
    let reverse = link
        .send(Side::Subscriber, &b.member, "independent direction")
        .unwrap();
    assert_eq!(reverse.sequence, 2);
    link.deliver(Side::Owner, &a.member, reverse_pending)
        .unwrap();
    link.deliver(Side::Owner, &a.member, reverse).unwrap();
}

#[test]
fn bodies_reject_empty_oversize_and_controls_on_send_and_delivery() {
    let (mut a, mut b) = (Fixture::new(), Fixture::new());
    let mut link = Link::new(&mut a.board, &mut b.board);
    consent(&mut link, &a.root, &b.root, &a.member, &b.member);
    for bad in [
        String::new(),
        "x".repeat(MAX_BODY + 1),
        "é".repeat(MAX_BODY / 2 + 1),
        "line\nnext".into(),
        "\x1b]52;c;bad".into(),
        "x\u{85}".into(),
        "x\0".into(),
        "x\t".into(),
    ] {
        assert!(link.send(Side::Owner, &a.member, &bad).is_err());
        let mut event = link.send(Side::Owner, &a.member, "valid").unwrap();
        event.body = bad;
        assert!(link.deliver(Side::Subscriber, &b.member, event).is_err());
        // Invalid deliveries have no offline retry queue: explicitly start afresh.
        link.disconnect();
        link.reconnect();
        consent(&mut link, &a.root, &b.root, &a.member, &b.member);
    }
    for body in ["x".repeat(MAX_BODY), "é".repeat(MAX_BODY / 2)] {
        let event = link.send(Side::Owner, &a.member, &body).unwrap();
        assert_eq!(
            link.deliver(Side::Subscriber, &b.member, event)
                .unwrap()
                .body,
            body
        );
    }
}

#[test]
fn old_event_cannot_enter_an_independent_new_link_using_the_same_sessions() {
    let (mut a, mut b) = (Fixture::new(), Fixture::new());
    let old = {
        let mut link = Link::new(&mut a.board, &mut b.board);
        consent(&mut link, &a.root, &b.root, &a.member, &b.member);
        link.send(Side::Owner, &a.member, "old instance").unwrap()
    };
    let mut link = Link::new(&mut a.board, &mut b.board);
    consent(&mut link, &a.root, &b.root, &a.member, &b.member);
    let new = link.send(Side::Owner, &a.member, "new instance").unwrap();
    assert!(link.deliver(Side::Subscriber, &b.member, old).is_err());
    assert_eq!(
        link.deliver(Side::Subscriber, &b.member, new).unwrap().body,
        "new instance"
    );
}
