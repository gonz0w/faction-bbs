//! Opt-in real service checks. The unit-test boundary keeps PeerFrame private.
use super::*;

#[test]
fn f1_accepts_only_the_complete_unmodified_service_origin() {
    let mut n = Node::new(Side::Subscriber);
    let offer = "PRIVMSG #shared :F1 OFFER 0123456789abcdef0123456789abcdef\r\n";
    for prefix in [
        ":blackbbs!u@host ",
        "@account=other :blackbbs!u@host ",
        "@account=blackbbs :other!u@host ",
        "@account=blackbbs;extra=x :blackbbs!u@host ",
    ] {
        assert!(service_frame(&n, format!("{prefix}{offer}").as_bytes()).is_err());
    }
    let raw = format!("@account=blackbbs :blackbbs!u@host {offer}");
    let accepted = service_frame(&n, raw.as_bytes()).unwrap();
    n.ep.accept(&mut n.board, &n.root, accepted).unwrap();
    assert!(n.queue("not consented").is_err());
    n.private_only();
}

#[test]
fn f1_writer_releases_one_delayed_line_and_stops_after_loss() {
    let (mut a, mut b) = connected();
    let mut command = Vec::new();
    delayed(&mut a, "live owner", |line| command.extend_from_slice(line));
    let raw = format!(
        "@account=blackbbs :blackbbs!u@host {}",
        std::str::from_utf8(&command).unwrap()
    );
    deliver(&mut b, raw.as_bytes(), "raven@blackout", "live owner");
    b.ep.disconnect();
    assert!(b.queue("no fallback").is_err());
    b.private_only();
}

#[test]
#[ignore = "requires verified loopback Ergo and the --f1 runner"]
fn board_adapter() {
    run();
}

#[path = "../../../../tests/verified_irc/channel.rs"]
mod channel;
#[path = "../../../../tests/verified_irc/transport.rs"]
mod transport;

use channel::*;
use transport::Client;

fn service_frame<'a>(node: &Node, raw: &'a [u8]) -> Result<PeerFrame<'a>> {
    incoming::checked(&node.ep, raw)
}

// Keep the parser's actual decision. Distinguish common shape mismatches by
// source location only, without printing server data or accepting a rewrite.
fn checked<'a>(node: &Node, raw: &'a [u8]) -> PeerFrame<'a> {
    let Ok(input) = service_frame(node, raw) else {
        if raw
            .split(|&b| b == b' ')
            .next()
            .unwrap_or_default()
            .contains(&b';')
        {
            panic!("additional tags");
        }
        if raw.windows(2).any(|pair| pair == b"!~") {
            panic!("tilde-prefixed user");
        }
        panic!("unsupported server frame");
    };
    input
}

fn control(client: &mut Client, outbound: Outbound) {
    assert_eq!(outbound.channel(), CHANNEL);
    client
        .send(&format!("PRIVMSG #shared :{}", outbound.payload()))
        .unwrap();
}

fn delayed(node: &mut Node, body: &str, write: impl FnOnce(&[u8])) {
    let key = node.queue(body).unwrap();
    assert!(node.queue("replacement draft").is_err());
    assert_eq!(
        node.attempt(&key, |_| Err(std::io::ErrorKind::WouldBlock.into()))
            .unwrap(),
        WriteProgress::Pending
    );
    node.private_only();
    assert_eq!(
        node.attempt(&key, |line| {
            assert!(line.len() <= 384 && line.ends_with(b"\r\n"));
            write(line);
            Ok(line.len())
        })
        .unwrap(),
        WriteProgress::Complete
    );
    assert!(node.attempt(&key, |_| panic!("replayed write")).is_err());
}

fn deliver(node: &mut Node, raw: &[u8], origin: &str, body: &str) {
    node.receive(checked(node, raw)).unwrap();
    let line = node.poll().unwrap();
    assert!(line.origin == origin && line.body == body && line.sequence == 1);
    assert!(node.receive(checked(node, raw)).is_err());
    assert!(node.poll().is_err());
    node.private_only();
}

