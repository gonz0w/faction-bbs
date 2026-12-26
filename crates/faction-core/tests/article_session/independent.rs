//! #526. The driver transfers values only. Each endpoint owns its board.
use super::*;
#[path = "endpoint.rs"]
mod endpoint;
use endpoint::*;
#[path = "stream_tests.rs"]
mod stream_tests;

#[test]
fn article_stream_cannot_replace_publication_evidence() {
    let (mut a, mut b, _dir) = boards();
    connect(&mut a, &mut b);
    let (article, mut assertion) = a.publish("requires publisher assertion").streams().unwrap();
    assertion.fault(3);
    assert_eq!(
        b.read_streams(&mut article.as_slice(), &mut assertion),
        Err(Stop)
    );
    assert!(b.off());
}

#[test]
fn publisher_handoff_crosses_independent_fragmented_streams() {
    let (mut a, mut b, _dir) = boards();
    connect(&mut a, &mut b);
    let packet = a.publish("byte stream article");
    let (article, mut proof) = packet.streams().unwrap();
    let local = b.site.local();
    assert_eq!(b.read_streams(&mut article.as_slice(), &mut proof), Ok(New));
    assert_eq!(b.site.local(), local);
    assert_eq!(b.visible().len(), 1);
}

#[test]
fn identical_positions_do_not_establish_history() {
    let (mut a, mut b, _dir) = boards();
    connect(&mut a, &mut b);
    let old = a.publish("old");
    assert_eq!(b.read(&old), Ok(New));
    a.stop();
    b.stop();
    connect(&mut a, &mut b);
    let current = a.publish("different");
    assert_eq!(old.record.position, current.record.position);
    assert_eq!(b.read(&old), Err(Stop));
    assert!(b.off());
    assert_eq!(b.read(&current), Err(Stop));
}

fn boards() -> (Endpoint, Endpoint, Owned) {
    let Pair {
        sites: [a, b], dir, ..
    } = Pair::new();
    (Endpoint::new(a, A), Endpoint::new(b, B), dir)
}

fn connect(a: &mut Endpoint, b: &mut Endpoint) {
    let round = [a.challenge(), b.challenge()];
    let approval = [a.approve(&round), b.approve(&round)];
    assert!(a.begin(&approval));
    assert!(b.begin(&approval));
}

#[test]
fn both_local_indexes_cover_every_export_even_after_suppression() {
    let (mut a, mut b, _dir) = boards();
    connect(&mut a, &mut b);
    let mut sent = Vec::new();
    for i in 1..=16 {
        let left = a.publish(&"é".repeat(480));
        let right = b.publish("another original local article");
        assert_eq!((a.exports(), b.exports()), (i, i));
        for (reader, packet) in [(&mut a, &right), (&mut b, &left)] {
            assert_eq!(reader.read(packet), Ok(New));
            assert_eq!(reader.read(packet), Ok(Duplicate));
            assert_eq!(reader.visible().len(), i);
        }
        sent.push((left, right));
    }
    for (side, endpoint) in [(A, &mut a), (B, &mut b)] {
        endpoint.hide(0);
        endpoint.hide(1);
        endpoint.withdraw(2);
        let post = endpoint.site.post("one too many");
        assert!(endpoint.stage(post));
        assert!(matches!(endpoint.release(), Err(Full)));
        assert_eq!(endpoint.exports(), 16);
        for (i, (left, right)) in sent.iter().enumerate() {
            let (own, incoming) = if side == A {
                (left, right)
            } else {
                (right, left)
            };
            if i < 2 {
                assert_eq!(endpoint.read(incoming), Ok(Reserved));
            }
            assert!(endpoint.exported(&own.record.wire));
            assert!(!endpoint.exported(&incoming.record.wire));
        }
        assert_eq!(endpoint.visible().len(), 14);
        // A conflicting proof ends the session even for the withdrawn ID.
        let (left, right) = &sent[2];
        let (own, incoming) = if side == A {
            (left, right)
        } else {
            (right, left)
        };
        let reflected = incoming.with_authenticated_wire(&own.record.wire);
        assert_eq!(endpoint.read(&reflected), Err(Stop));
        assert!(endpoint.off());
    }
}

