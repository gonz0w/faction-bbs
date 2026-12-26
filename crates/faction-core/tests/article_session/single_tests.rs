//! #552. Independent byte transport and controlled monotonic time only.
use super::*;

fn pair() -> (Offline, Offline, Owned) {
    let (mut a, mut b, dir) = super::super::super::boards();
    super::super::super::connect(&mut a, &mut b);
    (
        Offline::new(a, [0x55; 16], 0),
        Offline::new(b, [0x55; 16], 0),
        dir,
    )
}

#[test]
fn single_response_displays_only_after_its_final_fragment() {
    let (mut a, mut b, _dir) = pair();
    let before = b.endpoint.site.local();
    let post = a.endpoint.site.post("one canonical transfer");
    assert!(a.endpoint.stage(post));
    a.prepare(0).unwrap();
    assert_eq!(a.endpoint.exports(), 1);
    while a.pending() {
        let part = a.send(0, 3).unwrap();
        let complete = !a.pending();
        assert_eq!(
            b.receive(0, &part),
            Ok(if complete { Some(New) } else { None })
        );
        assert_eq!(b.endpoint.visible().len(), usize::from(complete));
    }
    assert_eq!(b.endpoint.site.local(), before);
}

#[test]
fn heartbeat_deadline_uses_challenge_send_time_and_expires_before_late_reply() {
    let (mut a, mut b, _dir) = pair();
    assert_eq!(a.challenge(4_999).unwrap(), None);
    let five = a.challenge(5_000).unwrap().unwrap();
    let ten = a.challenge(10_000).unwrap().unwrap();
    let reply = b.answer(14_000, &five).unwrap();
    a.reply(14_000, &reply).unwrap();
    assert_eq!(a.deadline(), Some(20_000));
    let late = b.answer(14_000, &ten).unwrap();
    assert_eq!(a.reply(20_000, &late), Err(Stop));
    assert!(a.off());
}

fn prepare(source: &mut Offline, text: &str) -> i64 {
    let post = source.endpoint.site.post(text);
    assert!(source.endpoint.stage(post));
    source.prepare(0).unwrap();
    post
}

fn transfer(source: &mut Offline, reader: &mut Offline) -> Vec<Chunk> {
    let mut sent = Vec::new();
    let mut result = None;
    while source.pending() {
        let part = source.send(0, 64).unwrap();
        result = reader.receive(0, &part).unwrap();
        sent.push(part);
    }
    assert_eq!(result, Some(New));
    sent
}

fn replay(reader: &mut Offline, chunks: &[Chunk]) -> Result<Option<Outcome>, Failure> {
    let mut result = None;
    for chunk in chunks {
        result = reader.receive(0, chunk)?;
    }
    Ok(result)
}

#[test]
fn one_response_contains_the_canonical_bytes_once_and_rechecks_every_fragment() {
    for moderate in [false, true] {
        let (mut a, mut b, _dir) = pair();
        let post = prepare(&mut a, "withdraw midway through one response");
        let run = a.session.as_ref().unwrap();
        let pending = run.pending.as_ref().unwrap();
        assert_eq!(
            pending
                .bytes
                .windows(pending.record.wire.len())
                .filter(|part| *part == pending.record.wire.as_bytes())
                .count(),
            1
        );
        let first = a.send(0, 64).unwrap();
        assert_eq!(b.receive(0, &first), Ok(None));
        assert!(b.endpoint.visible().is_empty());
        assert!(
            a.endpoint.exported(
                &a.session
                    .as_ref()
                    .unwrap()
                    .pending
                    .as_ref()
                    .unwrap()
                    .record
                    .wire
            )
        );
        if moderate {
            a.endpoint.moderate_at_source(post);
        } else {
            a.endpoint.withdraw_at_source(post);
        }
        assert!(matches!(a.send(0, 64), Err(Stop)));
        assert!(a.off());
        // An incomplete response is not display authority. Detection of EOF
        // discards it and both local directions at the independent receiver.
        b.stop();
        assert!(b.off());
        assert!(b.session.is_none());
    }
}

