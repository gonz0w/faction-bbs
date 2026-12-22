//! Disposable single-board policy fixtures; the wire harness supplies authenticated origins.
#[path = "verified_irc/channel.rs"]
mod channel;
#[path = "verified_irc/journey.rs"]
mod journey;
#[path = "verified_irc/policy.rs"]
mod policy;
#[path = "verified_irc/transport.rs"]
mod transport;

#[cfg(test)]
mod offline {
    use super::policy::Node;
    use std::{thread, time::Duration};
    const E: &str = "0123456789abcdef0123456789abcdef";
    const F: &str = "fedcba9876543210fedcba9876543210";
    fn payload(command: &str) -> &str {
        command.strip_prefix("PRIVMSG #shared :").unwrap()
    }
    #[test]
    fn policy_default_off_and_explicit_fresh_local_consent() {
        let mut a = Node::new(true);
        a.local().unwrap();
        assert!(a.send("disabled").is_err());
        assert!(
            a.receive("vaultbbs", "vaultbbs", "#shared", "anything")
                .is_err()
        );
        for epoch in [
            "",
            "A123456789abcdef0123456789abcdef",
            "0123",
            "0123456789abcdef0123456789abcdef0",
        ] {
            assert!(a.join(epoch).is_err());
        }
        a.join(E).unwrap();
        assert!(a.join(F).is_err());
        let old = a.send("one explicit live line").unwrap();
        a.local().unwrap();
        a.withdraw();
        assert!(a.send("no offline queue").is_err());
        assert!(a.join(E).is_err());
        a.local().unwrap();
        a.join(F).unwrap();
        assert!(
            a.receive("vaultbbs", "vaultbbs", "#shared", payload(&old))
                .is_err()
        );
        assert!(a.send("fresh sequence").unwrap().contains(" owner 1 same "));
    }
    #[test]
    fn policy_independent_boards_both_directions_and_local_isolation() {
        let (mut a, mut b) = (Node::new(true), Node::new(false));
        a.join(E).unwrap();
        b.join(E).unwrap();
        a.local().unwrap();
        b.local().unwrap();
        let owner = a.send("live owner").unwrap();
        let sub = b.send("live subscriber").unwrap();
        assert_eq!(
            b.receive("blackbbs", "blackbbs", "#shared", payload(&owner))
                .unwrap(),
            "[IRC #shared] same@blackout: live owner"
        );
        assert_eq!(
            a.receive("vaultbbs", "vaultbbs", "#shared", payload(&sub))
                .unwrap(),
            "[IRC #shared] same@vault: live subscriber"
        );
        a.local().unwrap();
        b.local().unwrap();
        a.withdraw();
        b.withdraw();
        a.local().unwrap();
        b.local().unwrap();
    }
    #[test]
    fn policy_exact_origin_channel_handle_and_envelope_without_sender_oracle() {
        let mut a = Node::new(true);
        a.join(E).unwrap();
        let good = format!("F471 {E} subscriber 1 same independently asserted text");
        for (account, nick, target) in [
            ("", "vaultbbs", "#shared"),
            ("*", "vaultbbs", "#shared"),
            ("blackbbs", "vaultbbs", "#shared"),
            ("Vaultbbs", "vaultbbs", "#shared"),
            ("vaultbbs", "Vaultbbs", "#shared"),
            ("vaultbbs", "outsider", "#shared"),
            ("vaultbbs", "vaultbbs", "#Shared"),
            ("vaultbbs", "vaultbbs", "#other"),
        ] {
            assert!(a.receive(account, nick, target, &good).is_err());
        }
        for bad in [
            good.replace("F471", "F100"),
            good.replace("subscriber", "owner"),
            good.replace(" same ", " impostor "),
            good.replace(E, F),
            good.replace(" 1 ", " 01 "),
            format!("{good}\r\nQUIT"),
            format!("F471 {E} subscriber 1 same \x01DCC SEND secret\x01"),
            format!("F471 {E} subscriber 1 same /join #private"),
        ] {
            assert!(a.receive("vaultbbs", "vaultbbs", "#shared", &bad).is_err());
        }
        assert_eq!(
            a.receive("vaultbbs", "vaultbbs", "#shared", &good).unwrap(),
            "[IRC #shared] same@vault: independently asserted text"
        );
        assert!(a.receive("vaultbbs", "vaultbbs", "#shared", &good).is_err());
    }
    #[test]
    fn policy_controls_commands_files_and_frame_budget_reject_without_consuming_sequence() {
        let (mut a, mut b) = (Node::new(true), Node::new(false));
        a.join(E).unwrap();
        b.join(E).unwrap();
        for bad in [
            "",
            "\n",
            "hello\r\nPRIVMSG #other :leak",
            "\x1b[31mred",
            "\x01ACTION leak\x01",
            "/who",
            "/join #other",
            "file:private.txt",
            "file://private.txt",
            "[file:private]",
            "faction-file:secret",
            "xmpp:private",
            "\u{0085}",
        ] {
            assert!(a.send(bad).is_err(), "unexpected body {bad:?}");
            let remote = format!("F471 {E} owner 1 same {bad}");
            assert!(
                b.receive("blackbbs", "blackbbs", "#shared", &remote)
                    .is_err(),
                "unexpected remote {bad:?}"
            );
        }
        assert!(a.send(&"x".repeat(513)).is_err());
        let overhead = format!("PRIVMSG #shared :F471 {E} owner 1 same ").len() + 128 + 2;
        let body = "x".repeat(512 - overhead);
        assert!(a.send(&(body.clone() + "x")).is_err());
        let command = a.send(&body).unwrap();
        assert_eq!(command.len() + 128 + 2, 512);
        assert!(
            b.receive("blackbbs", "blackbbs", "#shared", payload(&command))
                .is_ok()
        );
        a.withdraw();
        b.withdraw();
        a.join(F).unwrap();
        b.join(F).unwrap();
        let unicode = a.send("é text: quotes ' and spaces").unwrap();
        assert!(
            b.receive("blackbbs", "blackbbs", "#shared", payload(&unicode))
                .unwrap()
                .ends_with("é text: quotes ' and spaces")
        );
    }
    #[test]
    fn policy_sequence_gaps_stop_exchange_and_fresh_epoch_restarts() {
        let mut a = Node::new(true);
        a.join(E).unwrap();
        let gap = format!("F471 {E} subscriber 2 same gap");
        assert!(a.receive("vaultbbs", "vaultbbs", "#shared", &gap).is_err());
        let first = format!("F471 {E} subscriber 1 same too late");
        assert!(
            a.receive("vaultbbs", "vaultbbs", "#shared", &first)
                .is_err()
        );
        assert!(a.send("exchange failed").is_err());
        assert!(a.join(E).is_err());
        a.join(F).unwrap();
        assert!(
            a.receive(
                "vaultbbs",
                "vaultbbs",
                "#shared",
                &format!("F471 {F} subscriber 1 same fresh")
            )
            .is_ok()
        );
    }
    #[test]
    fn policy_one_per_second_each_direction_no_burst_and_revocation() {
        let (mut a, mut b) = (Node::new(true), Node::new(false));
        a.join(E).unwrap();
        b.join(E).unwrap();
        let one = a.send("first").unwrap();
        assert!(a.send("burst").is_err());
        assert!(
            b.receive("blackbbs", "blackbbs", "#shared", payload(&one))
                .is_ok()
        );
        let reply = b.send("independent direction").unwrap();
        assert!(
            a.receive("vaultbbs", "vaultbbs", "#shared", payload(&reply))
                .is_ok()
        );
        let second = format!("F471 {E} owner 2 same second");
        assert!(
            b.receive("blackbbs", "blackbbs", "#shared", &second)
                .is_err()
        );
        thread::sleep(Duration::from_millis(1050));
        let sent = a.send("second").unwrap();
        assert_eq!(payload(&sent), second);
        assert!(
            b.receive("blackbbs", "blackbbs", "#shared", payload(&sent))
                .is_ok()
        );
        a.revoke();
        assert!(a.send("revoked").is_err());
        assert!(
            a.receive(
                "vaultbbs",
                "vaultbbs",
                "#shared",
                &format!("F471 {E} subscriber 2 same denied")
            )
            .is_err()
        );
        assert!(a.join(F).is_err());
        b.local().unwrap();
    }
}
