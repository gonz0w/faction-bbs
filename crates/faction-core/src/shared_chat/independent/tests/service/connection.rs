//! Synthetic events only. No test credentials, service or socket.
use super::{channel::*, *};

mod gate;
use gate::Connection;

fn setup(nick: &str) -> Vec<String> {
    fixture(nick, "s")
}

fn fixture(nick: &str, server: &str) -> Vec<String> {
    let mut lines = vec![
        format!(":{server} CAP * LS :sasl=PLAIN account-tag extended-join"),
        format!(":{server} CAP {nick} ACK :sasl account-tag extended-join"),
        "AUTHENTICATE +".into(),
        format!(":{server} 900 * * {nick} :Logged in"),
        format!(":{server} 903 * :Success"),
        format!(":{server} 001 {nick} :Welcome"),
        format!(":{server} 005 {nick} CASEMAPPING=ascii :supported"),
        format!(":{server} 376 {nick} :Done"),
        format!(":{server} 221 {nick} +Zi"),
    ];
    for line in if nick == OWNER {
        [
            "@account=blackbbs :blackbbs!u@h JOIN #shared blackbbs :BBS".into(),
            format!(":{server} 353 blackbbs @ #shared :@blackbbs"),
            format!(":{server} 366 blackbbs #shared :End"),
            format!(":{server} 341 blackbbs vaultbbs #shared"),
            "@account=vaultbbs :vaultbbs!u@h JOIN #shared vaultbbs :BBS".into(),
        ]
    } else {
        [
            format!(":{server} 473 vaultbbs #shared :Invite only"),
            "@account=blackbbs :blackbbs!u@h INVITE vaultbbs #shared".into(),
            "@account=vaultbbs :vaultbbs!u@h JOIN #shared vaultbbs :BBS".into(),
            format!(":{server} 353 vaultbbs @ #shared :@blackbbs vaultbbs"),
            format!(":{server} 366 vaultbbs #shared :End"),
        ]
    } {
        lines.push(line);
    }
    lines.extend([
        format!(":{server} 324 {nick} #shared +Cinst"),
        format!(":{server} 329 {nick} #shared 1000"),
        format!(":{server} 353 {nick} @ #shared :@blackbbs vaultbbs"),
        format!(":{server} 366 {nick} #shared :End"),
    ]);
    lines.into_iter().map(|s| format!("{s}\r\n")).collect()
}

const OFFER: &str = "@account=blackbbs :blackbbs!u@h PRIVMSG #shared :F1 OFFER 0123456789abcdef0123456789abcdef\r\n";

#[test]
fn a_valid_line_cannot_supply_its_own_service_authority() {
    let mut b = Connection::new(Side::Subscriber);
    let id = b.open();
    assert!(b.incoming(id, OFFER).is_err());
    assert!(b.establish(id, true, &setup(SUBSCRIBER)).is_err());
    let id = b.open();
    assert!(b.establish(id, false, &setup(SUBSCRIBER)).is_err());
    assert!(b.incoming(id, OFFER).is_err());
    let id = b.open();
    b.establish(id, true, &setup(SUBSCRIBER)).unwrap();
    assert!(b.incoming(id, OFFER).unwrap().is_some());
    assert!(b.queue(id, "no consent").is_err());
    b.private_only();
}

