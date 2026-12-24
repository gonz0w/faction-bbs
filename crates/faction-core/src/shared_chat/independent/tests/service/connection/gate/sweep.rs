//! Offline scheduler fixture. No socket or wall-clock wait.
use super::super::{pair, send};
use super::*;

#[test]
fn quiet_write_expiry_also_closes_the_verified_socket() {
    let mut a = Connection::configured(Side::Owner, Service::Ergo);
    let mut b = Connection::configured(Side::Subscriber, Service::Ergo);
    let (x, y) = pair(&mut a, &mut b, "ergo.test");
    let held = send(&mut b, y, SUBSCRIBER, "held");
    a.incoming(x, &held).unwrap();
    let key = a.queue(x, "pending").unwrap();
    a.local.age_write();
    assert!(
        Sweep::new()
            .remote(&mut a, x, &key, PollFlags::empty(), |_| panic!("quiet"))
            .is_err()
    );
    a.assert_retired();
    assert!(a.display(x).is_err());
    assert!(a.write(x, &key, |_| panic!("expired")).is_err());
    a.private_only();
}

#[test]
fn local_work_survives_a_stalled_partial_line_and_abrupt_loss() {
    for loss in [
        PollFlags::HUP | PollFlags::OUT,
        PollFlags::ERR,
        PollFlags::NVAL,
        PollFlags::empty(),
    ] {
        let mut a = Connection::configured(Side::Owner, Service::Ergo);
        let mut b = Connection::configured(Side::Subscriber, Service::Ergo);
        let (x, y) = pair(&mut a, &mut b, "ergo.test");
        let held = send(&mut b, y, SUBSCRIBER, "held");
        a.incoming(x, &held).unwrap();
        let key = a.queue(x, "stalled").unwrap();
        let lease = a.local.board.chat_open(&a.local.root).unwrap();
        a.local.board.chat_join(&lease, "#lobby").unwrap();
        let mut suffix = Vec::new();
        let mut calls = 0;
        for turn in 1..=6 {
            let mut sweep = Sweep::new();
            let flags = match turn {
                4 => PollFlags::IN,
                6 => loss,
                _ => PollFlags::OUT,
            };
            if turn == 6 && flags.is_empty() {
                a.local.age_write();
            }
            let result = sweep.remote(&mut a, x, &key, flags, |bytes| {
                calls += 1;
                assert!(bytes.len() <= 384);
                if turn == 1 {
                    suffix.extend_from_slice(&bytes[7..]);
                    return Ok(7);
                }
                assert_eq!(bytes, suffix);
                Err(std::io::ErrorKind::WouldBlock.into())
            });
            assert_eq!(result.is_err(), turn == 6);
            assert_eq!(sweep.remaining, 15);
            assert!(
                sweep
                    .remote(&mut a, x, &key, PollFlags::OUT, |_| panic!(
                        "second attempt"
                    ))
                    .is_err()
            );
            assert_eq!(sweep.remaining, 15);
            sweep.local(&mut a.local.board, &lease, turn);
            assert_eq!(sweep.remaining, 14);
        }
        assert_eq!(calls, 4);
        a.assert_retired();
        assert!(a.display(x).is_err());
        assert!(a.write(x, &key, |_| panic!("late write")).is_err());
        let local = a.local.board.chat_read(&lease, "#lobby", 0).unwrap();
        assert_eq!(local.messages.len(), 6);
        for (i, line) in local.messages.iter().enumerate() {
            assert_eq!(line.body, format!("local {}", i + 1));
        }
        a.local.board.chat_close(&lease).unwrap();
        b.close(y);
        let (fresh, peer) = pair(&mut a, &mut b, "ergo.test");
        assert!(a.display(fresh).is_err());
        assert!(
            Sweep::new()
                .remote(&mut a, x, &key, PollFlags::HUP, |_| panic!("old socket"))
                .is_err()
        );
        assert!(
            Sweep::new()
                .remote(&mut a, fresh, &key, PollFlags::OUT, |_| panic!("old key"))
                .is_err()
        );
        let line = send(&mut a, fresh, OWNER, "fresh");
        b.incoming(peer, &line).unwrap();
        assert_eq!(b.display(peer).unwrap().body, "fresh");
        assert!(a.incoming(fresh, &held).is_err());
        a.private_only();
        b.private_only();
    }
}

#[test]
fn quiet_sweep_rechecks_authority_before_readiness_returns() {
    let mut a = Connection::configured(Side::Owner, Service::Ergo);
    let mut b = Connection::configured(Side::Subscriber, Service::Ergo);
    let (x, _) = pair(&mut a, &mut b, "ergo.test");
    let key = a.queue(x, "pending").unwrap();
    a.local.board.chat_close(&a.local.lease).unwrap();
    assert!(
        Sweep::new()
            .remote(&mut a, x, &key, PollFlags::empty(), |_| panic!("quiet"))
            .is_err()
    );
    a.assert_retired();
}

use rustix::event::PollFlags;

