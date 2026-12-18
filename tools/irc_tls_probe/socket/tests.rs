use super::*;
use crate::peer::{Mode, Peer};

fn client(peer: &Peer) -> Endpoint {
    Endpoint::new(peer.addr, "ca.pem", "chat.test", 0).unwrap()
}
fn sweep(c: &mut Endpoint, origin: Instant) {
    let r = c.poll(Duration::from_millis(10)).unwrap();
    c.turn(origin.elapsed().as_millis() as u64, r, true, false);
    assert!(c.metrics.max_bytes <= TURN_BYTES);
}
fn authenticate(c: &mut Endpoint, origin: Instant) {
    while !c.authenticated && !c.closed && origin.elapsed() < Duration::from_secs(5) {
        sweep(c, origin);
    }
    assert!(c.authenticated, "{:?}", c.failure);
    assert!(c.connect_checked);
    assert_eq!(c.stream.ssl().version_str(), "TLSv1.3");
}
fn until(c: &mut Endpoint, origin: Instant, predicate: impl Fn(&Endpoint) -> bool) {
    while !predicate(c) && !c.closed && origin.elapsed() < Duration::from_secs(5) {
        sweep(c, origin);
    }
    assert!(predicate(c), "{:?}", c.failure);
}
#[test]
fn verified_fragmented_registration_and_no_replay() {
    let p = Peer::new(Mode::Echo);
    let origin = Instant::now();
    let mut c = client(&p);
    assert_eq!(c.submit(0, REGISTRATION), Err(SubmitError::Unauthenticated));
    assert!(
        rustix::fs::fcntl_getfl(c.stream.get_ref().socket())
            .unwrap()
            .contains(rustix::fs::OFlags::NONBLOCK)
    );
    assert!(
        rustix::io::fcntl_getfd(c.stream.get_ref().socket())
            .unwrap()
            .contains(rustix::io::FdFlags::CLOEXEC)
    );
    c.read_cap = 7;
    c.write_cap = 9;
    authenticate(&mut c, origin);
    c.submit(origin.elapsed().as_millis() as u64, REGISTRATION)
        .unwrap();
    until(&mut c, origin, |c| c.frame.is_some());
    assert_eq!(c.take_frame().unwrap(), b":fixture 001 probe :ok\r\n");
    assert_eq!(c.metrics.application_written, REGISTRATION.len());
    assert!(c.metrics.partial_writes > 0);
    drop(c);
    let seen = p.finish();
    assert_eq!(seen, REGISTRATION);
}
#[test]
fn private_trust_and_dns_reject_before_application_even_with_ambient_ca() {
    assert_eq!(
        std::env::var_os("SSL_CERT_FILE").map(std::path::PathBuf::from),
        Some(path("ca.pem"))
    );
    for (ca, dns) in [("wrong.pem", "chat.test"), ("ca.pem", "wrong.test")] {
        let p = Peer::new(Mode::Echo);
        let origin = Instant::now();
        let mut c = Endpoint::new(p.addr, ca, dns, 0).unwrap();
        while !c.closed && origin.elapsed() < Duration::from_secs(5) {
            sweep(&mut c, origin);
        }
        assert!(c.closed);
        assert!(!c.authenticated);
        assert_eq!(c.metrics.application_written, 0);
        assert_eq!(c.submit(1, REGISTRATION), Err(SubmitError::Closed));
        drop(c);
        assert!(p.finish().is_empty());
    }
}
#[test]
fn pending_decrypted_frames_near_saturation_then_quiet_do_not_spin() {
    let payload = [b"x".repeat(INPUT_LIMIT - 2), b"\r\nsecond\r\n".to_vec()].concat();
    let p = Peer::new(Mode::Burst(payload));
    let origin = Instant::now();
    let mut c = client(&p);
    authenticate(&mut c, origin);
    until(&mut c, origin, |c| c.frame.is_some());
    assert_eq!(c.take_frame().unwrap().len(), INPUT_LIMIT);
    until(&mut c, origin, |c| c.frame.is_some());
    assert_eq!(c.take_frame().unwrap(), b"second\r\n");
    // Idle read transitions to WANT_READ; no OUT-only wakeup loop.
    for _ in 0..3 {
        sweep(&mut c, origin);
    }
    let calls = c.metrics.calls;
    let start = Instant::now();
    for _ in 0..10 {
        sweep(&mut c, origin);
    }
    assert_eq!(c.metrics.calls, calls);
    assert!(start.elapsed() >= Duration::from_millis(70));
    assert!(c.metrics.pending_reads > 0);
    drop(c);
    p.finish();
}
#[test]
fn bounds_overflow_and_single_slot() {
    let p = Peer::new(Mode::Hold);
    let origin = Instant::now();
    let mut c = client(&p);
    authenticate(&mut c, origin);
    assert_eq!(c.submit(0, &[]), Err(SubmitError::Size));
    assert_eq!(c.submit(0, &[0; WRITE_LIMIT + 1]), Err(SubmitError::Size));
    c.submit(0, REGISTRATION).unwrap();
    assert_eq!(c.submit(0, REGISTRATION), Err(SubmitError::Busy));
    drop(c);
    p.finish();
    let p = Peer::new(Mode::Burst(vec![b'x'; INPUT_LIMIT + 1]));
    let origin = Instant::now();
    let mut c = client(&p);
    authenticate(&mut c, origin);
    until(&mut c, origin, |c| c.closed);
    assert_eq!(c.failure, Some("input bound"));
    drop(c);
    p.finish();
}
#[test]
fn withdrawal_after_partial_ciphertext_discards_pinned_write() {
    let p = Peer::new(Mode::Hold);
    let origin = Instant::now();
    let mut c = client(&p);
    authenticate(&mut c, origin);
    c.write_cap = 1;
    c.submit(12, REGISTRATION).unwrap();
    let address = c.pending.as_ptr();
    let r = c.poll(Duration::from_millis(10)).unwrap();
    c.turn(12, r, true, false);
    assert!(c.stream.get_ref().used > 0);
    assert!(c.length > 0);
    assert_eq!(c.metrics.application_written, 0);
    assert_eq!(address, c.pending.as_ptr());
    let calls = c.metrics.calls;
    c.turn(13, Ready::both(), false, false);
    assert!(c.closed);
    assert!(c.pending.iter().all(|b| *b == 0));
    for _ in 0..20 {
        c.turn(14, Ready::both(), true, false);
    }
    assert_eq!(c.metrics.calls, calls);
    assert_eq!(c.submit(14, REGISTRATION), Err(SubmitError::Closed));
    drop(c);
    assert!(p.finish().is_empty());
}
#[test]
fn controlled_absolute_deadlines_and_backpressure_do_not_restart() {
    let p = Peer::new(Mode::Stall);
    let mut c = client(&p);
    let r = c.poll(Duration::from_millis(10)).unwrap();
    c.turn(4999, r, true, false);
    c.turn(5000, Ready::both(), true, false);
    assert_eq!(c.failure, Some("connection deadline"));
    drop(c);
    p.finish();
    let p = Peer::new(Mode::Hold);
    let origin = Instant::now();
    let mut c = client(&p);
    authenticate(&mut c, origin);
    c.write_cap = 0;
    c.submit(100, REGISTRATION).unwrap();
    for now in [100, 500, 2000, 5099] {
        c.turn(now, Ready::both(), true, false);
        assert!(!c.closed);
    }
    assert!(c.metrics.write_wants >= 1);
    assert_eq!(c.metrics.application_written, 0);
    c.turn(5100, Ready::both(), true, false);
    assert_eq!(c.failure, Some("write deadline"));
    drop(c);
    assert!(p.finish().is_empty());
}
#[test]
fn link_loss_is_terminal_without_reconnect_or_replay() {
    let p = Peer::new(Mode::Drop);
    let origin = Instant::now();
    let mut c = client(&p);
    authenticate(&mut c, origin);
    until(&mut c, origin, |c| c.closed);
    let calls = c.metrics.calls;
    for _ in 0..30 {
        c.turn(1, Ready::both(), true, false);
    }
    assert_eq!(calls, c.metrics.calls);
    assert_eq!(c.metrics.connect_calls, 1);
    assert_eq!(c.submit(1, REGISTRATION), Err(SubmitError::Closed));
    drop(c);
    p.finish();
}
#[test]
#[ignore = "requires owned plain and ANSI terminal descriptors from lead"]
fn active_sessions() {
    let mut sessions = crate::local::Sessions::new();
    let p = Peer::new(Mode::Stall);
    let origin = Instant::now();
    let mut c = client(&p);
    let setup = origin.elapsed();
    let mut sweeps = 0;
    let mut max_work = Duration::ZERO;
    let mut max_poll = Duration::ZERO;
    let mut max_sweep = Duration::ZERO;
    let mut previous = Instant::now();
    while !c.closed && origin.elapsed() < Duration::from_secs(6) {
        let sweep_start = Instant::now();
        max_sweep = max_sweep.max(sweep_start.duration_since(previous));
        previous = sweep_start;
        let poll_start = Instant::now();
        let (r, local) = c
            .poll_with(Duration::from_millis(10), Some(&sessions))
            .unwrap();
        max_poll = max_poll.max(poll_start.elapsed());
        let work_start = Instant::now();
        sessions.step(local);
        c.turn(origin.elapsed().as_millis() as u64, r, true, false);
        max_work = max_work.max(work_start.elapsed());
        sweeps += 1;
    }
    let elapsed = origin.elapsed();
    sessions.finish();
    assert_eq!(c.failure, Some("connection deadline"));
    assert!(elapsed >= Duration::from_secs(5));
    assert!(elapsed < Duration::from_secs(6));
    assert!((300..=650).contains(&sweeps), "sweeps={sweeps}");
    assert_eq!(c.metrics.application_written, 0);
    assert!(c.metrics.calls < 10, "stall retry storm: {:?}", c.metrics);
    println!(
        "active setup_us={} elapsed_us={} sweeps={sweeps} max_start_to_start_us={} max_work_us={} max_poll_us={} tls={:?}",
        setup.as_micros(),
        elapsed.as_micros(),
        max_sweep.as_micros(),
        max_work.as_micros(),
        max_poll.as_micros(),
        c.metrics
    );
    drop(c);
    p.finish();
}