#[test]
fn incomplete_or_changed_proofs_never_establish_a_connection() {
    for (side, nick) in [(Side::Owner, OWNER), (Side::Subscriber, SUBSCRIBER)] {
        let mut c = Connection::new(side);
        let valid = setup(nick);
        for index in 0..valid.len() {
            let mut missing = valid.clone();
            missing.remove(index);
            let id = c.open();
            assert!(c.establish(id, true, &missing).is_err(), "omission {index}");
            assert!(c.offer(id).is_err());
            assert!(c.incoming(id, OFFER).is_err());
        }
        for (index, old, new) in [
            (0, "sasl=PLAIN", "sasl=EXTERNAL"),
            (1, "account-tag", "other"),
            (3, nick, "other"),
            (5, nick, "other"),
            (6, "ascii", "rfc1459"),
            (8, "+Zi", "+i"),
            (14, "+Cinst", "+inst"),
            (16, "vaultbbs\r", "vaultbbs guest\r"),
            (16, "@blackbbs vaultbbs", "@blackbbs blackbbs"),
        ] {
            let mut changed = valid.clone();
            changed[index] = changed[index].replace(old, new);
            assert_ne!(changed, valid);
            let id = c.open();
            assert!(c.establish(id, true, &changed).is_err(), "change {index}");
        }
        let mut changed = valid.clone();
        changed.swap(3, 4);
        let id = c.open();
        assert!(c.establish(id, true, &changed).is_err());
        for changed in [
            ":s 341 blackbbs wrong #shared\r\n",
            "@account=other :blackbbs!u@h INVITE vaultbbs #shared\r\n",
        ] {
            let mut replies = valid.clone();
            replies[if nick == OWNER { 12 } else { 10 }] = changed.into();
            let id = c.open();
            assert!(c.establish(id, true, &replies).is_err());
        }
        let mut excessive = valid.clone();
        for _ in 0..65 {
            excessive.insert(0, ":s NOTICE * :wait\r\n".into());
        }
        let id = c.open();
        assert!(c.establish(id, true, &excessive).is_err());
        c.private_only();
    }
}

use gate::Socket;
use wire::{control_line, server_line};

fn establish(c: &mut Connection, nick: &str, server: &str) -> Socket {
    let id = c.open();
    assert!(c.queue(id, "not registered").is_err());
    c.establish(id, true, &fixture(nick, server)).unwrap();
    assert!(c.queue(id, "no fresh pairing").is_err());
    id
}

fn exchange(a: &mut Connection, b: &mut Connection) -> (Socket, Socket) {
    pair(a, b, "s")
}

fn pair(a: &mut Connection, b: &mut Connection, server: &str) -> (Socket, Socket) {
    let x = establish(a, OWNER, server);
    let y = establish(b, SUBSCRIBER, server);
    let offer = a.offer(x).unwrap();
    let accept = b
        .incoming(y, &control_line(OWNER, &offer))
        .unwrap()
        .unwrap();
    a.incoming(x, &control_line(SUBSCRIBER, &accept)).unwrap();
    assert!(a.queue(x, "no fresh consent").is_err());
    assert!(b.queue(y, "no fresh consent").is_err());
    let ready = a.consent(x).unwrap();
    b.incoming(y, &control_line(OWNER, &ready)).unwrap();
    assert!(a.queue(x, "not both ready").is_err());
    let ready = b.consent(y).unwrap();
    a.incoming(x, &control_line(SUBSCRIBER, &ready)).unwrap();
    (x, y)
}

fn send(c: &mut Connection, id: Socket, account: &str, body: &str) -> String {
    let key = c.queue(id, body).unwrap();
    assert_eq!(
        c.write(id, &key, |_| Err(std::io::ErrorKind::WouldBlock.into()))
            .unwrap(),
        WriteProgress::Pending
    );
    let mut command = String::new();
    assert_eq!(
        c.write(id, &key, |bytes| {
            command.push_str(std::str::from_utf8(bytes).unwrap());
            Ok(bytes.len())
        })
        .unwrap(),
        WriteProgress::Complete
    );
    assert!(!command.contains("private only"));
    server_line(account, &command)
}