#[test]
fn carrier_and_assertion_fields_cannot_be_substituted() {
    for fault in 0..15 {
        let (mut a, mut b, _dir) = pair();
        prepare(&mut a, "assertion substitution");
        let binding = a.session.as_ref().unwrap().binding.clone();
        let mut bytes = Vec::new();
        while a.pending() {
            bytes.extend(a.send(0, 64).unwrap().bytes);
        }
        let mut pending = bytes;
        let record = 23 + pending[22] as usize;
        match fault {
            0 => pending[2] ^= 1,
            1 => pending[6] ^= 1,
            2 => pending[23] ^= 1,
            3 => pending[record + 4] ^= 1,
            4 => pending[record + 20] ^= 1,
            5 => pending[record + 36] ^= 1,
            6 => pending[record + 44] ^= 1,
            7 => pending[record + 108] = 0,
            8 => pending[record + 108] = 2,
            9 => pending[record + 109..record + 111].copy_from_slice(&4097u16.to_be_bytes()),
            10 => pending[record + 111] ^= 1,
            11 => pending[..2].copy_from_slice(&u16::MAX.to_be_bytes()),
            _ => {}
        }
        let mut outcome = Ok(None);
        let mut context = binding;
        match fault {
            12 => context.sender = PEERS[B],
            13 => context.connection[0] ^= 1,
            14 => {
                let old = &mut context.generation[0];
                let new = if old.starts_with('0') { "1" } else { "0" };
                old.replace_range(..1, new);
            }
            _ => {}
        }
        // Authenticate malformed peer output to test the decoder independently
        // of the synthetic transport's byte integrity assertion.
        for (i, part) in pending.chunks(64).enumerate() {
            let chunk = Chunk::authenticated(context.clone(), 1, i * 64, part.to_vec());
            outcome = b.receive(0, &chunk);
            if outcome.is_err() {
                break;
            }
        }
        assert_eq!(outcome, Err(Stop), "fault {fault}");
        assert!(b.off());
    }
}

#[test]
fn complete_indexes_and_reserved_ids_survive_hidden_text_and_exhaustion() {
    let (mut a, mut b, _dir) = pair();
    let mut left = Vec::new();
    let mut right = Vec::new();
    for i in 0..16 {
        prepare(&mut a, &"é".repeat(480));
        prepare(&mut b, "future original on the other board");
        let before = [a.endpoint.site.local(), b.endpoint.site.local()];
        left.push(transfer(&mut a, &mut b));
        right.push(transfer(&mut b, &mut a));
        assert_eq!(a.endpoint.site.local(), before[A]);
        assert_eq!(b.endpoint.site.local(), before[B]);
        assert_eq!((a.endpoint.exports(), b.endpoint.exports()), (i + 1, i + 1));
        assert_eq!(replay(&mut a, &right[i]), Ok(Some(Duplicate)));
        assert_eq!(replay(&mut b, &left[i]), Ok(Some(Duplicate)));
    }
    for (reader, packets) in [(&mut a, &right), (&mut b, &left)] {
        reader.endpoint.hide(0);
        assert_eq!(reader.endpoint.visible().len(), 15);
        assert_eq!(replay(reader, &packets[0]), Ok(Some(Reserved)));
        reader.endpoint.withdraw(1);
        let post = reader.endpoint.site.post("seventeenth");
        assert!(reader.endpoint.stage(post));
        assert_eq!(reader.prepare(0), Err(Full));
        assert_eq!(reader.endpoint.exports(), 16);
        assert!(!reader.off());
    }
    // Model a dishonest paired publisher reattesting every local export.
    // Each endpoint uses its own complete index, including withdrawn IDs.
    for (reader, packets, binding) in [
        (&mut a, &left, right[0][0].binding.clone()),
        (&mut b, &right, left[0][0].binding.clone()),
    ] {
        let own = reader.endpoint.site.local();
        for chunks in packets {
            let bytes = chunks
                .iter()
                .flat_map(|part| part.bytes.iter().copied())
                .collect::<Vec<_>>();
            let start = 23 + bytes[22] as usize;
            let mut record = stream::decode(&mut &bytes[start..], false).unwrap();
            record.sender = binding.sender;
            record.recipient = binding.recipient;
            let mut outcome = None;
            for (i, bytes) in response(&record, binding.connection)
                .unwrap()
                .chunks(64)
                .enumerate()
            {
                outcome = reader
                    .receive(
                        0,
                        &Chunk::authenticated(
                            binding.clone(),
                            record.position.unwrap(),
                            i * 64,
                            bytes.to_vec(),
                        ),
                    )
                    .unwrap();
            }
            assert_eq!(outcome, Some(Reflected));
        }
        assert_eq!(reader.endpoint.site.local(), own);
    }
}

