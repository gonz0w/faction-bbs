use super::*;

fn pair() -> Pair {
    Pair::new("ca.pem", "chat.test", "server.pem").unwrap()
}
fn run_auth(p: &mut Pair) {
    for tick in 0..1000 {
        p.cycle(tick, 37, 29);
        if p.client.authenticated && p.server.authenticated {
            return;
        }
        assert!(
            !p.client.closed && !p.server.closed,
            "{:?} / {:?}",
            p.client.failure,
            p.server.failure
        );
    }
    panic!("handshake made no bounded progress");
}
fn metrics(p: &Pair) {
    for e in [&p.client, &p.server] {
        assert!(e.metrics.max_bytes <= TURN_BYTES);
        assert!(e.metrics.max_stored <= STORAGE_LIMIT);
        assert!(e.metrics.max_pending <= WRITE_LIMIT);
        assert_eq!(e.metrics.calls, e.metrics.turns);
        println!("native metrics: {:?}", e.metrics);
    }
}

#[test]
fn runtime_is_exact_maintained_native_library() {
    println!("runtime={}", openssl::version::version());
    assert_eq!(openssl::version::number(), 0x305000a0);
}

#[test]
fn private_trust_and_dns_authenticate_before_text_and_partial_io_roundtrips() {
    let mut p = pair();
    assert_eq!(
        p.client.submit(0, b"secret"),
        Err(SubmitError::Unauthenticated)
    );
    run_auth(&mut p);
    assert!(p.client.received.is_empty() && p.server.received.is_empty());
    assert_eq!(p.client.metrics.application_written, 0);
    assert_eq!(p.client.stream.ssl().version_str(), "TLSv1.3");
    assert_eq!(
        p.client.stream.ssl().verify_result(),
        openssl::x509::X509VerifyResult::OK
    );
    let body = [b'x'; WRITE_LIMIT];
    p.client.submit(1000, &body).unwrap();
    assert_eq!(p.client.submit(1000, b"second"), Err(SubmitError::Busy));
    for tick in 1000..1500 {
        p.cycle(tick, 7, 11);
        if p.server.received.len() == body.len() {
            break;
        }
    }
    assert_eq!(p.server.received, body);
    assert_eq!(p.client.pending_len(), 0);
    for tick in 1500..1510 {
        p.cycle(tick, 7, 11);
    }
    assert_eq!(p.server.received, body, "no replay");
    assert!(p.client.metrics.partial_writes > 0);
    assert!(p.server.metrics.partial_reads > 0);
    metrics(&p);
}

#[test]
fn wrong_private_trust_rejects_even_when_ambient_store_trusts_the_server() {
    // The runner must set these before process launch; no mutable process env in tests.
    let ambient =
        std::env::var_os("SSL_CERT_FILE").expect("runner supplies ambient trusted ca.pem");
    assert_eq!(std::fs::read(ambient).unwrap(), fixture("ca.pem"));
    let mut p = Pair::new("wrong.pem", "chat.test", "server.pem").unwrap();
    for tick in 0..1000 {
        p.cycle(tick, 97, 83);
        if p.client.closed {
            break;
        }
    }
    assert!(p.client.closed);
    assert!(!p.client.authenticated);
    assert!(
        p.client
            .failure
            .as_deref()
            .unwrap()
            .contains("certificate verify failed")
    );
    assert_eq!(p.client.metrics.application_written, 0);
    assert!(p.server.received.is_empty());
}

#[test]
fn wrong_dns_rejects_valid_private_chain_before_application_data() {
    let mut p = Pair::new("ca.pem", "wrong.test", "server.pem").unwrap();
    for tick in 0..1000 {
        p.cycle(tick, 97, 83);
        if p.client.closed {
            break;
        }
    }
    assert!(p.client.closed && !p.client.authenticated);
    assert_eq!(
        p.client.stream.ssl().verify_result().error_string(),
        "hostname mismatch"
    );
    assert_eq!(p.client.metrics.application_written, 0);
    assert!(p.server.received.is_empty());
}

#[test]
fn actual_implicit_read_wants_write_and_write_wants_read() {
    let mut reading = pair();
    reading.client.stream.get_mut().configure(
        Ready {
            read: true,
            write: false,
        },
        31,
        31,
    );
    reading.client.stream.get_mut().begin_turn();
    let mut buf = [0; WRITE_LIMIT];
    let err = reading.client.stream.ssl_read(&mut buf).unwrap_err();
    assert_eq!(err.code(), ErrorCode::WANT_WRITE);
    assert!(!reading.client.stream.ssl().is_init_finished());
    let mut writing = pair();
    writing
        .client
        .stream
        .get_mut()
        .configure(ready(), usize::MAX, usize::MAX);
    writing.client.stream.get_mut().begin_turn();
    let err = writing
        .client
        .stream
        .ssl_write(b"must not reach peer")
        .unwrap_err();
    assert_eq!(err.code(), ErrorCode::WANT_READ);
    assert!(writing.client.stream.get_mut().used() <= TURN_BYTES);
    assert!(writing.server.received.is_empty());
    println!("actual implicit native readiness: read=WANT_WRITE write=WANT_READ");
}

