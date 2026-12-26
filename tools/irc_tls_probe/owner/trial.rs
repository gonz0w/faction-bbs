use super::super::super::terminal::LivePrompt;
use super::{
    dispatch::Driver,
    gate::Service,
    transport::{Message, Registration},
    *,
};
use std::{
    fs,
    path::Path,
    time::{Duration, Instant},
};

async fn barrier(d: &Driver<'_>, n: u8) {
    let ready = format!("ready-{n}");
    let go = format!("go-{n}");
    assert!(!Path::new(&go).exists());
    fs::File::create_new(&ready).unwrap();
    while !Path::new(&go).exists() {
        assert!(d.turn(false).await);
    }
    fs::remove_file(ready).unwrap();
    fs::remove_file(go).unwrap();
}

async fn next(d: &Driver<'_>, batch: &mut Vec<String>) -> Message {
    loop {
        assert!(batch.len() < 64);
        let raw = d.receive().await;
        let msg = Message::parse(&raw).unwrap();
        batch.push(String::from_utf8(raw).unwrap());
        if msg.command != "PING" {
            return msg;
        }
        assert!(msg.nick.is_none() && msg.params.len() == 1 && !msg.params[0].is_empty());
        d.send(&format!("PONG :{}", msg.params[0])).await;
    }
}

// The configured gate checks the complete ordered transcript, including the
// invitation, account tags, modes and exact roster before any shared action.
async fn setup(d: &Driver<'_>, nick: &str, base: u8) -> Vec<String> {
    d.connect().await;
    let auth = std::env::var("FACTION_IRC_AUTH").unwrap();
    transport::proof(nick, &auth);
    let until = Instant::now() + Duration::from_secs(8);
    d.send("CAP LS 302").await;
    d.send(&format!("NICK {nick}")).await;
    d.send(&format!("USER {nick} 0 * :Synthetic board")).await;
    let mut reg = Registration::new(nick);
    let mut batch = Vec::new();
    while !reg.ready() {
        let msg = next(d, &mut batch).await;
        assert!(Instant::now() < until);
        for action in reg.observe(&msg).unwrap() {
            if action == "AUTHENTICATE <payload>" {
                d.send(&format!("AUTHENTICATE {auth}")).await;
            } else {
                d.send(action).await;
            }
        }
    }
    user_modes(&next(d, &mut batch).await, nick).unwrap();
    if nick == OWNER {
        d.send("JOIN #shared").await;
        while next(d, &mut batch).await.command != "366" {}
    }
    barrier(d, base + 1).await;
    if nick == SUBSCRIBER {
        d.send("JOIN #shared").await;
        assert!(next(d, &mut batch).await.command == "473");
    }
    barrier(d, base + 2).await;
    if nick == OWNER {
        d.send("INVITE vaultbbs #shared").await;
        assert!(next(d, &mut batch).await.command == "341");
        joined(&next(d, &mut batch).await, SUBSCRIBER).unwrap();
    } else {
        assert!(next(d, &mut batch).await.command == "INVITE");
        d.send("JOIN #shared").await;
        while next(d, &mut batch).await.command != "366" {}
    }
    d.send("MODE #shared").await;
    channel_modes(&next(d, &mut batch).await, nick).unwrap();
    creation_time(&next(d, &mut batch).await, nick).unwrap();
    d.send("NAMES #shared").await;
    while next(d, &mut batch).await.command != "366" {}
    barrier(d, base + 3).await;
    batch
}

async fn control(d: &Driver<'_>, nick: &str, out: Outbound) {
    assert_eq!(out.channel(), CHANNEL);
    let cmd = format!("PRIVMSG #shared :{}", out.payload());
    assert!(allowed(&cmd, nick));
    d.send(&cmd).await;
}

async fn incoming(d: &Driver<'_>, board: &mut Connection, id: Socket) -> Option<Outbound> {
    let mut lines = Vec::new();
    let msg = next(d, &mut lines).await;
    assert!(msg.command == "PRIVMSG");
    board.incoming(id, lines.last().unwrap()).unwrap()
}

async fn command(
    d: &Driver<'_>,
    tty: &mut LivePrompt,
    board: &mut Connection,
    id: Socket,
) -> Option<WriteKey> {
    let input = d
        .checked_line(tty.file(), || {
            board
                .active(id)
                .is_ok_and(|node| node.ep.live_mut().is_ok())
        })
        .await;
    let Some(input) = input else {
        board.close(id);
        panic!("prompt retired before scripted command");
    };
    tty.line(board.active(id).unwrap(), input)
}