#[test]
fn canonical_size_ceiling_is_checked_before_any_handoff() {
    for expected in [4096, 4097] {
        let (mut a, mut b, _dir) = pair();
        prepare(&mut a, "source of canonical headers");
        let mut record = a
            .endpoint
            .active
            .as_ref()
            .unwrap()
            .publisher
            .generation()
            .clone();
        let original = &a
            .session
            .as_ref()
            .unwrap()
            .pending
            .as_ref()
            .unwrap()
            .record
            .wire;
        let headers = Article::parse(original.as_bytes())
            .unwrap()
            .headers()
            .clone();
        // The codec can construct a canonical peer article beyond the local
        // post ceiling. Derive its exact length from fixed 60-byte lines.
        let header_len = Article::new(headers.clone(), String::new())
            .unwrap()
            .to_wire()
            .unwrap()
            .len();
        let count = expected - header_len - 4;
        let body = ("x".repeat(60) + "\n").repeat(count / 62) + &"x".repeat(count % 62 + 1);
        let wire = Article::new(headers, body).unwrap().to_wire().unwrap();
        assert_eq!(wire.len(), expected);
        let record = Record {
            sender: PEERS[A],
            recipient: PEERS[B],
            room: 1,
            generation: std::mem::take(&mut record),
            position: Some(1),
            wire,
        };
        let encoded = response(&record, [0x55; 16]);
        if expected == 4096 {
            let bytes = encoded.unwrap();
            let binding = a.session.as_ref().unwrap().binding.clone();
            let mut outcome = None;
            for (i, part) in bytes.chunks(64).enumerate() {
                outcome = b
                    .receive(
                        0,
                        &Chunk::authenticated(binding.clone(), 1, i * 64, part.to_vec()),
                    )
                    .unwrap();
            }
            assert_eq!(outcome, Some(New));
            assert_eq!(b.endpoint.visible()[0].len(), 4096);
        } else {
            assert_eq!(encoded, Err(Stop));
        }
    }
}

#[test]
fn heartbeat_replies_bind_peer_connection_generation_and_outstanding_challenge() {
    for fault in 0..7 {
        let (mut a, mut b, _dir) = pair();
        let five = a.challenge(5_000).unwrap().unwrap();
        let mut reply = b.answer(5_000, &five).unwrap();
        match fault {
            0 => reply.binding.sender = PEERS[A],
            1 => reply.binding.connection[0] ^= 1,
            2 => {
                let old = &mut reply.binding.generation[0];
                let next = if old.starts_with('0') { "1" } else { "0" };
                old.replace_range(..1, next);
            }
            3 => reply.challenge.sent += 1,
            4 => reply.challenge.serial += 1,
            5 => {
                a.reply(5_000, &reply).unwrap();
            }
            6 => {
                let ten = a.challenge(10_000).unwrap().unwrap();
                let newer = b.answer(10_000, &ten).unwrap();
                a.reply(10_000, &newer).unwrap();
            }
            _ => unreachable!(),
        }
        assert_eq!(a.reply(10_000, &reply), Err(Stop), "fault {fault}");
        assert!(a.off());
    }
}

