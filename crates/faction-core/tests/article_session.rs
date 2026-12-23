//! #522. Two local boards and a synthetic private session. No network.
#[path = "article_session/model.rs"]
mod model;

use model::*;

#[test]
fn no_delivery_before_both_approvals_or_after_uncertainty() {
    let mut pair = Pair::new();
    assert!(!pair.start([true, false]));
    assert!(!pair.start([false, true]));
    assert!(pair.start([true, true]));
    let mut frame = pair.publish(A, "missing position");
    frame.position = None;
    assert_eq!(pair.receive(B, &frame), Err(Stop));
    assert!(pair.empty());
    assert_eq!(pair.receive(B, &frame), Err(Stop));
}

use faction_articles::Article;

#[test]
fn both_directions_keep_every_id_even_after_text_is_discarded() {
    let mut p = Pair::new();
    assert!(p.start([true; 2]));
    let mut sent = [Vec::new(), Vec::new()];
    for side in [A, B] {
        for i in 0..16 {
            let f = p.publish(side, &"é".repeat(480));
            assert!((2900..=4096).contains(&f.wire.len()));
            assert_eq!(p.count(side), i + 1);
            assert_eq!(p.receive(1 - side, &f), Ok(New));
            assert_eq!(p.receive(1 - side, &f), Ok(Duplicate));
            sent[side].push(f);
        }
        assert_eq!(p.visible(side).len(), 16);
        p.suppress(side, 0);
        p.expire(side, 1);
        p.withdraw(side, 2);
        assert_eq!(p.visible(side).len(), 14);
        assert!(p.discarded(side, 0) && p.discarded(side, 1));
        for f in &sent[side][..2] {
            assert_eq!(p.receive(1 - side, f), Ok(Reserved));
        }
        // A withdrawal frees a local grant but cannot recall a delivered copy.
        assert!(p.visible(side).contains(&sent[side][2].wire.as_str()));
        let post = p.sites[side].post("seventeenth");
        let grant = p.authorize(side, post).unwrap();
        assert!(matches!(p.export(side, grant), Err(Full)));
        assert_eq!(p.count(side), 16);
    }
    for side in [A, B] {
        for (index, f) in sent[side].iter().enumerate() {
            let mut returning = sent[1 - side][index].clone();
            returning.wire.clone_from(&f.wire);
            assert_eq!(p.receive(side, &returning), Ok(Reflected));
        }
        assert_eq!(p.visible(side).len(), 14);
    }
    p.end();
    assert!(p.empty());
}

#[test]
fn local_reading_is_independent_and_withdrawal_stops_pending_work() {
    let mut p = Pair::new();
    let site = &mut p.sites[B];
    let read = site.post("read");
    site.board.mark_read(&site.author, 1, read).unwrap();
    site.post("unread");
    let before = site.local();
    assert_eq!(before.0[0].unread, 1);
    assert!(p.start([true; 2]));
    let f = p.publish(A, "remote only");
    assert_eq!(p.receive(B, &f), Ok(New));
    assert_eq!(p.visible(A), [f.wire.as_str()]);
    let pending = p.publish(A, "withdraw before delivery");
    p.withdraw(A, 1);
    assert!(p.discarded(A, 1));
    assert_eq!(p.receive(B, &pending), Ok(Reserved));
    let expiring = p.publish(A, "expired before delivery");
    p.expire(A, 2);
    assert!(p.discarded(A, 2));
    assert_eq!(p.receive(B, &expiring), Ok(Reserved));
    let post = p.sites[A].post("withdraw before handoff");
    let grant = p.authorize(A, post).unwrap();
    p.revoke(A, post);
    assert!(p.export(A, grant).is_err());
    assert!(p.empty());
    assert_eq!(p.sites[B].local(), before);
}

