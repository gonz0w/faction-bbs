use super::*;
use std::io::{Read, Write};

fn blocked<T: std::fmt::Debug>(r: std::io::Result<T>) {
    assert_eq!(r.unwrap_err().kind(), std::io::ErrorKind::WouldBlock);
}
fn ready() -> Ready {
    Ready {
        read: true,
        write: true,
    }
}
fn authenticate(e: &mut Driver, m: &mut Memory) {
    assert_eq!(
        e.turn(1, ready(), true, false, m, |op, _| {
            assert!(matches!(op, Operation::Handshake));
            Outcome::Authenticated
        }),
        Turn::Advanced
    );
}
fn no_call(_: Operation<'_>, _: &mut Memory) -> Outcome {
    panic!("unexpected operation")
}

#[test]
fn aggregate_budget_shared_across_short_reads_and_writes() {
    for read_first in [true, false] {
        let mut m = Memory::new();
        m.feed(&[7; 4096]).unwrap();
        m.configure(ready(), 777, 501);
        let mut b = [0; 900];
        let mut total = 0;
        for _ in 0..20 {
            let results = if read_first {
                [m.read(&mut b), m.write(&b)]
            } else {
                [m.write(&b), m.read(&mut b)]
            };
            for r in results {
                match r {
                    Ok(n) => total += n,
                    Err(e) => assert_eq!(e.kind(), std::io::ErrorKind::WouldBlock),
                }
            }
        }
        assert_eq!(total, 4096);
        assert_eq!(m.used(), 4096);
        blocked(m.read(&mut b));
        blocked(m.write(&b));
        m.begin_turn();
        assert!(m.write(&b).unwrap() > 0);
    }
}

#[test]
fn memory_storage_short_io_backpressure_and_empty_operations() {
    let mut m = Memory::new();
    m.feed(&[3; STORAGE_LIMIT]).unwrap();
    assert!(m.feed(&[1]).is_err());
    blocked(m.write(b"x"));
    m.configure(
        Ready {
            read: false,
            write: false,
        },
        2,
        3,
    );
    blocked(m.read(&mut [0; 8]));
    assert_eq!(m.read(&mut []).unwrap(), 0);
    assert_eq!(m.write(&[]).unwrap(), 0);
    m.configure(ready(), 2, 3);
    let mut b = [0; 8];
    assert_eq!(m.read(&mut b).unwrap(), 2);
    assert_eq!(&b[..2], &[3, 3]);
    assert_eq!(m.write(b"abcd").unwrap(), 2);
    let mut out = [0; 8];
    assert_eq!(m.drain(&mut out), 2);
    assert_eq!(&out[..2], b"ab");
    m.configure(ready(), 0, 0);
    blocked(m.read(&mut b));
    blocked(m.write(b"x"));
    assert!(m.stored() <= STORAGE_LIMIT);
}

#[test]
fn authentication_queue_boundary_and_single_slot() {
    let (mut e, mut m) = (Driver::new(0), Memory::new());
    assert_eq!(e.submit(0, b"secret"), Err(SubmitError::Unauthenticated));
    authenticate(&mut e, &mut m);
    assert_eq!(e.submit(1, &[]), Err(SubmitError::Size));
    assert_eq!(e.submit(1, &[0; 513]), Err(SubmitError::Size));
    e.submit(1, &[0; 512]).unwrap();
    assert_eq!(e.submit(1, b"second"), Err(SubmitError::Busy));
}

