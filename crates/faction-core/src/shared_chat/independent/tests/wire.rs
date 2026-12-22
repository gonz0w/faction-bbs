use super::*;

// Synthetic server assertions only: TLS, registration and two-board roster are assumed.
pub(super) fn server_line(account: &str, command: &str) -> String {
    format!("@account={account} :{account}!u@host {command}")
}
pub(super) fn checked<'a>(node: &Node, line: &'a str) -> Result<PeerFrame<'a>> {
    super::incoming::checked(&node.ep, line.as_bytes())
}
pub(super) fn control_line(account: &str, msg: &Outbound) -> String {
    server_line(
        account,
        &format!("PRIVMSG {} :{}\r\n", msg.channel(), msg.payload()),
    )
}
pub(super) fn wire_pair(a: &mut Node, b: &mut Node) {
    let offer = a.ep.offer(&mut a.board, &a.root).unwrap();
    let line = control_line("blackbbs", &offer);
    let input = checked(b, &line).unwrap();
    let accept = b.ep.accept(&mut b.board, &b.root, input).unwrap();
    let line = control_line("vaultbbs", &accept);
    a.ep.accepted(checked(a, &line).unwrap()).unwrap();
}
fn wire_join(a: &mut Node, b: &mut Node) {
    let line = control_line("blackbbs", &a.consent());
    b.ep.ready(checked(b, &line).unwrap()).unwrap();
    assert!(b.send("peer has not confirmed").is_err());
    let line = control_line("vaultbbs", &b.consent());
    a.ep.ready(checked(a, &line).unwrap()).unwrap();
}
fn wire_connected() -> (Node, Node) {
    let mut a = Node::new(Side::Owner);
    let mut b = Node::new(Side::Subscriber);
    wire_pair(&mut a, &mut b);
    assert!(a.ep.preview(&mut a.board, &a.lease).is_err());
    assert!(b.ep.preview(&mut b.board, &b.lease).is_err());
    a.grant(true);
    b.grant(true);
    wire_join(&mut a, &mut b);
    (a, b)
}
fn delayed_server_line(node: &mut Node, account: &str, body: &str) -> String {
    let key = node.queue(body).unwrap();
    assert!(node.queue("replacement draft").is_err());
    let mut command = Vec::new();
    assert_eq!(
        node.attempt(&key, |bytes| {
            command.extend_from_slice(&bytes[..7]);
            Ok(7)
        })
        .unwrap(),
        WriteProgress::Pending
    );
    assert_eq!(
        node.attempt(&key, |_| Err(std::io::ErrorKind::WouldBlock.into()))
            .unwrap(),
        WriteProgress::Pending
    );
    assert_eq!(
        node.attempt(&key, |bytes| {
            command.extend_from_slice(bytes);
            Ok(bytes.len())
        })
        .unwrap(),
        WriteProgress::Complete
    );
    assert!(node.attempt(&key, |_| panic!("replayed")).is_err());
    let command = String::from_utf8(command).unwrap();
    assert!(!command.contains("private only"));
    assert!(!command.contains("replacement draft"));
    server_line(account, &command)
}
#[test]
fn incoming_controls_delayed_text_both_directions_and_private_isolation() {
    let (mut a, mut b) = wire_connected();
    let line = delayed_server_line(&mut a, "blackbbs", "hello λ");
    b.receive(checked(&b, &line).unwrap()).unwrap();
    let received = b.poll().unwrap();
    assert_eq!(
        (
            received.origin.as_str(),
            received.body.as_str(),
            received.sequence
        ),
        ("raven@blackout", "hello λ", 1)
    );
    let line = delayed_server_line(&mut b, "vaultbbs", "reply");
    a.receive(checked(&a, &line).unwrap()).unwrap();
    let received = a.poll().unwrap();
    assert_eq!(
        (
            received.origin.as_str(),
            received.body.as_str(),
            received.sequence
        ),
        ("raven@vault", "reply", 1)
    );
    a.private_only();
    b.private_only();
}
#[test]
fn incoming_withdraw_discards_held_text_and_partial_output_in_both_directions() {
    for owner_withdraws in [true, false] {
        let (mut a, mut b) = wire_connected();
        let (source, target, account) = if owner_withdraws {
            (&mut a, &mut b, "blackbbs")
        } else {
            (&mut b, &mut a, "vaultbbs")
        };
        let line = delayed_server_line(source, account, "held input");
        target.receive(checked(target, &line).unwrap()).unwrap();
        let key = target.queue("pending output").unwrap();
        target.attempt(&key, |_| Ok(1)).unwrap();
        let notice = source.ep.withdraw(&mut source.board, &source.root).unwrap();
        let line = control_line(account, &notice);
        target
            .ep
            .withdrawn(checked(target, &line).unwrap())
            .unwrap();
        assert!(matches!(target.ep.link, Link::Off));
        assert!(target.poll().is_err());
        assert!(
            target
                .attempt(&key, |_| panic!("withdrawn output"))
                .is_err()
        );
        source.private_only();
        target.private_only();
        a.ep.disconnect();
        b.ep.disconnect();
        wire_pair(&mut a, &mut b);
        wire_join(&mut a, &mut b);
        assert!(a.poll().is_err());
        assert!(b.poll().is_err());
    }
}
#[test]
fn incoming_identity_framing_and_payload_rejections_preserve_authority_and_sequence() {
    let (mut a, mut b) = wire_connected();
    let good = control_line("blackbbs", &a.send("diagnostic-marker").unwrap());
    let mut bad = vec![
        good.replace("account=blackbbs", "account=vaultbbs"),
        good.replace("account=blackbbs", "+account=blackbbs"),
        good.replace("account=blackbbs", "account=blackbbs;account=blackbbs"),
        good.replace("account=blackbbs", "account=blackbbs;other=value"),
        good.replace("account=blackbbs", "account=black\\bbs"),
        good.replace("account=blackbbs", "account=*"),
        good.replace("account=blackbbs", "account="),
        good.replace(":blackbbs!", ":vaultbbs!"),
        good.replace(":blackbbs!", ":Blackbbs!"),
        good.replace("#shared", "#Shared"),
        good.replace("#shared", "#other"),
        good.replace("#shared", "#shared,#other"),
        good.replace("PRIVMSG", "NOTICE"),
        good.replace("PRIVMSG", "privmsg"),
        good.replace("PRIVMSG ", "PRIVMSG  "),
        good.replace("!u@host", ""),
        good.replace("!u@host", "!@host"),
        good.replace("!u@host", "!u@"),
        good.replace("!u@host", "!u@host@extra"),
        good.replace(" O 1 ", " S 1 "),
        good.replace(" O 1 ", " O 01 "),
        good.replace(" O 1 ", " O 0 "),
        good.replace(" O 1 ", " O 18446744073709551616 "),
        good.replace(" raven ", " Raven "),
        good.replace(" diagnostic-marker", " /quit"),
        good.replace(" diagnostic-marker", " [file:12]"),
        good.replace(" diagnostic-marker", " "),
        good.trim_end().to_owned(),
        good.replace("\r\n", "\n"),
        format!("{good}{good}"),
        format!("{good}trailing"),
        format!(" {good}"),
        good.strip_prefix("@account=blackbbs ").unwrap().to_owned(),
    ];
    for control in ['\0', '\r', '\n', '\t', '\u{1b}', '\u{7f}', '\u{85}'] {
        bad.push(good.replace("diagnostic-marker", &format!("va{control}lid")));
    }
    for (case, line) in bad.into_iter().enumerate() {
        let err = match checked(&b, &line) {
            Ok(_) => panic!("accepted malformed synthetic case {case}"),
            Err(err) => err,
        };
        let diagnostic = format!("{err:?}");
        assert!(!diagnostic.contains("diagnostic-marker"));
        assert!(!diagnostic.contains("blackbbs"));
        let live = b.ep.live_mut().unwrap();
        assert_eq!(live.received, 0);
        assert!(live.pending.is_none());
        assert!(live.ready);
    }
    let mut invalid_utf8 = good.as_bytes().to_vec();
    invalid_utf8[good.find("diagnostic-marker").unwrap()] = 0xff;
    assert!(super::incoming::checked(&b.ep, &invalid_utf8).is_err());
    b.receive(checked(&b, &good).unwrap()).unwrap();
    assert_eq!(b.poll().unwrap().sequence, 1);
    assert!(b.receive(checked(&b, &good).unwrap()).is_err());
    assert_eq!(b.ep.live_mut().unwrap().received, 1);
}
#[test]
fn incoming_exact_byte_limits_and_one_byte_excess() {
    let (mut a, b) = wire_connected();
    let msg = a.send("x").unwrap();
    let command = format!("PRIVMSG #shared :{}\r\n", msg.payload());
    let max_command = command.replace(
        " raven x",
        &format!(" raven {}", "x".repeat(385 - command.len())),
    );
    assert_eq!(max_command.len(), 384);
    let start = "@account=blackbbs :blackbbs!u@";
    let origin = format!("{start}{} ", "h".repeat(127 - start.len()));
    assert_eq!(origin.len(), 128);
    let maximum = format!("{origin}{max_command}");
    assert_eq!(maximum.len(), 512);
    let input = checked(&b, &maximum).unwrap();
    assert!(std::ptr::eq(
        input.payload.as_ptr(),
        maximum[maximum.find("F1 TEXT").unwrap()..].as_ptr()
    ));
    assert!(checked(&b, &format!("{origin}{max_command} ")).is_err());
    assert!(
        checked(
            &b,
            &format!("{origin}{}", max_command.replace(" raven x", " raven xx"))
        )
        .is_err()
    );
    let excess_origin = origin.replacen("u@", "uu@", 1);
    assert_eq!(excess_origin.len(), 129);
    assert!(checked(&b, &format!("{excess_origin}{command}")).is_err());
    let short_origin = "@account=blackbbs :blackbbs!u@h ";
    assert!(checked(&b, &format!("{short_origin}{max_command}")).is_ok());
    assert!(
        checked(
            &b,
            &format!(
                "{short_origin}{}",
                max_command.replace(" raven x", " raven xx")
            )
        )
        .is_err()
    );
    let offer = format!("{origin}PRIVMSG #shared :F1 OFFER {}\r\n", "a".repeat(32));
    assert!(checked(&b, &offer).is_ok());
    assert!(checked(&a, &offer).is_err());
}
#[test]
fn incoming_rejected_controls_cannot_pair_or_mark_ready_or_withdraw() {
    let mut a = Node::new(Side::Owner);
    let mut b = Node::new(Side::Subscriber);
    let offer = a.ep.offer(&mut a.board, &a.root).unwrap();
    let good = control_line("blackbbs", &offer);
    assert!(checked(&b, &good.replace("account=blackbbs", "account=vaultbbs")).is_err());
    assert!(matches!(b.ep.link, Link::Off));
    let input = checked(&b, &good).unwrap();
    let accept = b.ep.accept(&mut b.board, &b.root, input).unwrap();
    let good = control_line("vaultbbs", &accept);
    assert!(checked(&a, &good.replace("#shared", "#other")).is_err());
    assert!(matches!(a.ep.link, Link::Offered(_, _)));
    a.ep.accepted(checked(&a, &good).unwrap()).unwrap();
    a.grant(true);
    b.grant(true);
    let ready = control_line("blackbbs", &a.consent());
    assert!(checked(&b, &ready.replace(" O\r\n", " S\r\n")).is_err());
    assert!(!b.ep.live_mut().unwrap().ready);
    b.ep.ready(checked(&b, &ready).unwrap()).unwrap();
    let ready = control_line("vaultbbs", &b.consent());
    a.ep.ready(checked(&a, &ready).unwrap()).unwrap();
    let notice = a.ep.withdraw(&mut a.board, &a.root).unwrap();
    let good = control_line("blackbbs", &notice);
    assert!(checked(&b, &good.replace(" O\r\n", " S\r\n")).is_err());
    assert!(b.ep.live_mut().unwrap().ready);
    b.ep.withdrawn(checked(&b, &good).unwrap()).unwrap();
    assert!(matches!(b.ep.link, Link::Off));
}

