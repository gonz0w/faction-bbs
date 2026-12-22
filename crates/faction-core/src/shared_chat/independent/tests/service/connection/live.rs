//! Opt-in compatibility check. Keep raw setup replies only in memory.
use super::{
    Connection, Side,
    channel::*,
    transport::{Client, Message},
};

pub(super) fn invitation(batch: &[String]) -> Option<&'static str> {
    let mut proof = None;
    for line in batch {
        let m = Message::parse(line.as_bytes()).ok()?;
        if m.command == "INVITE" {
            if proof.is_some()
                || m.nick.as_deref() != Some(OWNER)
                || m.params != [SUBSCRIBER, CHANNEL]
            {
                return None;
            }
            proof = Some(match m.account.as_deref() {
                Some(OWNER) => "tagged",
                None => "absent",
                _ => return None,
            });
        }
    }
    proof
}

#[test]
#[ignore = "requires two disposable boards and verified loopback Ergo via --setup"]
fn service_setup() {
    let nick = std::env::var("FACTION_IRC_SIDE").unwrap();
    let side = match nick.as_str() {
        OWNER => Side::Owner,
        SUBSCRIBER => Side::Subscriber,
        _ => panic!("unconfigured board"),
    };
    let mut board = Connection::new(side);
    let socket = board.open();
    let mut client = Client::start(&nick, false, true).unwrap();
    user_modes(&client.next().unwrap(), &nick).unwrap();
    if side == Side::Owner {
        local_join(&mut client, OWNER, &[OWNER]).unwrap();
    }
    barrier(1).unwrap();
    if side == Side::Subscriber {
        denied_join(&mut client, false).unwrap();
    }
    barrier(2).unwrap();
    if side == Side::Owner {
        invite(&mut client).unwrap();
    } else {
        accept_invite(&mut client).unwrap();
    }
    client.send("MODE #shared").unwrap();
    channel_modes(&client.next().unwrap(), &nick).unwrap();
    creation_time(&client.next().unwrap(), &nick).unwrap();
    client.send("NAMES #shared").unwrap();
    roster(&mut client, &nick, &[OWNER, SUBSCRIBER], false).unwrap();
    barrier(3).unwrap();
    let batch = client.setup.take().unwrap();
    let tag = if side == Side::Owner {
        "owner"
    } else {
        invitation(&batch).unwrap()
    };
    // Require an actual server-prefixed registration proof and the precise
    // refusal, never count a failed login or incomplete exchange as evidence.
    assert!(batch.iter().any(|line| line.starts_with(":ergo.test 001 ")));
    assert_eq!(
        board.establish(socket, true, &batch),
        Err("unexpected server origin")
    );
    board.assert_retired();
    assert!(board.offer(socket).is_err());
    assert!(board.queue(socket, "no handoff").is_err());
    board.private_only();
    println!("\nSETUP517 prefix-differs invite={tag}");
}
