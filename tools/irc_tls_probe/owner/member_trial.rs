use super::{
    channel::*,
    dispatch::Driver,
    transport::{Message, Registration},
    *,
};
use faction_core::shared_chat::independent::owner554::Socket;
use std::path::Path;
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
    let command = format!("PRIVMSG #shared :{}", out.payload());
    assert!(allowed(&command, nick));
    d.send(&command).await;
}
async fn incoming(d: &Driver<'_>, id: Socket) -> Option<Outbound> {
    let mut lines = Vec::new();
    let msg = next(d, &mut lines).await;
    assert_eq!(msg.command, "PRIVMSG");
    d.0.borrow_mut().owner.incoming(id, lines.last().unwrap())
}
async fn command(d: &Driver<'_>, id: Socket, check: bool) -> Option<WriteKey> {
    loop {
        if check && !d.member_current(id) {
            return None;
        }
        if !d.turn(false).await {
            d.0.borrow().owner.retired();
        }
        if let Some(command) = d.0.borrow_mut().owner.take_command() {
            return command;
        }
    }
}
async fn text(d: &Driver<'_>, id: Socket, key: &WriteKey, nick: &str) {
    let mut first = true;
    let mut armed = false;
    let mut progressed = false;
    loop {
        if !first {
            d.wait().await;
            assert!(d.resume());
        }
        let result = {
            let mut state = d.0.borrow_mut();
            let super::dispatch::Dispatch { owner, link, .. } = &mut *state;
            owner
                .write(id, key, |line| {
                    if first {
                        let raw = std::str::from_utf8(line.strip_suffix(b"\r\n").unwrap()).unwrap();
                        assert!(allowed(raw, nick));
                        link.submit(line, true).unwrap();
                        first = false;
                    }
                    if link.writing() {
                        Err(std::io::ErrorKind::WouldBlock.into())
                    } else {
                        Ok(line.len())
                    }
                })
                .unwrap()
        };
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
async fn round(d: &Driver<'_>, nick: &str, base: u8, stale: Option<WriteKey>) -> WriteKey {
    let id = d.0.borrow_mut().owner.open();
    let batch = setup(d, nick, base).await;
    let verified = d.0.borrow().link.authenticated();
    d.0.borrow_mut().owner.establish(id, verified, &batch);
    fs::write("decision", "pass").unwrap();
    barrier(d, base + 4).await;
    fs::remove_file("decision").unwrap();
    if nick == OWNER {
        let out = d.0.borrow_mut().owner.offer(id);
        control(d, nick, out).await;
        assert!(incoming(d, id).await.is_none());
    } else {
        let out = incoming(d, id).await.unwrap();
        control(d, nick, out).await;
    }
    assert!(d.0.borrow_mut().owner.queue(id, "no consent").is_err());
    fs::File::create_new("paired-ready").unwrap();
    for _ in 0..5 {
        assert!(command(d, id, false).await.is_none());
    }
    let ready = d.0.borrow_mut().owner.control();
    control(d, nick, ready).await;
    assert!(d.0.borrow_mut().owner.queue(id, "peer not ready").is_err());
    assert!(incoming(d, id).await.is_none());
    if let Some(old) = stale {
        assert!(
            d.0.borrow_mut()
                .owner
                .write(id, &old, |_| panic!("stale writer"))
                .is_err()
        );
    }
    barrier(d, base + 5).await;
    assert!(command(d, id, true).await.is_none());
    let key = command(d, id, true).await.unwrap();
    text(d, id, &key, nick).await;
    assert!(incoming(d, id).await.is_none());
    fs::File::create_new("display-ready").unwrap();
    assert!(command(d, id, true).await.is_none());
    barrier(d, base + 6).await;
    let end = Instant::now() + Duration::from_millis(1050);
    while Instant::now() < end {
        assert!(d.turn(false).await);
    }
    let key = d.0.borrow_mut().owner.queue(id, "stale").unwrap();
    if base == 0 {
        if nick == OWNER {
            d.0.borrow_mut().link.shutdown();
        }
        let lost_by = Instant::now() + Duration::from_secs(3);
        while d.turn(false).await {
            assert!(Instant::now() < lost_by);
        }
        // A native failure must retire the live member gate immediately,
        // before any /local input or queued continuation can be processed.
        d.0.borrow().owner.retired();
        assert!(
            d.0.borrow_mut()
                .owner
                .write(id, &key, |_| panic!("loss continuation"))
                .is_err()
        );
        fs::File::create_new("return-ready").unwrap();
        assert!(command(d, id, false).await.is_none());
        d.0.borrow().owner.retired();
        assert!(
            d.0.borrow_mut()
                .owner
                .write(id, &key, |_| panic!("local-return write"))
                .is_err()
        );
        while !Path::new("local-returned").exists() {
            // The other member may finish /local first and close the link.
            // The real service still processes this Client's local input.
            let _ = d.turn(false).await;
        }
        fs::remove_file("local-returned").unwrap();
        d.0.borrow_mut().owner.assert_local_return();
    } else if nick == OWNER {
        while !Path::new("release-owner").exists() {
            assert!(d.turn(false).await);
        }
        fs::remove_file("release-owner").unwrap();
        let out = d.0.borrow_mut().owner.withdraw(id);
        control(d, nick, out).await;
    } else {
        d.0.borrow_mut().owner.arm();
        d.0.borrow_mut().link.elapse(30000);
        let mut progressed = false;
        let mut signalled = false;
        loop {
            if !progressed {
                progressed = d.0.borrow_mut().owner.progressed();
            }
            if progressed && d.probe_answered() && !signalled {
                fs::File::create_new("waiting").unwrap();
                signalled = true;
            }
            if !d.turn(false).await {
                break;
            }
            assert!(d.member_current(id));
        }
        assert!(progressed && d.probe_answered());
        d.0.borrow().owner.checked_withdrawal();
    }
    d.0.borrow_mut().owner.retired();
    assert!(
        d.0.borrow_mut()
            .owner
            .write(id, &key, |_| panic!("late write"))
            .is_err()
    );
    d.0.borrow_mut().owner.private_only();
    d.0.borrow_mut().link.cancel();
    if base != 0 {
        channel::barrier(16).unwrap();
    }
    key
}

// Use the same configured allowlist as the earlier native client.
// OWNER_ALLOWLIST

#[test]
#[ignore = "isolated approved loopback only"]
fn terminal_board() {
    let nick = std::env::var("FACTION_IRC_SIDE").unwrap();
    let mut owner = Owner::new();
    let mut stale = None;
    for base in [0, 7] {
        let d = Driver::new(&mut owner);
        d.run(async {
            stale = Some(round(&d, &nick, base, stale.take()).await);
        });
        drop(d);
        channel::barrier(base + 7).unwrap();
    }
    println!("\nPASS524");
}