fn run() {
    let name = std::env::var("FACTION_IRC_SIDE").unwrap();
    let side = match name.as_str() {
        OWNER => Side::Owner,
        SUBSCRIBER => Side::Subscriber,
        _ => panic!("unconfigured board"),
    };
    let owner = side == Side::Owner;
    let mut n = Node::new(side);
    n.private_only();
    assert!(n.queue("no invitation").is_err());
    let mut client = Client::connect(&name, true).unwrap();
    user_modes(&client.next().unwrap(), &name).unwrap();
    if owner {
        local_join(&mut client, OWNER, &[OWNER]).unwrap();
    }
    barrier(1).unwrap();
    if !owner {
        denied_join(&mut client, false).unwrap();
    }
    barrier(2).unwrap();
    if owner {
        invite(&mut client).unwrap();
    } else {
        accept_invite(&mut client).unwrap();
    }
    client.send("MODE #shared").unwrap();
    channel_modes(&client.next().unwrap(), &name).unwrap();
    creation_time(&client.next().unwrap(), &name).unwrap();
    client.send("NAMES #shared").unwrap();
    roster(&mut client, &name, &[OWNER, SUBSCRIBER], false).unwrap();
    barrier(3).unwrap();

    if owner {
        control(&mut client, n.ep.offer(&mut n.board, &n.root).unwrap());
        let (_, raw) = client.next_frame().unwrap();
        n.ep.accepted(checked(&n, &raw)).unwrap();
    } else {
        let (_, raw) = client.next_frame().unwrap();
        let offer = checked(&n, &raw);
        control(
            &mut client,
            n.ep.accept(&mut n.board, &n.root, offer).unwrap(),
        );
    }
    assert!(n.ep.preview(&mut n.board, &n.lease).is_err());
    n.grant(true);
    assert!(n.queue("no consent").is_err());
    control(&mut client, n.consent());
    assert!(n.queue("no remote readiness").is_err());
    let (_, raw) = client.next_frame().unwrap();
    n.ep.ready(checked(&n, &raw)).unwrap();
    barrier(4).unwrap();

    let (out, origin, expected) = if owner {
        ("live owner", "raven@vault", "live subscriber")
    } else {
        ("live subscriber", "raven@blackout", "live owner")
    };
    delayed(&mut n, out, |line| {
        let cmd = std::str::from_utf8(line.strip_suffix(b"\r\n").unwrap()).unwrap();
        client.send(cmd).unwrap();
    });
    let (_, raw) = client.next_frame().unwrap();
    deliver(&mut n, &raw, origin, expected);
    barrier(5).unwrap();
    if owner {
        control(&mut client, n.ep.withdraw(&mut n.board, &n.root).unwrap());
    } else {
        let (_, notice) = client.next_frame().unwrap();
        n.ep.withdrawn(checked(&n, &notice)).unwrap();
    }
    assert!(n.receive(checked(&n, &raw)).is_err());
    assert!(n.queue("lost authority").is_err());
    assert!(n.poll().is_err());
    n.private_only();
    barrier(6).unwrap();
}

// The #500 trial found that Ergo marks a non-Ident username with one
// leading tilde. Both spellings must keep the original account and nick.
#[test]
fn ergo_non_ident_marker_preserves_the_authenticated_origin() {
    let n = Node::new(Side::Subscriber);
    for user in ["user", "~user"] {
        let raw = format!(
            "@account=blackbbs :blackbbs!{user}@host PRIVMSG #shared :F1 OFFER 0123456789abcdef0123456789abcdef\r\n"
        );
        let message = transport::Message::parse(raw.as_bytes()).unwrap();
        assert_eq!(message.account.as_deref(), Some(OWNER));
        assert_eq!(message.nick.as_deref(), Some(OWNER));
        let input = service_frame(&n, raw.as_bytes()).unwrap();
        assert_eq!((input.account, input.nick), (OWNER, OWNER));
    }
}

mod connection;
