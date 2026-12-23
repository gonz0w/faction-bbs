use super::{gate::Service, *};

#[test]
fn configured_welcome() {
    for (side, nick) in [(Side::Owner, OWNER), (Side::Subscriber, SUBSCRIBER)] {
        let batch = fixture(nick, "ergo.test");
        assert_eq!(batch[5], format!(":ergo.test 001 {nick} :Welcome\r\n"));
        let mut board = Connection::configured(side, Service::Ergo);
        let id = board.open();
        board.establish(id, true, &batch).unwrap();
    }
}

#[test]
fn configured_origin_is_fixed_for_the_whole_socket() {
    for (side, nick) in [(Side::Owner, OWNER), (Side::Subscriber, SUBSCRIBER)] {
        let mut c = Connection::configured(side, Service::Ergo);
        let valid = fixture(nick, "ergo.test");
        let stale = c.open();
        let current = c.open();
        assert!(c.establish(stale, true, &valid).is_err());
        assert!(c.establish(current, false, &valid).is_err());
        let mut invalid = vec![
            setup(nick),
            fixture(nick, "ergo.test.other"),
            valid[..17].to_vec(),
        ];
        for prefix in [
            ":s ",
            "",
            ":ergo.test!u@h ",
            "@account=blackbbs :ergo.test ",
        ] {
            let mut mixed = valid.clone();
            mixed[5] = format!("{prefix}001 {nick} :Welcome\r\n");
            invalid.push(mixed);
        }
        let mut excessive = valid.clone();
        excessive.resize(65, ":ergo.test NOTICE * :wait\r\n".into());
        invalid.push(excessive);
        if nick == SUBSCRIBER {
            for tag in ["", "@account=other ", "@account=blackbbs;account=blackbbs "] {
                let mut bad = valid.clone();
                bad[10] = format!("{tag}:blackbbs!u@h INVITE vaultbbs #shared\r\n");
                invalid.push(bad);
            }
        }
        for batch in invalid {
            let id = c.open();
            assert!(c.establish(id, true, &batch).is_err());
            c.assert_retired();
            assert!(c.incoming(id, OFFER).is_err());
        }
        c.private_only();
    }
}

#[test]
fn configured_pair_retires_partial_writes_and_held_text() {
    let mut a = Connection::configured(Side::Owner, Service::Ergo);
    let mut b = Connection::configured(Side::Subscriber, Service::Ergo);
    for withdraw in [true, false] {
        let (x, y) = pair(&mut a, &mut b, "ergo.test");
        b.incoming(y, &send(&mut a, x, OWNER, "hello")).unwrap();
        assert_eq!(b.display(y).unwrap().body, "hello");
        a.incoming(x, &send(&mut b, y, SUBSCRIBER, "reply"))
            .unwrap();
        assert_eq!(a.display(x).unwrap().body, "reply");
        // Exercise interruption on a fresh pairing with its own send clock.
        let (x, y) = pair(&mut a, &mut b, "ergo.test");
        b.incoming(y, &send(&mut a, x, OWNER, "held")).unwrap();
        let key = b.queue(y, "pending").unwrap();
        assert_eq!(b.write(y, &key, |_| Ok(7)).unwrap(), WriteProgress::Pending);
        if withdraw {
            let notice = a.withdraw(x).unwrap();
            b.incoming(y, &control_line(OWNER, &notice)).unwrap();
            a.assert_retired();
        } else {
            assert!(b.incoming(y, ":blackbbs!u@h ACCOUNT *\r\n").is_err());
        }
        b.assert_retired();
        assert!(b.display(y).is_err());
        assert!(b.write(y, &key, |_| panic!("late write")).is_err());
        let (_, fresh) = pair(&mut a, &mut b, "ergo.test");
        assert!(
            b.write(fresh, &key, |_| panic!("stale continuation"))
                .is_err()
        );
        assert!(b.display(fresh).is_err());
        a.private_only();
        b.private_only();
    }
}

#[test]
fn bounded_setup_noise_never_replaces_proof() {
    for (side, nick, index) in [(Side::Owner, OWNER, 10), (Side::Subscriber, SUBSCRIBER, 12)] {
        let mut board = Connection::configured(side, Service::Ergo);
        let mut batch = fixture(nick, "ergo.test");
        batch.insert(
            index,
            format!(":ergo.test 331 {nick} #shared :No topic\r\n"),
        );
        batch.insert(index + 1, ":ergo.test PING :probe\r\n".into());
        let id = board.open();
        board.establish(id, true, &batch).unwrap();
        for extra in [
            ":ergo.test 331 other #shared :No topic",
            ":s PING :probe",
            ":ergo.test PING",
            ":ergo.test PING a b",
            ":member!u@h PING :probe",
        ] {
            let mut bad = batch.clone();
            bad.insert(index, format!("{extra}\r\n"));
            let id = board.open();
            assert!(board.establish(id, true, &bad).is_err());
        }
        for event in [
            format!(":ergo.test 331 {nick} #shared :No topic\r\n"),
            ":ergo.test PING :probe\r\n".into(),
        ] {
            let mut bad = batch.clone();
            bad.splice(index..index, std::iter::repeat_n(event, 65));
            let id = board.open();
            assert!(board.establish(id, true, &bad).is_err());
        }
        batch.remove(index + 2);
        let id = board.open();
        assert!(board.establish(id, true, &batch).is_err());
    }
}

#[test]
fn refusal_identifies_only_the_failing_event() {
    let mut b = Connection::configured(Side::Subscriber, Service::Ergo);
    let mut setup = fixture(SUBSCRIBER, "ergo.test");
    setup[10] = ":blackbbs!u@h INVITE vaultbbs #shared\r\n".into();
    let id = b.open();
    assert!(b.establish(id, true, &setup).is_err());
    assert_eq!(b.failure(), Some((11, "INVITE")));
    let id = b.open();
    assert!(b.failure().is_none());
    assert!(b.queue(id, "stale").is_err());
}
