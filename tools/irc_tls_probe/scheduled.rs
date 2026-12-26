//! #540. Compiled as a sibling of the frozen native tests, outside the service.
//!
//! Host reproduction (Rust 1.96.0, offline, umask 077, core dumps disabled).
//! Use a fresh private CARGO_TARGET_DIR and set OPENSSL_DIR to the selected
//! host prefix. From the repository root run:
//!
//! ```sh
//! cargo build --release --offline --locked -p faction-core
//! cargo build --release --offline --locked --manifest-path crates/faction-provider/Cargo.toml -p openssl
//! src="$CARGO_TARGET_DIR/probe"
//! out="$CARGO_TARGET_DIR/release"
//! mkdir -p "$src/controlled"
//! cp tools/irc_tls_probe/mod.rs tools/irc_tls_probe/tests.rs "$src/controlled/"
//! cp tools/irc_tls_probe/native/*.rs tools/irc_tls_probe/scheduled.rs "$src/"
//! printf '\nmod scheduled;\n' >> "$src/lib.rs"
//! rustc --edition=2024 --test -D warnings -O "$src/lib.rs" -L dependency="$out/deps" \
//!   -L native="$OPENSSL_DIR/lib" --extern openssl="$out/libopenssl.rlib" \
//!   --extern faction_core="$out/libfaction_core.rlib" -o "$src/probe"
//! ```
//!
//! Check the linked libraries. Use the throwaway CA and chat.test leaf
//! commands in dev-docs/irc-tls-netbsd.md with the host CLI in a fresh
//! private temporary directory. Set IRC_TLS_FIXTURES to that directory
//! containing ca.pem, server.pem, key.pem and an OWNED file of "540\n".
//! Run `"$src/probe" --test-threads=1 scheduled::`. Remove that owned
//! directory including the local board and keys on every exit and check
//! absence. The historical exact-library assertion targets NetBSD only.
use super::*;
use faction_core::{Board, ChatKind, request_id, shared_chat::sweep::Sweep};
use std::rc::Rc;

fn authenticated() -> Pair {
    let mut pair = Pair::new("ca.pem", "chat.test", "server.pem").unwrap();
    for now in 0..1000 {
        pair.cycle(now, 37, 29);
        if pair.client.authenticated && pair.server.authenticated {
            return pair;
        }
    }
    panic!("no authenticated test pair");
}

#[test]
fn native_retries_share_one_sweep_with_a_local_lease() {
    let root = path("local");
    assert_eq!(fixture("OWNED"), b"540\n");
    assert!(!root.exists());
    let mut board = Board::open(&root).unwrap();
    let secret = request_id().unwrap();
    board.bootstrap("sysop", &secret).unwrap();
    let actor = board.authenticate("sysop", &secret).unwrap();
    let lease = board.chat_open(&actor).unwrap();
    board.chat_join(&lease, "#lobby").unwrap();

    let payload = [b'x'; WRITE_LIMIT];
    let (mut slot, writer) = Slot::start(authenticated(), &payload);
    let ptr = slot.pair.client.pending.as_ptr();
    let mut cursor = 0;
    for tick in 1..=10 {
        let mut sweep = Sweep::default();
        let now = 1000 + tick;
        let readiness = Ready {
            read: true,
            write: tick % 2 == 1,
        };
        let before = slot.pair.client.metrics.calls;
        let expected = if readiness.write {
            Turn::Advanced
        } else {
            Turn::Waiting
        };
        assert_eq!(
            slot.step(&mut sweep, &writer, now, readiness, Event::Poll),
            Some(expected)
        );
        assert_eq!(
            slot.step(&mut sweep, &writer, now, ready(), Event::Poll),
            None
        );
        let client = &slot.pair.client;
        assert_eq!(client.metrics.calls, before + u64::from(readiness.write));
        assert_eq!(client.interest, Interest::Write);
        assert_eq!(client.pending.as_ptr(), ptr);
        assert_eq!(&*client.pending, &payload);
        assert_eq!(client.pending_len(), WRITE_LIMIT);
        assert_eq!(client.submitted, 1000);
        assert!(client.metrics.max_bytes <= 4096);
        assert!(sweep.take_local());
        let body = format!("local {tick}");
        board
            .chat_send(&lease, "#lobby", tick as i64, &body, ChatKind::Say)
            .unwrap();
        assert!(sweep.take_local());
        let page = board.chat_read(&lease, "#lobby", cursor).unwrap();
        assert_eq!(page.messages.len(), 1);
        assert_eq!(page.messages[0].body, body);
        cursor = page.messages[0].sequence;
        for _ in 0..13 {
            assert!(sweep.take_local());
        }
        assert!(!sweep.take_local());
    }
    assert!(slot.pair.client.metrics.write_wants >= 5);
    assert!(slot.pair.server.received.is_empty());
    finish(&mut slot, &writer, &payload);
    board.chat_close(&lease).unwrap();
}

// One pending application write per test connection. A callback holds an
// identity for this exchange, never a reusable descriptor or caller's bytes.
struct Writer(Rc<()>);
struct Slot {
    pair: Pair,
    id: Rc<()>,
    terminal: Option<Event>,
}

#[derive(Clone, Copy)]
enum Event {
    Poll,
    Lost,
    Withdrawn,
}