// Mirror the service's work counter. The service loop itself is private
// to its binary. Reserve at most one turn for the existing Core writer.
struct Sweep {
    remaining: usize,
    remote_used: bool,
}

impl Sweep {
    fn new() -> Self {
        Self {
            remaining: 16,
            remote_used: false,
        }
    }

    fn reserve(&mut self) -> Result<()> {
        if self.remote_used || self.remaining == 0 {
            return Err(Error::Busy);
        }
        self.remote_used = true;
        self.remaining -= 1;
        Ok(())
    }

    fn remote(
        &mut self,
        connection: &mut Connection,
        socket: Socket,
        key: &WriteKey,
        flags: PollFlags,
        write: impl FnOnce(&[u8]) -> std::io::Result<usize>,
    ) -> Result<WriteProgress> {
        self.reserve()?;
        if flags.intersects(PollFlags::HUP | PollFlags::ERR | PollFlags::NVAL) {
            connection.close(socket);
            return Err(Error::Denied);
        }
        if flags.contains(PollFlags::OUT) {
            return connection.write(socket, key, write);
        }
        // A quiet sweep still checks the original absolute deadline and
        // lease. A stale key alone must never close a replacement link.
        let n = connection.active(socket)?;
        let result = n.ep.poll_write(&mut n.board, &n.lease, key);
        if matches!(n.ep.link, Link::Off) {
            connection.close(socket)
        }
        result.map(|_| WriteProgress::Pending)
    }

    fn local(&mut self, board: &mut Board, lease: &ChatLease, request: i64) {
        self.remaining = self.remaining.checked_sub(1).unwrap();
        board
            .chat_send(
                lease,
                "#lobby",
                request,
                &format!("local {request}"),
                ChatKind::Say,
            )
            .unwrap();
    }
}

#[test]
fn idle_probe_has_a_fixed_deadline_and_cannot_follow_a_reconnect() {
    let mut a = Connection::configured(Side::Owner, Service::Ergo);
    let mut b = Connection::configured(Side::Subscriber, Service::Ergo);
    let (x, _) = pair(&mut a, &mut b, "ergo.test");
    let mut idle = Idle::new(x, 0);
    assert!(matches!(
        Sweep::new().idle(&mut a, &mut idle, 29999, None),
        Ok(false)
    ));
    assert!(matches!(
        Sweep::new().idle(&mut a, &mut idle, 30000, None),
        Ok(true)
    ));
    assert!(matches!(
        Sweep::new().idle(&mut a, &mut idle, 37999, None),
        Ok(false)
    ));
    assert!(
        Sweep::new()
            .idle(&mut a, &mut idle, 38000, Some((x, 30000)))
            .is_err()
    );
    a.assert_retired();
    let (fresh, _) = pair(&mut a, &mut b, "ergo.test");
    assert!(
        Sweep::new()
            .idle(&mut a, &mut idle, 38001, Some((x, 30000)))
            .is_err()
    );
    let mut next = Idle::new(fresh, 40000);
    let mut turn = Sweep::new();
    assert!(matches!(
        turn.idle(&mut a, &mut next, 70000, None),
        Ok(true)
    ));
    assert!(turn.idle(&mut a, &mut next, 70000, None).is_err());
    assert_eq!(turn.remaining, 15);
    assert!(matches!(
        Sweep::new().idle(&mut a, &mut next, 77999, Some((fresh, 70000))),
        Ok(false)
    ));
    assert!(matches!(
        Sweep::new().idle(&mut a, &mut next, 78000, None),
        Ok(false)
    ));
    assert!(matches!(
        Sweep::new().idle(&mut a, &mut next, 107999, None),
        Ok(true)
    ));
    assert!(
        Sweep::new()
            .idle(&mut a, &mut next, 108000, Some((x, 30000)))
            .is_err()
    );
    a.assert_retired();
}

// Controlled monotonic milliseconds since fixture start, with no pending
// application operation. A probe is identified by socket and issue time.
// This models a checked PONG event, not IRC serialization or TLS I/O.
struct Idle {
    socket: Socket,
    last: u64,
    probe: Option<u64>,
}

impl Idle {
    fn new(socket: Socket, last: u64) -> Self {
        Self {
            socket,
            last,
            probe: None,
        }
    }
}

impl Sweep {
    fn idle(
        &mut self,
        connection: &mut Connection,
        idle: &mut Idle,
        now: u64,
        pong: Option<(Socket, u64)>,
    ) -> Result<bool> {
        self.reserve()?;
        connection.active(idle.socket)?;
        if let Some(sent) = idle.probe {
            if now.saturating_sub(sent) >= 8000 || pong.is_some_and(|id| id != (idle.socket, sent))
            {
                connection.close(idle.socket);
                return Err(Error::Denied);
            }
            if pong.is_some() {
                idle.last = now;
                idle.probe = None;
            }
        } else if pong.is_some() {
            connection.close(idle.socket);
            return Err(Error::Denied);
        } else if now.saturating_sub(idle.last) >= 30000 {
            idle.probe = Some(now);
            return Ok(true);
        }
        Ok(false)
    }
}