#[test]
fn opposite_readiness_and_unchanged_retries_then_short_success() {
    let (mut e, mut m) = (Driver::new(0), Memory::new());
    authenticate(&mut e, &mut m);
    e.submit(2, b"abcdef").unwrap();
    let mut address = 0;
    let write_ready = Ready {
        read: false,
        write: true,
    };
    let read_ready = Ready {
        read: true,
        write: false,
    };
    assert_eq!(
        e.turn(2, write_ready, true, false, &mut m, |op, _| {
            let Operation::Write(bytes) = op else {
                panic!()
            };
            assert_eq!(bytes, b"abcdef");
            address = bytes.as_ptr() as usize;
            Outcome::Want(Interest::Read)
        }),
        Turn::Advanced
    );
    assert_eq!(
        e.turn(3, write_ready, true, false, &mut m, no_call),
        Turn::Waiting
    );
    e.turn(4, read_ready, true, false, &mut m, |op, _| {
        let Operation::Write(bytes) = op else {
            panic!()
        };
        assert_eq!(bytes, b"abcdef");
        assert_eq!(bytes.as_ptr() as usize, address);
        Outcome::Progress(2)
    });
    e.turn(5, ready(), true, false, &mut m, |op, _| {
        let Operation::Write(bytes) = op else {
            panic!()
        };
        assert_eq!(bytes, b"cdef");
        Outcome::Progress(4)
    });
    assert_eq!(e.pending_len(), 0);
    e.turn(6, ready(), true, false, &mut m, |op, _| {
        assert!(matches!(op, Operation::Read));
        Outcome::Want(Interest::Write)
    });
    assert_eq!(
        e.turn(7, read_ready, true, false, &mut m, no_call),
        Turn::Waiting
    );
    e.turn(8, write_ready, true, false, &mut m, |op, _| {
        assert!(matches!(op, Operation::Read));
        Outcome::Progress(1)
    });
}

#[test]
fn one_operation_per_turn_even_when_budget_exhausted() {
    let (mut e, mut m) = (Driver::new(0), Memory::new());
    m.feed(&[0; 4096]).unwrap();
    let mut calls = 0;
    for now in 0..4 {
        assert_eq!(
            e.turn(now, ready(), true, false, &mut m, |_, m| {
                calls += 1;
                assert_eq!(
                    m.read(&mut [0; 3000]).unwrap(),
                    3000usize.min(if now == 0 { 4096 } else { 1096 })
                );
                assert_eq!(
                    m.write(&[0; 4096]).unwrap(),
                    if now == 0 { 1096 } else { 3000 }
                );
                blocked(m.write(b"x"));
                Outcome::Want(Interest::Write)
            }),
            Turn::Advanced
        );
        if now == 1 {
            break;
        }
    }
    assert_eq!(calls, 2);
}

#[test]
fn handshake_deadline_is_absolute_and_checked_without_readiness() {
    let (mut e, mut m) = (Driver::new(10), Memory::new());
    for now in [10, 1000, 5009] {
        assert_eq!(
            e.turn(now, ready(), true, false, &mut m, |_, _| Outcome::Want(
                Interest::Read
            )),
            Turn::Advanced
        );
    }
    assert_eq!(
        e.turn(5010, Ready::default(), true, false, &mut m, no_call),
        Turn::Closed
    );
    assert!(e.failed());
}

#[test]
fn pending_write_deadline_does_not_restart_on_progress_or_want() {
    let (mut e, mut m) = (Driver::new(0), Memory::new());
    authenticate(&mut e, &mut m);
    e.submit(20, b"abc").unwrap();
    e.turn(21, ready(), true, false, &mut m, |_, _| {
        Outcome::Progress(1)
    });
    e.turn(5019, ready(), true, false, &mut m, |_, _| {
        Outcome::Want(Interest::Read)
    });
    assert_eq!(
        e.turn(5020, Ready::default(), true, false, &mut m, no_call),
        Turn::Closed
    );
    assert_eq!(e.pending_len(), 0);
    assert_eq!(e.submit(5021, b"abc"), Err(SubmitError::Closed));
    assert_eq!(
        e.turn(6000, ready(), true, false, &mut m, no_call),
        Turn::Closed
    );
}