impl Slot {
    fn start(mut pair: Pair, bytes: &[u8]) -> (Self, Writer) {
        pair.client.submit(1000, bytes).unwrap();
        let id = Rc::new(());
        (
            Self {
                pair,
                id: id.clone(),
                terminal: None,
            },
            Writer(id),
        )
    }

    fn step(
        &mut self,
        sweep: &mut Sweep,
        writer: &Writer,
        now: u64,
        readiness: Ready,
        event: Event,
    ) -> Option<Turn> {
        if !Rc::ptr_eq(&self.id, &writer.0) {
            return None;
        }
        // A second notification cannot run TLS this sweep, but revocation
        // must still win over every subsequent readiness notification.
        if !matches!(event, Event::Poll) {
            self.terminal.get_or_insert(event);
        }
        if !sweep.take_link() {
            return None;
        }
        let event = self.terminal.unwrap_or(Event::Poll);
        let client = &mut self.pair.client;
        let turn = client.turn(
            now,
            readiness,
            !matches!(event, Event::Withdrawn),
            matches!(event, Event::Lost),
            TURN_BYTES,
            31,
        );
        if turn == Turn::Advanced {
            Pair::transfer(client, &mut self.pair.server);
        }
        Some(turn)
    }
}

// The synthetic server runs independently of the owner's work counter.
fn finish(slot: &mut Slot, writer: &Writer, expected: &[u8]) {
    for now in 1011..1050 {
        let mut sweep = Sweep::default();
        if slot.pair.client.pending_len() != 0 {
            assert_eq!(
                slot.step(&mut sweep, writer, now, ready(), Event::Poll),
                Some(Turn::Advanced)
            );
        }
        let peer = &mut slot.pair.server;
        peer.turn(now, ready(), true, false, TURN_BYTES, TURN_BYTES);
        if !peer.received.is_empty() {
            assert_eq!(peer.received, expected);
            assert_eq!(slot.pair.client.metrics.application_written, expected.len());
            assert_eq!(slot.pair.client.pending_len(), 0);
            return;
        }
    }
    panic!("write did not complete");
}

#[test]
fn a_busy_sweep_must_not_forget_loss_or_withdrawal() {
    for event in [Event::Lost, Event::Withdrawn] {
        let (mut slot, writer) = Slot::start(authenticated(), &[b'x'; WRITE_LIMIT]);
        let mut sweep = Sweep::default();
        assert_eq!(
            slot.step(&mut sweep, &writer, 1001, ready(), Event::Poll),
            Some(Turn::Advanced)
        );
        let calls = slot.pair.client.metrics.calls;
        assert_eq!(slot.step(&mut sweep, &writer, 1002, ready(), event), None);
        assert_eq!(
            slot.step(&mut Sweep::default(), &writer, 1003, ready(), Event::Poll),
            Some(Turn::Closed)
        );
        assert_eq!(slot.pair.client.metrics.calls, calls);
        assert_eq!(slot.pair.client.metrics.application_written, 0);
    }
}

#[test]
fn partial_ciphertext_cannot_survive_loss_expiry_or_withdrawal() {
    for (event, now, reason) in [
        (Event::Lost, 1002, "cancelled"),
        (Event::Withdrawn, 1002, "invalidated"),
        (Event::Poll, 6000, "write deadline"),
    ] {
        let (mut old, stale) = Slot::start(authenticated(), &[b'o'; WRITE_LIMIT]);
        let mut full = Sweep::default();
        for _ in 0..16 {
            assert!(full.take_local());
        }
        let before = old.pair.client.metrics.calls;
        assert_eq!(
            old.step(&mut full, &stale, 1000, ready(), Event::Poll),
            None
        );
        assert_eq!(old.pair.client.metrics.calls, before);
        let partial = old.pair.client.metrics.partial_writes;
        assert_eq!(
            old.step(&mut Sweep::default(), &stale, 1001, ready(), Event::Poll),
            Some(Turn::Advanced)
        );
        assert!(old.pair.client.metrics.partial_writes > partial);
        if now == 6000 {
            assert_eq!(
                old.step(&mut Sweep::default(), &stale, 5999, ready(), Event::Poll),
                Some(Turn::Advanced)
            );
        }
        let calls = old.pair.client.metrics.calls;
        let flags = if now == 6000 {
            Ready::default()
        } else {
            ready()
        };
        assert_eq!(
            old.step(&mut Sweep::default(), &stale, now, flags, event),
            Some(Turn::Closed)
        );
        assert_eq!(
            old.step(&mut Sweep::default(), &stale, now + 1, ready(), Event::Poll),
            Some(Turn::Closed)
        );
        assert_eq!(old.pair.client.failure.as_deref(), Some(reason));
        assert_eq!(old.pair.client.metrics.calls, calls);
        assert_eq!(old.pair.client.metrics.application_written, 0);
        assert_eq!(*old.pair.client.pending, [0; WRITE_LIMIT]);
        old.pair
            .server
            .turn(now, ready(), true, false, TURN_BYTES, TURN_BYTES);
        assert!(old.pair.server.received.is_empty());
        drop(old);
        let (mut fresh, current) = Slot::start(authenticated(), b"fresh only");
        let calls = fresh.pair.client.metrics.calls;
        assert_eq!(
            fresh.step(&mut Sweep::default(), &stale, 1001, ready(), Event::Poll),
            None
        );
        assert_eq!(fresh.pair.client.metrics.calls, calls);
        finish(&mut fresh, &current, b"fresh only");
    }
}
