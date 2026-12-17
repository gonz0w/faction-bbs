use super::*;

const OWNER: &str = "0123456789abcdef0123456789abcdef";
const SUBSCRIBER: &str = "fedcba9876543210fedcba9876543210";
const CHANNEL: &str = "#shared";

#[test]
fn controls_round_trip_exact_owner_first_pairs() {
    let cases = [
        (Frame::Offer, format!("F1 OFFER {OWNER}"), ""),
        (
            Frame::Accept,
            format!("F1 ACCEPT {OWNER} {SUBSCRIBER}"),
            SUBSCRIBER,
        ),
        (
            Frame::Ready(Side::Owner),
            format!("F1 READY {OWNER} {SUBSCRIBER} O"),
            SUBSCRIBER,
        ),
        (
            Frame::Ready(Side::Subscriber),
            format!("F1 READY {OWNER} {SUBSCRIBER} S"),
            SUBSCRIBER,
        ),
        (
            Frame::Withdraw(Side::Owner),
            format!("F1 WITHDRAW {OWNER} {SUBSCRIBER} O"),
            SUBSCRIBER,
        ),
        (
            Frame::Withdraw(Side::Subscriber),
            format!("F1 WITHDRAW {OWNER} {SUBSCRIBER} S"),
            SUBSCRIBER,
        ),
    ];
    for (frame, expected, subscriber) in cases {
        assert_eq!(frame.encode(CHANNEL, OWNER, subscriber).unwrap(), expected);
        let (owner, actual_subscriber, parsed) = Frame::parse(CHANNEL, &expected).unwrap();
        assert_eq!(owner, OWNER);
        assert_eq!(actual_subscriber, subscriber);
        assert_eq!(
            parsed.encode(CHANNEL, owner, actual_subscriber).unwrap(),
            expected
        );
        assert!(matches!(
            (&frame, &parsed),
            (Frame::Offer, Frame::Offer)
                | (Frame::Accept, Frame::Accept)
                | (Frame::Ready(Side::Owner), Frame::Ready(Side::Owner))
                | (
                    Frame::Ready(Side::Subscriber),
                    Frame::Ready(Side::Subscriber)
                )
                | (Frame::Withdraw(Side::Owner), Frame::Withdraw(Side::Owner))
                | (
                    Frame::Withdraw(Side::Subscriber),
                    Frame::Withdraw(Side::Subscriber)
                )
        ));
    }
}

#[test]
fn text_round_trip_preserves_body_and_both_directions() {
    for side in [Side::Owner, Side::Subscriber] {
        let body = "  hello é and profile:  ";
        let frame = Frame::Text {
            side,
            sequence: u64::MAX,
            handle: "same",
            body,
        };
        let encoded = frame.encode(CHANNEL, OWNER, SUBSCRIBER).unwrap();
        let (owner, subscriber, parsed) = Frame::parse(CHANNEL, &encoded).unwrap();
        assert_eq!((owner, subscriber), (OWNER, SUBSCRIBER));
        match parsed {
            Frame::Text {
                side: actual,
                sequence,
                handle,
                body: actual_body,
            } => {
                assert_eq!(actual, side);
                assert_eq!(sequence, u64::MAX);
                assert_eq!(handle, "same");
                assert_eq!(actual_body, body);
            }
            _ => panic!("text frame required"),
        }
    }
}

#[test]
fn malformed_grammar_is_rejected_without_normalization() {
    let valid = format!("F1 TEXT {OWNER} {SUBSCRIBER} O 1 same hello");
    let invalid = [
        "".into(),
        "F1".into(),
        format!("F2 OFFER {OWNER}"),
        format!("f1 OFFER {OWNER}"),
        format!("F1 offer {OWNER}"),
        format!(" F1 OFFER {OWNER}"),
        format!("F1  OFFER {OWNER}"),
        format!("F1 OFFER {OWNER} "),
        format!("F1 OFFER {OWNER} {SUBSCRIBER}"),
        format!("F1 ACCEPT {OWNER}"),
        format!("F1 ACCEPT {OWNER} {SUBSCRIBER} extra"),
        format!("F1 READY {OWNER} {SUBSCRIBER}"),
        format!("F1 READY {OWNER} {SUBSCRIBER} o"),
        format!("F1 WITHDRAW {OWNER} {SUBSCRIBER} X"),
        format!("F1 READY {OWNER} {SUBSCRIBER} O extra"),
        format!("F1 TEXT {OWNER} {SUBSCRIBER} O 1 same"),
        valid.replace(" O 1 ", " O 01 "),
        valid.replace(" O 1 ", " O +1 "),
        valid.replace(" O 1 ", " O 0 "),
        valid.replace(" O 1 ", " O -1 "),
        valid.replace(" O 1 ", " O 18446744073709551616 "),
        valid.replace(" O 1 ", " O  1 "),
        valid.replace(" O 1 ", " S\t1 "),
        valid.replace("same", "Same"),
        valid.replace("same", "ab"),
        valid.replace("same", "abcdefghijklmnopqrstuvwxyz"),
        valid.replace("same", "samé"),
        valid.replace("same", "sam.e"),
        format!("{valid}\r\n"),
    ];
    for payload in invalid {
        assert!(
            Frame::parse(CHANNEL, &payload).is_err(),
            "accepted malformed fixture"
        );
    }
}