#[test]
fn cancellation_and_lost_authority_discard_partial_output_without_replay() {
    for cancel in [true, false] {
        let (mut e, mut m) = (Driver::new(0), Memory::new());
        authenticate(&mut e, &mut m);
        e.submit(2, b"abcdef").unwrap();
        e.turn(2, ready(), true, false, &mut m, |op, m| {
            let Operation::Write(bytes) = op else {
                panic!()
            };
            m.configure(ready(), 99, 2);
            Outcome::Progress(m.write(bytes).unwrap())
        });
        assert_eq!(e.pending_len(), 4);
        assert_eq!(
            e.turn(3, ready(), cancel, cancel, &mut m, no_call),
            Turn::Closed
        );
        assert_eq!(e.pending_len(), 0);
        let mut out = [0; 8];
        assert_eq!(m.drain(&mut out), 2);
        assert_eq!(&out[..2], b"ab");
        assert_eq!(
            e.turn(4, ready(), true, false, &mut m, no_call),
            Turn::Closed
        );
    }
}

#[test]
fn failure_and_invalid_results_never_retry() {
    for outcome in [
        Outcome::Failed,
        Outcome::Progress(0),
        Outcome::Progress(4),
        Outcome::Authenticated,
    ] {
        let (mut e, mut m) = (Driver::new(0), Memory::new());
        authenticate(&mut e, &mut m);
        e.submit(2, b"abc").unwrap();
        assert_eq!(
            e.turn(2, ready(), true, false, &mut m, |_, _| outcome),
            Turn::Closed
        );
        assert_eq!(
            e.turn(3, ready(), true, false, &mut m, no_call),
            Turn::Closed
        );
    }
}

#[test]
fn pending_read_want_write_is_preserved_despite_new_submission() {
    let (mut e, mut m) = (Driver::new(0), Memory::new());
    authenticate(&mut e, &mut m);
    e.turn(2, ready(), true, false, &mut m, |op, _| {
        assert!(matches!(op, Operation::Read));
        Outcome::Want(Interest::Write)
    });
    e.submit(3, b"deferred").unwrap();
    e.turn(4, ready(), true, false, &mut m, |op, _| {
        assert!(matches!(op, Operation::Read));
        Outcome::Progress(1)
    });
    e.turn(5, ready(), true, false, &mut m, |op, _| {
        let Operation::Write(bytes) = op else {
            panic!()
        };
        assert_eq!(bytes, b"deferred");
        Outcome::Progress(bytes.len())
    });
}

#[test]
fn idle_read_want_read_does_not_block_new_write() {
    let (mut e, mut m) = (Driver::new(0), Memory::new());
    authenticate(&mut e, &mut m);
    e.turn(2, ready(), true, false, &mut m, |op, _| {
        assert!(matches!(op, Operation::Read));
        Outcome::Want(Interest::Read)
    });
    e.submit(3, b"wake").unwrap();
    assert_eq!(
        e.turn(
            4,
            Ready {
                read: false,
                write: true
            },
            true,
            false,
            &mut m,
            |op, _| {
                let Operation::Write(bytes) = op else {
                    panic!()
                };
                assert_eq!(bytes, b"wake");
                Outcome::Progress(bytes.len())
            }
        ),
        Turn::Advanced
    );
    assert_eq!(e.pending_len(), 0);
}

#[test]
fn pending_write_address_and_bytes_survive_driver_move() {
    let (mut e, mut m) = (Driver::new(0), Memory::new());
    authenticate(&mut e, &mut m);
    e.submit(2, b"stable").unwrap();
    let mut address = 0;
    e.turn(2, ready(), true, false, &mut m, |op, _| {
        let Operation::Write(bytes) = op else {
            panic!()
        };
        address = bytes.as_ptr() as usize;
        Outcome::Want(Interest::Read)
    });
    let mut moved = Box::new(e);
    moved.turn(3, ready(), true, false, &mut m, |op, _| {
        let Operation::Write(bytes) = op else {
            panic!()
        };
        assert_eq!(bytes, b"stable");
        assert_eq!(bytes.as_ptr() as usize, address);
        Outcome::Progress(bytes.len())
    });
}