#[test]
fn silence_and_backward_time_stop_without_reading_another_frame() {
    for bad_time in [4_999, 15_000] {
        let (mut a, mut b, _dir) = pair();
        prepare(&mut a, "pending loss");
        let part = a.send(5_000, 64).unwrap();
        b.receive(5_000, &part).unwrap();
        assert_eq!(a.check(bad_time), Err(Stop));
        assert!(a.off());
        // A partition can delay the peer, but cannot renew its own deadline.
        assert!(b.check(14_999).is_ok());
        assert_eq!(b.check(15_000), Err(Stop));
        assert!(b.off());
    }
}

#[test]
fn removal_restore_and_old_traffic_require_fresh_approvals_and_future_consent() {
    for restored in [[true, false], [false, true], [true, true]] {
        let (mut a, mut b, dir) = pair();
        let before = a.endpoint.site.post("before the next invitation");
        let snapshots = [dir.0.join("a-snapshot"), dir.0.join("b-snapshot")];
        a.endpoint.site.board.export_local(&snapshots[A]).unwrap();
        b.endpoint.site.board.export_local(&snapshots[B]).unwrap();
        prepare(&mut a, "old response");
        let old = a.send(0, 64).unwrap();
        let heartbeat = a.challenge(5_000).unwrap().unwrap();
        let reply = b.answer(5_000, &heartbeat).unwrap();
        a.stop();
        b.stop();
        if restored[A] {
            a.endpoint.restore(&snapshots[A], &dir.0.join("a-restored"));
        }
        if restored[B] {
            b.endpoint.restore(&snapshots[B], &dir.0.join("b-restored"));
        }
        assert!(a.off() && b.off());
        // Reopening an endpoint has no authority until both operators issue
        // distinct fresh challenges and approvals through the existing API.
        assert!(!a.endpoint.stage(before));
        super::super::super::connect(&mut a.endpoint, &mut b.endpoint);
        let mut a = Offline::new(a.endpoint, [0x66; 16], 0);
        let mut b = Offline::new(b.endpoint, [0x66; 16], 0);
        assert!(!a.endpoint.stage(before));
        assert_eq!(a.reply(0, &reply), Err(Stop));
        assert_eq!(b.receive(0, &old), Err(Stop));
        assert!(a.off() && b.off());
        super::super::super::connect(&mut a.endpoint, &mut b.endpoint);
        let mut a = Offline::new(a.endpoint, [0x77; 16], 0);
        let mut b = Offline::new(b.endpoint, [0x77; 16], 0);
        prepare(&mut a, "fresh future consent");
        transfer(&mut a, &mut b);
        assert_eq!(b.endpoint.visible().len(), 1);
    }
}

#[test]
fn serialized_pending_body_cannot_change_after_local_authorization() {
    let (mut a, _b, _dir) = pair();
    prepare(&mut a, "immutablemarker");
    let pending = a.session.as_mut().unwrap().pending.as_mut().unwrap();
    let index = pending
        .bytes
        .windows(15)
        .position(|part| part == b"immutablemarker")
        .unwrap();
    pending.bytes[index] = b'X';
    assert!(matches!(a.send(0, 64), Err(Stop)));
    assert!(a.off());
}

#[test]
fn carrier_integrity_offsets_and_incomplete_input_prevent_splicing() {
    for fault in 0..5 {
        let (mut a, mut b, _dir) = pair();
        prepare(&mut a, "first carrier response");
        let first = a.send(0, 64).unwrap();
        assert_eq!(b.receive(0, &first), Ok(None));
        let mut next = a.send(0, 64).unwrap();
        match fault {
            0 => next.bytes[0] ^= 1,
            1 => next.offset += 1,
            2 => {
                while a.pending() {
                    a.send(0, 64).unwrap();
                }
                prepare(&mut a, "a different carrier response");
                a.send(0, 64).unwrap();
                next = a.send(0, 64).unwrap();
            }
            3 => next = first.clone(),
            4 => next = Chunk::authenticated(first.binding.clone(), 1, 64, Vec::new()),
            _ => unreachable!(),
        }
        assert_eq!(b.receive(0, &next), Err(Stop));
        assert!(b.off());
    }
}