#[test]
fn both_directions_use_the_current_service_and_member_authority() {
    let mut a = Connection::new(Side::Owner);
    let mut b = Connection::new(Side::Subscriber);
    let (x, y) = exchange(&mut a, &mut b);
    let first = send(&mut a, x, OWNER, "hello");
    assert!(b.incoming(x, &first).is_err());
    b.incoming(y, &first).unwrap();
    let line = b.display(y).unwrap();
    assert_eq!(
        (line.origin.as_str(), line.body.as_str()),
        ("raven@blackout", "hello")
    );
    let reply = send(&mut b, y, SUBSCRIBER, "reply");
    a.incoming(x, &reply).unwrap();
    let line = a.display(x).unwrap();
    assert_eq!(
        (line.origin.as_str(), line.body.as_str()),
        ("raven@vault", "reply")
    );
    assert!(b.incoming(y, &first).is_err());
    assert!(b.display(y).is_err());
    a.private_only();
    b.private_only();
}

#[test]
fn service_loss_destroys_held_input_and_partial_output_before_reconnect() {
    let mut a = Connection::new(Side::Owner);
    let mut b = Connection::new(Side::Subscriber);
    for loss in [
        ":s CAP vaultbbs DEL :account-tag\r\n",
        ":blackbbs!u@h ACCOUNT *\r\n",
        ":blackbbs!u@h NICK other\r\n",
        ":guest!u@h JOIN #shared guest :Guest\r\n",
        ":blackbbs!u@h PART #shared\r\n",
        ":s MODE #shared -i\r\n",
        "@account=other :blackbbs!u@h PRIVMSG #shared :hello\r\n",
        "EOF",
    ] {
        let (x, y) = exchange(&mut a, &mut b);
        let held = send(&mut a, x, OWNER, "held");
        b.incoming(y, &held).unwrap();
        let partial = b.queue(y, "pending").unwrap();
        assert_eq!(
            b.write(y, &partial, |_| Ok(7)).unwrap(),
            WriteProgress::Pending
        );
        if loss == "EOF" {
            b.close(y);
        } else {
            assert!(b.incoming(y, loss).is_err());
        }
        assert!(b.display(y).is_err());
        assert!(b.write(y, &partial, |_| panic!("late write")).is_err());
        b.assert_retired();
        let (next, fresh) = exchange(&mut a, &mut b);
        assert!(b.incoming(y, &held).is_err());
        b.close(y);
        assert!(b.display(fresh).is_err());
        assert!(
            b.write(fresh, &partial, |_| panic!("stale continuation"))
                .is_err()
        );
        let new = send(&mut a, next, OWNER, "fresh");
        b.incoming(fresh, &new).unwrap();
        assert_eq!(b.display(fresh).unwrap().body, "fresh");
        assert!(b.incoming(fresh, &held).is_err());
        a.private_only();
        b.private_only();
    }
}

#[test]
fn failed_transport_write_requires_new_connection_proofs() {
    let mut a = Connection::new(Side::Owner);
    let mut b = Connection::new(Side::Subscriber);
    let (x, y) = exchange(&mut a, &mut b);
    a.incoming(x, &send(&mut b, y, SUBSCRIBER, "held")).unwrap();
    let key = a.queue(x, "line").unwrap();
    assert!(
        a.write(x, &key, |_| Err(std::io::ErrorKind::BrokenPipe.into()))
            .is_err()
    );
    assert!(a.offer(x).is_err(), "reused broken transport");
    a.assert_retired();
    assert!(a.display(x).is_err());
    assert!(a.write(x, &key, |_| panic!("late write")).is_err());
    a.private_only();
    b.private_only();
}

#[test]
fn setup_preserves_server_origin_and_invite_tag() {
    let mut batch = setup(SUBSCRIBER);
    let mut b = Connection::new(Side::Subscriber);
    let id = b.open();
    batch[0] = batch[0].replacen(":s ", ":ergo.test ", 1);
    assert_eq!(
        b.establish(id, true, &batch),
        Err("unexpected server origin")
    );
    assert_eq!(live::invitation(&batch), Some("tagged"));
    batch[10] = batch[10].replace("@account=blackbbs ", "");
    assert_eq!(live::invitation(&batch), Some("absent"));
    batch.remove(10);
    assert_eq!(live::invitation(&batch), None);
}
mod live;

mod configured;
mod trial;