#[test]
fn authorization_is_checked_at_release_and_lost_on_interruption() {
    let (mut a, mut b, _dir) = boards();
    let post = a.site.post("before approval");
    let round = [a.challenge(), b.challenge()];
    let one = a.approve(&round);
    assert!(!a.begin(&[one.clone(), one]));
    assert!(a.off());
    connect(&mut a, &mut b);
    assert!(!a.stage(post));
    let delayed = a.site.post("wait");
    assert!(a.stage(delayed));
    a.revoke(delayed);
    assert!(a.release().is_err());
    assert_eq!(a.exports(), 0);
    let pending = b.site.post("unreleased");
    assert!(b.stage(pending));
    b.stop();
    a.stop();
    assert!(b.release().is_err());
    connect(&mut a, &mut b);
    assert!(!b.stage(pending));
    assert!(b.release().is_err());
    let local = a.site.local();
    let future = b.publish("fresh");
    assert_eq!(a.read(&future), Ok(New));
    assert_eq!(a.site.local(), local);
    a.stop();
    b.stop();
    assert!(a.off() && b.off());
}

#[test]
fn transport_and_publisher_evidence_are_both_required() {
    let (mut a, mut b, _dir) = boards();
    for fault in 0..9 {
        connect(&mut a, &mut b);
        let mut f = a.publish("source");
        match fault {
            0 => f.record.sender = PEERS[B],
            1 => f.record.recipient = PEERS[A],
            2 => f.record.room = 2,
            3 => f.record.position = None,
            4 => f.record.wire = changed(&f.record.wire),
            5 => f = f.without_origin(),
            6 => f = a.publish("gap"),
            7 => f = f.with_authenticated_wire(&"x".repeat(4097)),
            _ => f = f.without_transport(),
        }
        assert_eq!(b.read(&f), Err(Stop));
        assert!(b.off());
        a.stop();
    }
}

fn changed(wire: &str) -> String {
    let article = Article::parse(wire.as_bytes()).unwrap();
    Article::new(article.headers().clone(), "different".into())
        .unwrap()
        .to_wire()
        .unwrap()
}

#[test]
fn authenticated_conflict_and_cross_session_reflection() {
    let (mut a, mut b, _dir) = boards();
    connect(&mut a, &mut b);
    let original = a.publish("old local");
    assert_eq!(b.read(&original), Ok(New));
    assert_eq!(
        b.read(
            &original
                .with_authenticated_wire(&changed(&original.record.wire))
                .conflicting_claim()
        ),
        Err(Stop)
    );
    assert!(b.off());
    a.stop();
    connect(&mut a, &mut b);
    let current = b.publish("future");
    // Even a current authenticated channel has no evidence of original
    // publication when the peer merely rewraps an older article.
    let replay = current
        .with_authenticated_wire(&original.record.wire)
        .without_origin();
    assert_eq!(a.read(&replay), Err(Stop));
    assert!(a.off());
}

#[test]
fn explicit_restore_stops_both_endpoints_and_discards_delayed_work() {
    let (mut a, mut b, dir) = boards();
    connect(&mut a, &mut b);
    let snapshot = dir.0.join("saved");
    a.site.board.export_local(&snapshot).unwrap();
    let in_flight = b.publish("held by transport");
    let post = a.site.post("not sent");
    assert!(a.stage(post));
    a.restore(&snapshot, &dir.0.join("restored"));
    b.stop(); // The peer receives a link-loss signal, never a database handle.
    assert!(a.off() && b.off());
    assert!(a.release().is_err());
    connect(&mut a, &mut b);
    assert_eq!(a.read(&in_flight), Err(Stop));
    assert!(a.off());
}

#[test]
fn a_prior_sysop_approval_cannot_complete_a_new_invitation() {
    let (mut a, mut b, _dir) = boards();
    let old = [a.challenge(), b.challenge()];
    let previous = b.approve(&old);
    let fresh = [a.challenge(), b.challenge()];
    assert!(!a.begin(&[a.approve(&fresh), previous]));
    assert!(a.off());
}