#[test]
fn history_conflict_gap_and_corrupt_handoff_stop_the_session() {
    let mut p = Pair::new();
    for fault in 0..5 {
        assert!(p.start([true; 2]));
        let mut f = p.publish(A, "first");
        match fault {
            0 => {
                assert_eq!(p.receive(B, &f), Ok(New));
                let article = Article::parse(f.wire.as_bytes()).unwrap();
                f.wire = Article::new(article.headers().clone(), "different".into())
                    .unwrap()
                    .to_wire()
                    .unwrap();
            }
            1 => f = p.publish(A, "second before first"),
            2 => f.wire.push_str(&"x".repeat(4097)),
            3 => f.position = Some(42),
            _ => {
                f.wire.pop().unwrap();
            }
        }
        assert_eq!(p.receive(B, &f), Err(Stop));
        assert!(p.empty());
    }
}

#[test]
fn removal_and_exit_require_new_invitations_and_new_consent() {
    let mut p = Pair::new();
    for side in [A, B] {
        assert!(p.start([true; 2]));
        let old = p.publish(side, "already delivered");
        assert_eq!(p.receive(1 - side, &old), Ok(New));
        let late = p.publish(1 - side, "interrupted");
        let post = p.sites[side].post("unreleased");
        let grant = p.authorize(side, post).unwrap();
        p.remove(side);
        assert!(p.empty());
        assert!(p.export(side, grant).is_err());
        assert!(!p.start([false, true]));
        let between = p.sites[side].post("between invitations");
        assert!(p.start([true; 2]));
        assert!(p.authorize(side, post).is_none());
        assert!(p.authorize(side, between).is_none());
        assert_eq!(p.receive(side, &late), Ok(Stale));
        assert_eq!(p.receive(1 - side, &old), Ok(Stale));
        let future = p.sites[side].post("future");
        assert_eq!(p.count(side), 0);
        let grant = p.authorize(side, future).unwrap();
        let f = p.export(side, grant).unwrap();
        assert_eq!(p.receive(1 - side, &f), Ok(New));
        assert_eq!(p.visible(side), [f.wire.as_str()]);
        p.end();
        assert!(p.empty());
    }
}

#[test]
fn restoring_either_or_both_boards_never_resumes_equal_length_histories() {
    for restored in [[true, false], [false, true], [true, true]] {
        let mut p = Pair::new();
        assert!(p.start([true; 2]));
        let old = p.publish(A, "old");
        assert_eq!(p.receive(B, &old), Ok(New));
        for side in [A, B] {
            p.sites[side]
                .board
                .export_local(&p.path(side, "snapshot"))
                .unwrap();
        }
        let interrupted = p.publish(B, "in flight");
        p.restore(restored);
        assert!(p.empty());
        assert_eq!(p.receive(A, &interrupted), Err(Stop));
        assert!(p.start([true; 2]));
        let fresh = p.publish(A, "different");
        assert_eq!(fresh.position, old.position);
        assert_eq!(p.receive(B, &old), Ok(Stale));
        assert_eq!(p.receive(A, &interrupted), Ok(Stale));
        assert_eq!(p.receive(B, &fresh), Ok(New));
        assert_eq!(p.visible(A), [fresh.wire.as_str()]);
    }
}

#[test]
fn unknown_order_stops_even_when_the_bytes_are_recognizable() {
    let mut p = Pair::new();
    assert!(p.start([true; 2]));
    let local = p.publish(A, "local");
    let mut returning = p.publish(B, "peer");
    returning.wire = local.wire;
    returning.position = None;
    assert_eq!(p.receive(A, &returning), Err(Stop));
    assert!(p.empty());
}

#[test]
fn old_wire_cannot_be_presented_under_a_new_session_position() {
    let mut p = Pair::new();
    assert!(p.start([true; 2]));
    let old = p.publish(A, "old");
    p.end();
    assert!(p.start([true; 2]));
    let mut forged = p.publish(B, "new");
    forged.wire = old.wire;
    assert_eq!(p.receive(A, &forged), Err(Stop));
    assert!(p.empty());
}

#[test]
fn publisher_hold_stops_a_pending_handoff() {
    let mut p = Pair::new();
    assert!(p.start([true; 2]));
    let post = p.sites[A].post("held");
    let grant = p.authorize(A, post).unwrap();
    let frame = p.export(A, grant).unwrap();
    p.hold(A, post);
    assert!(p.discarded(A, 0));
    assert!(p.authorize(A, post).is_none());
    assert_eq!(p.receive(B, &frame), Ok(Reserved));
    assert!(p.visible(A).is_empty());
}