#[test]
fn non_ident_marker_is_only_valid_once_at_the_start_of_a_nonempty_user() {
    let (mut a, mut b) = wire_connected();
    let line = control_line("blackbbs", &a.send("qualified").unwrap());
    let marked = line.replace("!u@host", "!~u@host");
    for address in [
        "~@host",
        "~~u@host",
        "u~@host",
        "u~s@host",
        "u@~host",
        "~u@ho~st",
        "~u@",
        "~u@host@extra",
        "~u!extra@host",
        "~u @host",
        "~ü@host",
    ] {
        assert!(checked(&b, &line.replace("u@host", address)).is_err());
    }
    for bad in [
        marked.replace("account=blackbbs", "account=vaultbbs"),
        marked.replace("account=blackbbs", "account=~blackbbs"),
        marked.replace(":blackbbs!", ":~blackbbs!"),
        marked.replace(":blackbbs!", ":vaultbbs!"),
        marked.replace("#shared", "#Shared"),
        marked.replace(" O 1 ", " S 1 "),
    ] {
        assert!(checked(&b, &bad).is_err());
    }
    assert!(b.poll().is_err());
    let input = checked(&b, &marked).unwrap();
    b.receive(input).unwrap();
    let delivered = b.poll().unwrap();
    assert_eq!(
        (
            delivered.origin.as_str(),
            delivered.body.as_str(),
            delivered.sequence
        ),
        ("raven@blackout", "qualified", 1)
    );
    let withdrawal = control_line("blackbbs", &a.ep.withdraw(&mut a.board, &a.root).unwrap())
        .replace("!u@host", "!~user_1.test-b@host");
    assert!(checked(&b, &withdrawal.replace("!~", "!~~")).is_err());
    b.ep.withdrawn(checked(&b, &withdrawal).unwrap()).unwrap();
    assert!(b.send("no fallback").is_err());
    b.private_only();
}

#[test]
fn non_ident_marker_consumes_one_original_prefix_byte() {
    let b = Node::new(Side::Subscriber);
    let before = "@account=blackbbs :blackbbs!~u@";
    let rest = " PRIVMSG #shared :F1 OFFER 0123456789abcdef0123456789abcdef\r\n";
    let exact = format!("{before}{}{rest}", "h".repeat(127 - before.len()));
    assert_eq!(exact.find("PRIVMSG"), Some(128));
    checked(&b, &exact).unwrap();
    assert!(checked(&b, &exact.replace("~u@", "~uu@")).is_err());
}