#[test]
fn original_publication_proof_cannot_follow_substituted_bytes() {
    let (mut a, mut b, _dir) = boards();
    connect(&mut a, &mut b);
    let old = a.publish("returning after removal");
    a.stop();
    b.stop();
    connect(&mut a, &mut b);
    let current = b.publish("authorized instead");
    // Only the transport assertion changes. The publisher never authorized
    // the substituted bytes for this pair and position.
    let replay = current.with_authenticated_wire(&old.record.wire);
    assert_eq!(a.read(&replay), Err(Stop));
    assert!(a.off());
}

#[test]
fn repeated_transport_claim_cannot_mint_a_new_publication() {
    let (mut a, mut b, _dir) = boards();
    connect(&mut a, &mut b);
    let old = a.publish("returning after removal");
    a.stop();
    b.stop();
    connect(&mut a, &mut b);
    let current = b.publish("authorized instead");
    let replay = current
        .with_authenticated_wire(&old.record.wire)
        .conflicting_claim();
    assert_eq!(a.read(&replay), Err(Stop));
    assert!(a.off());
}

#[test]
fn publisher_rechecks_withdrawal_and_moderation_before_handoff() {
    let (mut a, mut b, _dir) = boards();
    for moderate in [false, true] {
        connect(&mut a, &mut b);
        let post = a.site.post("held pending handoff");
        let local = a.site.local();
        assert!(a.stage(post));
        if moderate {
            a.moderate_at_source(post);
        } else {
            a.withdraw_at_source(post);
        }
        assert_eq!(a.exports(), 0);
        assert!(matches!(a.release(), Err(Stop)));
        assert!(a.off());
        assert!(b.visible().is_empty());
        // Sharing never advances local unread state or alters local posts.
        assert_eq!(a.site.local(), local);
        b.stop();
    }
}

#[test]
fn transport_reassertion_cannot_change_any_publication_binding() {
    let (mut a, mut b, _dir) = boards();
    for fault in 0..6 {
        connect(&mut a, &mut b);
        let mut packet = a.publish("exact publication");
        match fault {
            0 => packet.record.sender = PEERS[B],
            1 => packet.record.recipient = PEERS[A],
            2 => packet.record.room = 2,
            3 => packet.record.position = Some(2),
            4 => packet.record.wire = changed(&packet.record.wire),
            _ => packet = packet.without_origin(),
        }
        assert_eq!(b.read(&packet.conflicting_claim()), Err(Stop));
        assert!(b.off());
        a.stop();
    }
}

#[test]
fn conflicting_proof_stops_even_on_a_known_local_export() {
    let (mut a, mut b, _dir) = boards();
    connect(&mut a, &mut b);
    let own = a.publish("local article");
    let other = b.publish("different article");
    let reflected = other.with_authenticated_wire(&own.record.wire);
    assert_eq!(a.read(&reflected), Err(Stop));
    assert!(a.off());
    assert_eq!(a.read(&other), Err(Stop));
}

#[test]
fn even_a_reflected_export_requires_publication_evidence() {
    let (mut a, mut b, _dir) = boards();
    connect(&mut a, &mut b);
    let own = a.publish("reserved local export");
    let incoming = b.publish("peer publication");
    let reflected = incoming
        .with_authenticated_wire(&own.record.wire)
        .without_origin();
    assert_eq!(a.read(&reflected), Err(Stop));
    assert!(a.off());
}

#[test]
fn local_authority_is_rechecked_after_a_delay() {
    let (mut a, mut b, _dir) = boards();
    connect(&mut a, &mut b);
    let post = a.site.post("delayed");
    assert!(a.stage(post));
    a.site
        .board
        .set_status(&a.site.root, "raven", Status::Pending)
        .unwrap();
    assert!(matches!(a.release(), Err(Stop)));
    assert!(a.off());
    assert!(b.visible().is_empty());
}