#[test]
fn challenges_are_exact_distinct_lowercase_hex() {
    for owner in [
        "",
        "0123456789abcdef",
        "0123456789abcdef0123456789abcdeff",
        "0123456789ABCDEF0123456789ABCDEF",
        "g123456789abcdef0123456789abcdef",
    ] {
        assert!(Frame::parse(CHANNEL, &format!("F1 OFFER {owner}")).is_err());
        assert!(Frame::Offer.encode(CHANNEL, owner, "").is_err());
        assert!(Frame::Accept.encode(CHANNEL, OWNER, owner).is_err());
    }
    assert!(Frame::parse(CHANNEL, &format!("F1 ACCEPT {OWNER} {OWNER}")).is_err());
    assert!(Frame::Accept.encode(CHANNEL, OWNER, OWNER).is_err());
    assert!(Frame::Offer.encode(CHANNEL, OWNER, SUBSCRIBER).is_err());
}

#[test]
fn canonical_channel_and_handles_are_required() {
    for channel in [
        "shared",
        "#",
        "#Shared",
        "#bad space",
        "#bad,channel",
        "#abcdefghijklmnopqrstuvwxyzabcdef",
    ] {
        assert!(Frame::Offer.encode(channel, OWNER, "").is_err());
        assert!(Frame::parse(channel, &format!("F1 OFFER {OWNER}")).is_err());
    }
    for name in ["abc", "same-name_1", "abcdefghijklmnopqrstuvwx"] {
        assert!(
            Frame::Text {
                side: Side::Owner,
                sequence: 1,
                handle: name,
                body: "hello"
            }
            .encode(CHANNEL, OWNER, SUBSCRIBER)
            .is_ok()
        );
    }
    for name in [
        "ab",
        "Same",
        "bad.name",
        "samé",
        "abcdefghijklmnopqrstuvwxy",
    ] {
        assert!(
            Frame::Text {
                side: Side::Owner,
                sequence: 1,
                handle: name,
                body: "hello"
            }
            .encode(CHANNEL, OWNER, SUBSCRIBER)
            .is_err()
        );
    }
    assert!(
        Frame::Text {
            side: Side::Owner,
            sequence: 0,
            handle: "same",
            body: "hello"
        }
        .encode(CHANNEL, OWNER, SUBSCRIBER)
        .is_err()
    );
}

#[test]
fn live_text_restrictions_apply_on_encode_and_parse() {
    for body in [
        "",
        " ",
        "/join",
        "  /local",
        "file:private",
        "[File: private]",
        "faction-file:private",
        "line\nnext",
        "line\rnext",
        "tab\there",
        "escape\x1b[0m",
        "nul\0",
        "del\x7f",
        "control\u{85}",
    ] {
        assert!(
            Frame::Text {
                side: Side::Owner,
                sequence: 1,
                handle: "same",
                body
            }
            .encode(CHANNEL, OWNER, SUBSCRIBER)
            .is_err()
        );
        assert!(
            Frame::parse(
                CHANNEL,
                &format!("F1 TEXT {OWNER} {SUBSCRIBER} O 1 same {body}")
            )
            .is_err()
        );
    }
}

#[test]
fn wire_limit_counts_command_channel_envelope_utf8_and_crlf() {
    for channel in [CHANNEL, "#abcdefghijklmnopqrstuvwxyzabcde"] {
        for name in ["abc", "abcdefghijklmnopqrstuvwx"] {
            for sequence in [1, u64::MAX] {
                let prefix =
                    format!("PRIVMSG {channel} :F1 TEXT {OWNER} {SUBSCRIBER} O {sequence} {name} ");
                let available = 384 - prefix.len() - 2;
                let body = format!("{}é", "x".repeat(available - 2));
                let frame = Frame::Text {
                    side: Side::Owner,
                    sequence,
                    handle: name,
                    body: &body,
                };
                let encoded = frame.encode(channel, OWNER, SUBSCRIBER).unwrap();
                assert_eq!(format!("PRIVMSG {channel} :{encoded}\r\n").len(), 384);
                assert!(Frame::parse(channel, &encoded).is_ok());
                let excess = format!("{encoded}x");
                assert!(Frame::parse(channel, &excess).is_err());
                let excess_body = format!("{body}x");
                assert!(
                    Frame::Text {
                        side: Side::Owner,
                        sequence,
                        handle: name,
                        body: &excess_body
                    }
                    .encode(channel, OWNER, SUBSCRIBER)
                    .is_err()
                );
            }
        }
    }
}