async fn text(d: &Driver<'_>, board: &mut Connection, id: Socket, key: &WriteKey, nick: &str) {
    // Recheck this exact writer and lease on every native continuation.
    let mut first = true;
    let mut armed = false;
    let mut progressed = false;
    loop {
        if !first {
            d.wait().await;
        }
        let result = board
            .write(id, key, |line| {
                if !first && !d.resume() {
                    return Err(std::io::ErrorKind::BrokenPipe.into());
                }
                let mut state = d.0.borrow_mut();
                if first {
                    let cmd = std::str::from_utf8(line.strip_suffix(b"\r\n").unwrap()).unwrap();
                    assert!(allowed(cmd, nick));
                    state.link.submit(line, true).unwrap();
                    first = false;
                }
                if state.link.writing() {
                    Err(std::io::ErrorKind::WouldBlock.into())
                } else {
                    Ok(line.len())
                }
            })
            .unwrap();
        if result == WriteProgress::Complete {
            break;
        }
        let mut state = d.0.borrow_mut();
        if !armed && state.link.stalled() {
            state.link.hold(true);
            state.owner.arm();
            armed = true;
        }
        if armed && !progressed && state.owner.progressed() {
            assert!(state.link.stalled());
            state.link.hold(false);
            progressed = true;
        }
    }
    assert!(progressed);
}

async fn round(
    d: &Driver<'_>,
    board: &mut Connection,
    nick: &str,
    base: u8,
    stale: Option<WriteKey>,
) -> WriteKey {
    let id = board.open();
    let batch = setup(d, nick, base).await;
    board
        .establish(id, d.0.borrow().link.authenticated(), &batch)
        .unwrap();
    drop(batch);
    fs::write("decision", "pass").unwrap();
    barrier(d, base + 4).await;
    fs::remove_file("decision").unwrap();
    if nick == OWNER {
        control(d, nick, board.offer(id).unwrap()).await;
        assert!(incoming(d, board, id).await.is_none());
    } else {
        control(d, nick, incoming(d, board, id).await.unwrap()).await;
    }
    assert!(board.queue(id, "no consent").is_err());
    let mut tty = LivePrompt::open();
    for _ in 0..2 {
        assert!(command(d, &mut tty, board, id).await.is_none());
    }
    control(d, nick, board.active(id).unwrap().control.take().unwrap()).await;
    assert!(board.queue(id, "peer not ready").is_err());
    assert!(incoming(d, board, id).await.is_none());
    if let Some(old) = stale {
        assert!(board.write(id, &old, |_| panic!("stale writer")).is_err());
    }
    barrier(d, base + 5).await;
    let key = command(d, &mut tty, board, id).await.unwrap();
    text(d, board, id, &key, nick).await;
    assert!(incoming(d, board, id).await.is_none());
    assert!(command(d, &mut tty, board, id).await.is_none());
    barrier(d, base + 6).await;
    let end = Instant::now() + Duration::from_millis(1050);
    while Instant::now() < end {
        assert!(d.turn(false).await);
    }
    let key = board.queue(id, "stale").unwrap();
    assert_eq!(
        board
            .write(id, &key, |_| Err(std::io::ErrorKind::WouldBlock.into()))
            .unwrap(),
        WriteProgress::Pending
    );
    if base == 0 {
        // Admit only the synthetic second line. Interrupt the record after
        // its first encrypted byte, before either writer can complete.
        board
            .write(id, &key, |line| {
                let raw = std::str::from_utf8(line).unwrap();
                let (head, _) = raw
                    .strip_suffix(" 2 raven stale\r\n")
                    .unwrap()
                    .rsplit_once(' ')
                    .unwrap();
                let body = if nick == OWNER {
                    "O 1 raven live owner"
                } else {
                    "S 1 raven live subscriber"
                };
                assert!(allowed(&format!("{head} {body}"), nick));
                assert!(raw.ends_with(if nick == OWNER {
                    " O 2 raven stale\r\n"
                } else {
                    " S 2 raven stale\r\n"
                }));
                d.0.borrow_mut().link.submit(line, true).unwrap();
                Err(std::io::ErrorKind::WouldBlock.into())
            })
            .unwrap();
        d.wait().await;
        board
            .write(id, &key, |_| {
                assert!(d.resume());
                assert!(d.0.borrow().link.stalled());
                Err(std::io::ErrorKind::WouldBlock.into())
            })
            .unwrap();
        // No native continuation without rechecking this exact key.
        // Keep the short write blocked while the controller synchronizes.
        d.0.borrow_mut().link.hold(true);
        barrier(d, 15).await;
        if nick == OWNER {
            board.withdraw(id).unwrap();
            d.0.borrow_mut().link.cancel();
        } else {
            d.0.borrow_mut().link.hold(false);
            d.0.borrow_mut().link.shutdown();
            assert!(!d.turn(true).await);
            board.close(id);
        }
        assert!(!d.0.borrow().link.writing());
        assert!(d.0.borrow_mut().link.submit(b"stale", false).is_err());
    } else {
        if nick == OWNER {
            // The controller releases this side only after the remote
            // prompt saw a real PONG and dispatched a local terminal line.
            while !Path::new("release-owner").exists() {
                assert!(d.turn(false).await);
            }
            fs::remove_file("release-owner").unwrap();
            control(d, nick, board.withdraw(id).unwrap()).await;
        } else {
            d.0.borrow_mut().owner.arm();
            d.0.borrow_mut().link.elapse(30000);
            let mut progressed = false;
            let mut signalled = false;
            let input = d
                .checked_line(tty.file(), || {
                    if !progressed {
                        progressed = d.0.borrow_mut().owner.progressed();
                    }
                    if progressed && d.probe_answered() && !signalled {
                        fs::File::create_new("waiting").unwrap();
                        signalled = true;
                    }
                    board
                        .write(id, &key, |_| Err(std::io::ErrorKind::WouldBlock.into()))
                        .is_ok()
                })
                .await;
            assert!(input.is_none() && signalled);
            let raw =
                d.0.borrow_mut()
                    .withdrawal
                    .take()
                    .expect("expected authenticated withdrawal");
            assert!(
                board
                    .incoming(id, std::str::from_utf8(&raw).unwrap())
                    .unwrap()
                    .is_none()
            );
        }
        // Both endpoints are retired before this controller-only rendezvous.
        d.0.borrow_mut().link.cancel();
        channel::barrier(16).unwrap();
    }
    board.assert_retired();
    assert!(board.write(id, &key, |_| panic!("late write")).is_err());
    board.private_only();
    key
}