#[test]
fn stable_pending_write_survives_native_wants_and_move() {
    let mut p = pair();
    run_auth(&mut p);
    p.client.submit(1000, &[b'a'; WRITE_LIMIT]).unwrap();
    let pointer = p.client.pending.as_ptr();
    assert_eq!(
        p.client.turn(1000, ready(), true, false, 13, 0),
        Turn::Advanced
    );
    assert_eq!(p.client.pending_len(), WRITE_LIMIT);
    assert_eq!(p.client.interest, Interest::Write);
    let calls = p.client.metrics.calls;
    assert_eq!(
        p.client.turn(
            1001,
            Ready {
                read: true,
                write: false
            },
            true,
            false,
            13,
            0
        ),
        Turn::Waiting
    );
    assert_eq!(p.client.metrics.calls, calls);
    let mut moved = Box::new(p.client);
    for tick in 1002..1010 {
        moved.turn(tick, ready(), true, false, 13, 0);
        assert_eq!(moved.pending.as_ptr(), pointer);
        assert_eq!(&moved.pending[..], &[b'a'; WRITE_LIMIT]);
        assert_eq!(moved.pending_len(), WRITE_LIMIT);
    }
    assert!(moved.metrics.write_wants >= 2);
}

#[test]
fn invalidation_after_partial_ciphertext_is_terminal_without_replay() {
    let mut p = pair();
    run_auth(&mut p);
    p.client.submit(1000, &[b'z'; WRITE_LIMIT]).unwrap();
    p.client.turn(1000, ready(), true, false, 17, 1);
    assert!(p.client.stream.get_mut().used() > 0);
    assert!(p.client.pending_len() > 0);
    let calls = p.client.metrics.calls;
    assert_eq!(
        p.client.turn(1001, ready(), false, false, 17, 17),
        Turn::Closed
    );
    assert_eq!(p.client.pending_len(), 0);
    assert_eq!(&p.client.pending[..], &[0; WRITE_LIMIT]);
    assert_eq!(p.client.submit(1002, b"retry"), Err(SubmitError::Closed));
    assert_eq!(
        p.client.turn(1002, ready(), true, false, 17, 17),
        Turn::Closed
    );
    assert_eq!(p.client.metrics.calls, calls);
}

#[test]
fn cancellation_and_connection_absolute_deadline_precede_native_calls() {
    for cancel in [false, true] {
        let mut p = pair();
        p.client.turn(0, ready(), true, false, 1, 1);
        let calls = p.client.metrics.calls;
        let now = if cancel { 1 } else { DEADLINE_MS };
        assert_eq!(
            p.client.turn(now, ready(), true, cancel, 1, 1),
            Turn::Closed
        );
        assert_eq!(p.client.metrics.calls, calls);
        assert_eq!(
            p.client.failure.as_deref(),
            Some(if cancel {
                "cancelled"
            } else {
                "connection deadline"
            })
        );
    }
}

#[test]
fn write_absolute_deadline_is_not_extended_by_partial_progress() {
    let mut p = pair();
    run_auth(&mut p);
    p.client.submit(1000, &[b't'; WRITE_LIMIT]).unwrap();
    for tick in [1000, 2000, 4000, 5999] {
        p.client.turn(tick, ready(), true, false, 1, 1);
        // Draining models slow forward transport progress without completing the TLS record.
        let mut wire = [0; TURN_BYTES];
        p.client.stream.get_mut().drain(&mut wire);
        assert!(p.client.pending_len() > 0);
    }
    let calls = p.client.metrics.calls;
    assert_eq!(
        p.client.turn(6000, ready(), true, false, 1, 1),
        Turn::Closed
    );
    assert_eq!(p.client.metrics.calls, calls);
    assert_eq!(p.client.failure.as_deref(), Some("write deadline"));
}

#[test]
fn stalled_readiness_does_not_call_native_or_spin() {
    let mut p = pair();
    p.client.turn(0, ready(), true, false, 17, usize::MAX);
    assert_eq!(p.client.interest, Interest::Read);
    let calls = p.client.metrics.calls;
    for tick in 1..1000 {
        assert_eq!(
            p.client.turn(tick, Ready::default(), true, false, 17, 17),
            Turn::Waiting
        );
    }
    assert_eq!(p.client.metrics.calls, calls);
    assert_eq!(
        p.client
            .turn(DEADLINE_MS, Ready::default(), true, false, 17, 17),
        Turn::Closed
    );
}

#[test]
fn native_turn_budget_is_combined_and_queue_limits_reject_before_copy() {
    let mut p = pair();
    run_auth(&mut p);
    assert_eq!(
        p.client.submit(1000, &[0; WRITE_LIMIT + 1]),
        Err(SubmitError::Size)
    );
    assert_eq!(p.client.submit(1000, &[]), Err(SubmitError::Size));
    p.server.submit(1000, &[b'r'; WRITE_LIMIT]).unwrap();
    for tick in 1000..1020 {
        p.cycle(tick, usize::MAX, usize::MAX);
    }
    assert_eq!(p.client.received, [b'r'; WRITE_LIMIT]);
    metrics(&p);
}

#[test]
fn oversized_certificate_list_fails_for_specific_native_size_reason() {
    let cert = openssl::x509::X509::from_pem(&fixture("oversize.pem")).unwrap();
    assert!(cert.to_der().unwrap().len() > CERT_LIST_LIMIT);
    let mut p = Pair::new("ca.pem", "chat.test", "oversize.pem").unwrap();
    for tick in 0..4000 {
        p.cycle(tick, 251, 251);
        if p.client.closed {
            break;
        }
    }
    assert!(p.client.closed && !p.client.authenticated);
    let reason = p.client.failure.as_deref().unwrap();
    println!(
        "oversize certificate: DER={} default_list_limit={} reason={reason}",
        cert.to_der().unwrap().len(),
        CERT_LIST_LIMIT
    );
    assert!(reason.contains("excessive message size"), "{reason}");
    assert_eq!(p.client.metrics.application_written, 0);
    metrics(&p);
}
