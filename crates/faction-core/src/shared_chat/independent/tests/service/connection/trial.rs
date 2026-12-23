//! Opt-in only. One verified stream and one PTY per process.
use super::super::super::terminal::LivePrompt;
use super::{gate::Service, *};
use std::{fs, path::Path, time::Duration};

fn setup_stream(name: &str, owner: bool, base: u8) -> Client {
    let mut client = Client::start(name, true, true).unwrap();
    user_modes(&client.next().unwrap(), name).unwrap();
    if owner {
        local_join(&mut client, OWNER, &[OWNER]).unwrap();
    }
    barrier(base + 1).unwrap();
    if !owner {
        denied_join(&mut client, false).unwrap();
    }
    barrier(base + 2).unwrap();
    if owner {
        invite(&mut client).unwrap()
    } else {
        accept_invite(&mut client).unwrap()
    }
    client.send("MODE #shared").unwrap();
    channel_modes(&client.next().unwrap(), name).unwrap();
    creation_time(&client.next().unwrap(), name).unwrap();
    client.send("NAMES #shared").unwrap();
    roster(&mut client, name, &[OWNER, SUBSCRIBER], false).unwrap();
    barrier(base + 3).unwrap();
    client
}

fn incoming(board: &mut Connection, id: Socket, client: &mut Client) -> Option<Outbound> {
    let (_, raw) = client.next_frame().unwrap();
    board
        .incoming(id, std::str::from_utf8(&raw).unwrap())
        .unwrap()
}

fn pending(board: &mut Connection, id: Socket, key: &WriteKey) {
    assert_eq!(
        board
            .write(id, key, |_| Err(std::io::ErrorKind::WouldBlock.into()))
            .unwrap(),
        WriteProgress::Pending
    );
}

#[test]
#[ignore = "requires isolated Ergo and two PTYs via --terminal"]
fn terminal_board() {
    let name = std::env::var("FACTION_IRC_SIDE").unwrap();
    let side = match name.as_str() {
        OWNER => Side::Owner,
        SUBSCRIBER => Side::Subscriber,
        _ => panic!("invalid board"),
    };
    let owner = side == Side::Owner;
    let mut board = Connection::configured(side, Service::Ergo);
    let mut stale = None;
    for base in [0, 7] {
        let id = board.open();
        let mut client = setup_stream(&name, owner, base);
        let batch = client.setup.take().unwrap();
        let accepted = board.establish(id, true, &batch).is_ok();
        drop(batch);
        fs::write("decision", if accepted { "pass" } else { "refuse" }).unwrap();
        barrier(base + 4).unwrap();
        fs::remove_file("decision").unwrap();
        if Path::new("abort").exists() {
            fs::remove_file("abort").unwrap();
            if accepted {
                board.close(id);
                println!("\nPEER524");
            } else {
                let (index, kind) = board.failure().unwrap();
                println!("\nREFUSE524 event={index} kind={kind}");
            }
            board.assert_retired();
            assert!(board.offer(id).is_err());
            board.private_only();
            return;
        }
        assert!(accepted);
        if owner {
            control(&mut client, board.offer(id).unwrap());
            assert!(incoming(&mut board, id, &mut client).is_none());
        } else {
            let accept = incoming(&mut board, id, &mut client).unwrap();
            control(&mut client, accept);
        }
        assert!(board.queue(id, "no fresh consent").is_err());
        let mut tty = LivePrompt::open();
        for _ in 0..2 {
            assert!(tty.step(board.active(id).unwrap()).is_none());
        }
        control(
            &mut client,
            board.active(id).unwrap().control.take().unwrap(),
        );
        assert!(board.queue(id, "peer not ready").is_err());
        assert!(incoming(&mut board, id, &mut client).is_none());
        if let Some(previous) = stale.take() {
            assert!(
                board
                    .write(id, &previous, |_| panic!("stale continuation"))
                    .is_err()
            );
        }
        barrier(base + 5).unwrap();
        let key = tty.step(board.active(id).unwrap()).unwrap();
        pending(&mut board, id, &key);
        board.private_only();
        assert_eq!(
            board
                .write(id, &key, |line| {
                    let command = std::str::from_utf8(line.strip_suffix(b"\r\n").unwrap()).unwrap();
                    client.send(command).unwrap();
                    Ok(line.len())
                })
                .unwrap(),
            WriteProgress::Complete
        );
        assert!(incoming(&mut board, id, &mut client).is_none());
        assert!(tty.step(board.active(id).unwrap()).is_none());
        barrier(base + 6).unwrap();
        // Respect the existing one-second send limit before staging a late write.
        std::thread::sleep(Duration::from_millis(1050));
        let key = board.queue(id, "stale").unwrap();
        pending(&mut board, id, &key);
        if owner {
            control(&mut client, board.withdraw(id).unwrap());
        } else {
            assert!(incoming(&mut board, id, &mut client).is_none());
        }
        // The writer has only flushed its helper pipe. Wait for peer receipt.
        barrier(if base == 0 { 15 } else { 16 }).unwrap();
        drop(client);
        board.assert_retired();
        assert!(board.write(id, &key, |_| panic!("late write")).is_err());
        stale = Some(key);
        board.private_only();
        barrier(base + 7).unwrap();
    }
    println!("\nPASS524");
}