#[test]
#[ignore = "isolated approved loopback only"]
fn terminal_board() {
    let nick = std::env::var("FACTION_IRC_SIDE").unwrap();
    let mut board = Connection::configured(
        match nick.as_str() {
            OWNER => Side::Owner,
            SUBSCRIBER => Side::Subscriber,
            _ => panic!("unknown board"),
        },
        Service::Ergo,
    );
    let mut owner = board.owner();
    // Inject the post-decrypt state only on a disposable pre-registration link.
    {
        let d = Driver::new(&mut owner);
        d.run(async {
            d.connect().await;
            d.0.borrow_mut().link.inject_coalesced();
            let mut lines = Vec::new();
            assert_eq!(next(&d, &mut lines).await.command, "NOTICE");
            assert_eq!(
                lines,
                ["PING :probe\r\n", ":ergo.test NOTICE * :following\r\n"]
            );
        });
    }
    // Both deadline controls use the real native turn with a quiet owner
    // sweep. No wall-clock sleep or service deadline adjustment.
    for partial in [true, false] {
        let d = Driver::new(&mut owner);
        d.run(async {
            d.connect().await;
            if partial {
                d.0.borrow_mut().link.partial_frame();
            } else {
                d.0.borrow_mut()
                    .link
                    .submit(b"CAP LS 302\r\n", true)
                    .unwrap();
                assert!(d.turn(true).await);
                assert!(d.0.borrow().link.stalled());
                d.0.borrow_mut().link.hold(true);
            }
            d.0.borrow_mut().link.elapse(5000);
            assert!(!d.turn(false).await);
            assert!(!d.0.borrow().link.authenticated());
            assert!(!d.0.borrow().link.writing());
        });
    }
    let mut stale = None;
    for base in [0, 7] {
        let d = Driver::new(&mut owner);
        d.run(async {
            stale = Some(round(&d, &mut board, &nick, base, stale.take()).await);
        });
        drop(d);
        channel::barrier(base + 7).unwrap();
    }
    println!("\nPASS524");
}