#[test]
fn occupied_slot_parks_even_with_another_record_ready_then_expires() {
    let p = Peer::new(Mode::Burst(
        [b"first\r\n".to_vec(), vec![b'x'; 20000]].concat(),
    ));
    let origin = Instant::now();
    let mut c = client(&p);
    authenticate(&mut c, origin);
    until(&mut c, origin, |c| c.frame.is_some());
    let start = Instant::now();
    let calls = c.metrics.calls;
    for _ in 0..10 {
        sweep(&mut c, origin);
    }
    assert!(
        start.elapsed() >= Duration::from_millis(70),
        "spun on a full slot"
    );
    assert_eq!(calls, c.metrics.calls);
    let deadline = c.frame_started.unwrap() + 30000;
    c.turn(deadline - 1, Ready::both(), true, false);
    assert!(!c.closed);
    c.turn(deadline, Ready::both(), true, false);
    assert_eq!(c.failure, Some("frame deadline"));
    assert!(c.take_frame().is_none());
    drop(c);
    p.finish();
}
#[test]
fn partial_frame_does_not_gain_time_from_fragmentation() {
    let p = Peer::new(Mode::Burst(b"incomplete".to_vec()));
    let origin = Instant::now();
    let mut c = client(&p);
    c.read_cap = 5;
    authenticate(&mut c, origin);
    until(&mut c, origin, |c| c.frame_started.is_some());
    let deadline = c.frame_started.unwrap() + 5000;
    c.turn(deadline - 1, Ready::both(), true, false);
    assert!(!c.closed);
    c.turn(deadline, Ready::both(), true, false);
    assert_eq!(c.failure, Some("frame deadline"));
    drop(c);
    p.finish();
}