#[test]
fn a_known_id_with_changed_canonical_text_stops_both_local_directions() {
    let (mut a, mut b, _dir) = pair();
    prepare(&mut a, "delivered text");
    transfer(&mut a, &mut b);
    let wire = b.endpoint.visible()[0].to_owned();
    prepare(&mut b, "outbound when the receipt conflicts");
    let old = Article::parse(wire.as_bytes()).unwrap();
    let record = Record {
        sender: PEERS[A],
        recipient: PEERS[B],
        room: 1,
        generation: a.session.as_ref().unwrap().binding.generation.clone(),
        position: Some(1),
        wire: Article::new(old.headers().clone(), "different body".into())
            .unwrap()
            .to_wire()
            .unwrap(),
    };
    let binding = a.session.as_ref().unwrap().binding.clone();
    let mut result = Ok(None);
    for (i, bytes) in response(&record, [0x55; 16])
        .unwrap()
        .chunks(64)
        .enumerate()
    {
        result = b.receive(
            0,
            &Chunk::authenticated(binding.clone(), 1, i * 64, bytes.to_vec()),
        );
        if result.is_err() {
            break;
        }
    }
    assert_eq!(result, Err(Stop));
    assert!(b.off());
    assert!(!b.pending());
    assert_eq!(b.deadline(), None);
}

#[test]
fn asymmetric_heartbeat_loss_discards_populated_sessions_at_each_local_deadline() {
    let (mut a, mut b, _dir) = pair();
    prepare(&mut a, "left export");
    transfer(&mut a, &mut b);
    prepare(&mut b, "right export");
    transfer(&mut b, &mut a);
    prepare(&mut a, "left pending");
    prepare(&mut b, "right pending");
    assert_eq!((a.endpoint.exports(), b.endpoint.exports()), (2, 2));
    assert_eq!(
        (a.endpoint.visible().len(), b.endpoint.visible().len()),
        (1, 1)
    );
    let challenge = a.challenge(5_000).unwrap().unwrap();
    let reply = b.answer(5_000, &challenge).unwrap();
    a.reply(5_000, &reply).unwrap();
    assert!(a.check(14_999).is_ok() && b.check(14_999).is_ok());
    assert_eq!(b.check(15_000), Err(Stop));
    assert!(b.off() && !b.pending());
    assert!(a.check(19_999).is_ok());
    assert_eq!(a.check(20_000), Err(Stop));
    assert!(a.off() && !a.pending());
    assert!(a.endpoint.active.is_none() && b.endpoint.active.is_none());
}

#[test]
fn timely_bilateral_heartbeats_preserve_the_session_with_bounded_challenges() {
    let (mut a, mut b, _dir) = pair();
    for now in (5_000..=50_000).step_by(5_000) {
        let left = a.challenge(now).unwrap().unwrap();
        let right = b.challenge(now).unwrap().unwrap();
        let to_a = b.answer(now, &left).unwrap();
        let to_b = a.answer(now, &right).unwrap();
        a.reply(now, &to_a).unwrap();
        b.reply(now, &to_b).unwrap();
        assert_eq!(a.deadline(), Some(now + 15_000));
        assert_eq!(b.deadline(), Some(now + 15_000));
        assert!(a.session.as_ref().unwrap().challenges.is_empty());
        assert!(b.session.as_ref().unwrap().challenges.is_empty());
    }
    a.stop();
    b.stop();
    assert!(a.off() && b.off());
}
