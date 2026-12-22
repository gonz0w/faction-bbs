//! Only this test supplies synthetic service assertions. No IRC or peer database access.
use super::*;
mod service;
mod terminal;
mod wire;
use crate::{Board, ChatKind, ChatLease, Session, Status, request_id};
use std::{fs, os::unix::fs::DirBuilderExt, path::PathBuf};

struct Temp(PathBuf);
impl Drop for Temp {
    fn drop(&mut self) {
        assert!(self.0.join("OWNED").is_file());
        fs::remove_dir_all(&self.0).unwrap();
        assert!(!self.0.exists());
    }
}
struct Node {
    ep: LocalEndpoint,
    control: Option<Outbound>,
    board: Board,
    root: Session,
    lease: ChatLease,
    member: Session,
    _temp: Temp,
}
fn profile(side: Side) -> Profile<'static> {
    Profile {
        side,
        owner: "blackout",
        subscriber: "vault",
        owner_account: "blackbbs",
        subscriber_account: "vaultbbs",
        channel: "#shared",
    }
}
fn from<'a>(account: &'static str, payload: &'a str) -> PeerFrame<'a> {
    PeerFrame {
        account,
        nick: account,
        channel: "#shared",
        payload,
    }
}
fn owner(msg: &Outbound) -> PeerFrame<'_> {
    from("blackbbs", msg.payload())
}
fn subscriber(msg: &Outbound) -> PeerFrame<'_> {
    from("vaultbbs", msg.payload())
}

impl Node {
    fn new(side: Side) -> Self {
        let dir =
            Temp(std::env::temp_dir().join(format!("faction-endpoint-{}", request_id().unwrap())));
        fs::DirBuilder::new().mode(0o700).create(&dir.0).unwrap();
        fs::write(dir.0.join("OWNED"), b"481 test").unwrap();
        let mut board = Board::open(&dir.0).unwrap();
        let pass = request_id().unwrap();
        board.bootstrap("sysop", &pass).unwrap();
        let root = board.authenticate("sysop", &pass).unwrap();
        board.register("raven", &pass).unwrap();
        board.set_status(&root, "raven", Status::Approved).unwrap();
        let member = board.authenticate("raven", &pass).unwrap();
        let lease = board.chat_open(&member).unwrap();
        board.chat_create(&root, "#shared", true).unwrap();
        board.chat_allow(&root, "#shared", "raven", true).unwrap();
        board.chat_join(&lease, "#shared").unwrap();
        board
            .chat_send(&lease, "#shared", 1, "private only", ChatKind::Say)
            .unwrap();
        let ep = LocalEndpoint::new(&mut board, &root, profile(side)).unwrap();
        Self {
            ep,
            control: None,
            board,
            root,
            member,
            lease,
            _temp: dir,
        }
    }
    fn grant(&mut self, allowed: bool) {
        self.ep
            .set_eligibility(&mut self.board, &self.root, "raven", allowed)
            .unwrap();
    }
    fn consent(&mut self) -> Outbound {
        let preview = self.ep.preview(&mut self.board, &self.lease).unwrap();
        assert_eq!(
            preview.plain(),
            "Shared #shared | Owner blackout | Invited board vault | Text is visible to participants and both operators"
        );
        self.ep
            .confirm(&mut self.board, &self.lease, preview, "JOIN")
            .unwrap()
    }
    fn send(&mut self, body: &str) -> crate::Result<Outbound> {
        self.ep.send(&mut self.board, &self.lease, body)
    }
    fn receive(&mut self, frame: PeerFrame<'_>) -> crate::Result<()> {
        self.ep.receive(&mut self.board, &self.lease, frame)
    }
    fn poll(&mut self) -> crate::Result<crate::shared_chat::Line> {
        self.ep.display(&mut self.board, &self.lease)
    }
    fn private_only(&mut self) {
        let page = self.board.chat_read(&self.lease, "#shared", 0).unwrap();
        assert!(page.messages.len() == 1 && page.messages[0].body == "private only");
    }
}
fn pair(a: &mut Node, b: &mut Node) {
    let offer = a.ep.offer(&mut a.board, &a.root).unwrap();
    let accept = b.ep.accept(&mut b.board, &b.root, owner(&offer)).unwrap();
    a.ep.accepted(subscriber(&accept)).unwrap();
}
fn join(a: &mut Node, b: &mut Node) {
    let ra = a.consent();
    b.ep.ready(owner(&ra)).unwrap();
    let rb = b.consent();
    a.ep.ready(subscriber(&rb)).unwrap();
}
fn connected() -> (Node, Node) {
    let mut a = Node::new(Side::Owner);
    let mut b = Node::new(Side::Subscriber);
    a.grant(true);
    b.grant(true);
    pair(&mut a, &mut b);
    join(&mut a, &mut b);
    (a, b)
}

#[test]
fn equal_handles_private_namesakes_and_no_sender_oracle() {
    let (mut a, mut b) = connected();
    let msg = a.send("hello").unwrap();
    assert_eq!(msg.channel(), "#shared");
    assert!(msg.payload().ends_with(" O 1 raven hello"));
    assert!(!format!("{msg:?}").contains("hello"));
    let reply = b.send("hi").unwrap();
    a.receive(subscriber(&reply)).unwrap();
    assert_eq!(a.poll().unwrap().origin, "raven@vault");
    a.private_only();
    drop(a);
    b.receive(owner(&msg)).unwrap();
    let line = b.poll().unwrap();
    assert_eq!(
        (line.origin.as_str(), line.body.as_str(), line.sequence),
        ("raven@blackout", "hello", 1)
    );
    assert!(b.poll().is_err());
    b.private_only();
}

#[test]
fn grants_do_not_join_and_preview_requires_exact_lease_choice_and_binding() {
    let mut a = Node::new(Side::Owner);
    let mut b = Node::new(Side::Subscriber);
    assert!(a.ep.offer(&mut a.board, &a.member).is_err());
    assert!(b.ep.offer(&mut b.board, &b.root).is_err());
    pair(&mut a, &mut b);
    assert!(a.ep.preview(&mut a.board, &a.lease).is_err());
    a.grant(true);
    b.grant(true);
    for answer in ["", "no", "/join #shared", " JOIN", "join", "JOIN "] {
        let preview = a.ep.preview(&mut a.board, &a.lease).unwrap();
        assert!(
            a.ep.confirm(&mut a.board, &a.lease, preview, answer)
                .is_err()
        );
    }
    let other = a.board.chat_open(&a.member).unwrap();
    let preview = a.ep.preview(&mut a.board, &a.lease).unwrap();
    assert!(a.ep.confirm(&mut a.board, &other, preview, "JOIN").is_err());
    let stale = a.ep.preview(&mut a.board, &a.lease).unwrap();
    a.ep.disconnect();
    b.ep.disconnect();
    pair(&mut a, &mut b);
    assert!(a.ep.confirm(&mut a.board, &a.lease, stale, "JOIN").is_err());
    let ra = a.consent();
    assert!(a.send("no peer").is_err());
    assert!(a.ep.ready(owner(&ra)).is_err());
    b.ep.ready(owner(&ra)).unwrap();
    assert!(b.send("no consent").is_err());
    let rb = b.consent();
    a.ep.ready(subscriber(&rb)).unwrap();
    assert!(a.ep.send(&mut a.board, &other, "wrong").is_err());
    assert!(a.send("live").is_ok());
}

#[test]
fn exact_origin_direction_and_order_even_for_authenticated_inputs() {
    let (mut a, mut b) = connected();
    let msg = a.send("hello").unwrap();
    let raw = msg.payload();
    for bad in [
        PeerFrame {
            nick: "BLACKBBS",
            ..owner(&msg)
        },
        PeerFrame {
            channel: "#Shared",
            ..owner(&msg)
        },
        PeerFrame {
            account: "unknown",
            ..owner(&msg)
        },
        subscriber(&msg),
    ] {
        assert!(b.receive(bad).is_err());
    }
    for bad in [
        " S 1 raven hello",
        " O 01 raven hello",
        " O 1 Raven hello",
        " O 1 raven /quit",
        " O 1 raven faction-file:1",
        " O 1 raven bad\ntext",
    ] {
        assert!(
            b.receive(from("blackbbs", &raw.replace(" O 1 raven hello", bad)))
                .is_err()
        );
    }
    assert!(a.receive(subscriber(&msg)).is_err());
    b.receive(owner(&msg)).unwrap();
    assert_eq!(b.poll().unwrap().sequence, 1);
    assert!(b.receive(owner(&msg)).is_err());
    let gap = raw.replace(" O 1 ", " O 3 ");
    assert!(b.receive(from("blackbbs", &gap)).is_err());
    assert!(b.send("after gap").is_err());
}

#[test]
fn byte_budget_is_exact_and_failed_local_input_does_not_cross() {
    let (mut a, mut b) = connected();
    for body in [
        "/who",
        "faction-file:1",
        "",
        "private\ntext",
        &"é".repeat(141),
    ] {
        assert!(a.send(body).is_err());
    }
    let body = format!("{}a", "é".repeat(140));
    let msg = a.send(&body).unwrap();
    assert_eq!(
        msg.payload().len() + "PRIVMSG #shared :\r\n".len() + 128,
        512
    );
    b.receive(owner(&msg)).unwrap();
    assert_eq!(b.poll().unwrap().body, body);
    a.private_only();
    b.private_only();
}

#[test]
fn receiver_restart_even_replaying_an_offer_needs_a_new_challenge() {
    let mut a = Node::new(Side::Owner);
    let mut b = Node::new(Side::Subscriber);
    a.grant(true);
    b.grant(true);
    let offer = a.ep.offer(&mut a.board, &a.root).unwrap();
    let accept = b.ep.accept(&mut b.board, &b.root, owner(&offer)).unwrap();
    a.ep.accepted(subscriber(&accept)).unwrap();
    let ready = a.consent();
    b.ep.ready(owner(&ready)).unwrap();
    let rb = b.consent();
    a.ep.ready(subscriber(&rb)).unwrap();
    let stale = a.send("old").unwrap();
    b.ep = LocalEndpoint::new(&mut b.board, &b.root, profile(Side::Subscriber)).unwrap();
    b.grant(true);
    let next = b.ep.accept(&mut b.board, &b.root, owner(&offer)).unwrap();
    assert!(next.payload() != accept.payload());
    assert!(b.ep.ready(owner(&ready)).is_err());
    assert!(a.ep.accepted(subscriber(&next)).is_err());
    a.ep.disconnect();
    b.ep.disconnect();
    pair(&mut a, &mut b);
    join(&mut a, &mut b);
    assert!(b.receive(owner(&stale)).is_err());
    assert!(b.poll().is_err());
    b.receive(owner(&a.send("fresh").unwrap())).unwrap();
    assert_eq!(b.poll().unwrap().body, "fresh");
}

#[test]
fn pending_plain_line_and_send_recheck_approval() {
    let (mut a, mut b) = connected();
    b.receive(owner(&a.send("held").unwrap())).unwrap();
    for node in [&mut a, &mut b] {
        node.board
            .set_status(&node.root, "raven", Status::Pending)
            .unwrap();
    }
    assert!(a.send("revoked").is_err());
    assert!(b.poll().is_err());
}

#[test]
fn leave_withdrawal_kick_and_ban_retire_the_pair() {
    let (mut a, mut b) = connected();
    let old = a.send("held").unwrap();
    b.receive(owner(&old)).unwrap();
    let left = a.ep.leave(&mut a.board, &a.lease).unwrap();
    b.ep.withdrawn(owner(&left)).unwrap();
    assert!(a.send("left").is_err() && b.poll().is_err());
    pair(&mut a, &mut b);
    assert!(a.send("stale").is_err());
    join(&mut a, &mut b);
    assert!(b.ep.withdrawn(owner(&left)).is_err());
    b.ep.kick(&mut b.board, &b.root).unwrap();
    assert!(b.send("kicked").is_err());
    a.ep.withdraw(&mut a.board, &a.root).unwrap();
    pair(&mut a, &mut b);
    join(&mut a, &mut b);
    b.ep.ban(&mut b.board, &b.root, "raven", true).unwrap();
    assert!(b.send("banned").is_err());
    a.ep.disconnect();
    pair(&mut a, &mut b);
    assert!(b.ep.preview(&mut b.board, &b.lease).is_err());
    b.ep.ban(&mut b.board, &b.root, "raven", false).unwrap();
    join(&mut a, &mut b);
    b.grant(false);
    b.grant(true);
    assert!(b.send("revoked").is_err());
    a.private_only();
    b.private_only();
}

#[test]
fn no_overwrite_on_saturation_or_counter_wrap() {
    let (mut a, mut b) = connected();
    let msg = a.send("one").unwrap();
    b.receive(owner(&msg)).unwrap();
    let next = msg.payload().replace(" O 1 ", " O 2 ");
    assert!(b.receive(from("blackbbs", &next)).is_err());
    assert!(b.poll().is_err());
    assert!(b.send("overflow").is_err());
    a.ep.live_mut().unwrap().sent = u64::MAX;
    assert!(a.send("exhausted").is_err());
    assert!(a.ep.preview(&mut a.board, &a.lease).is_err());
}

#[test]
fn pin_first_checked_handle_and_require_fresh_binding() {
    let (mut a, mut b) = connected();
    let msg = a.send("one").unwrap();
    b.receive(owner(&msg)).unwrap();
    b.poll().unwrap();
    let switched = msg.payload().replace(" O 1 raven ", " O 2 crow ");
    assert!(b.receive(from("blackbbs", &switched)).is_err());
    assert!(b.poll().is_err());
    let mut other = profile(Side::Subscriber);
    other.channel = "#other";
    let mut changed = LocalEndpoint::new(&mut b.board, &b.root, other).unwrap();
    assert!(
        changed
            .receive(&mut b.board, &b.lease, owner(&msg))
            .is_err()
    );
    assert!(changed.preview(&mut b.board, &b.lease).is_err());
}

#[test]
fn send_rate_and_unpolled_timeout_are_bounded() {
    let (mut a, mut b) = connected();
    let msg = a.send("one").unwrap();
    assert!(a.send("burst").is_err());
    b.receive(owner(&msg)).unwrap();
    b.ep.live_mut().unwrap().last_received = Some(Instant::now() - Duration::from_secs(31));
    assert!(b.poll().is_err());
    assert!(b.send("expired").is_err());
}

#[test]
fn exhausted_receiver_cannot_keep_a_half_open_exchange() {
    let (mut a, mut b) = connected();
    let next = a.send("no wrap").unwrap();
    b.ep.live_mut().unwrap().received = u64::MAX;
    assert!(b.receive(owner(&next)).is_err());
    assert!(b.send("must disconnect").is_err());
}

#[test]
fn subsequent_text_requires_same_speaker_and_monotonic_sequence() {
    let (mut a, mut b) = connected();
    for n in 1..=2 {
        let msg = a.send("live").unwrap();
        b.receive(owner(&msg)).unwrap();
        assert_eq!(b.poll().unwrap().sequence, n);
        let earlier = Some(Instant::now() - Duration::from_secs(2));
        a.ep.live_mut().unwrap().last_sent = earlier;
        b.ep.live_mut().unwrap().last_received = earlier;
    }
    let changed = a
        .send("live")
        .unwrap()
        .payload()
        .replace(" raven ", " fox ");
    assert!(b.receive(from("blackbbs", &changed)).is_err());
    assert!(b.send("changed").is_err());
}

#[test]
fn pending_display_requires_exact_session_and_survives_wrong_caller_only() {
    let (mut a, mut b) = connected();
    b.receive(owner(&a.send("held").unwrap())).unwrap();
    let other = b.board.chat_open(&b.member).unwrap();
    assert!(b.ep.display(&mut b.board, &other).is_err());
    b.ep.kick(&mut b.board, &b.root).unwrap();
    assert!(b.poll().is_err());
    a.ep.disconnect();
    pair(&mut a, &mut b);
    join(&mut a, &mut b);
    assert!(b.poll().is_err());
    b.receive(owner(&a.send("new").unwrap())).unwrap();
    assert_eq!(b.poll().unwrap().body, "new");
}

#[test]
fn revoked_then_reapproved_participant_ends_exchange() {
    let (mut a, _) = connected();
    a.board
        .set_status(&a.root, "raven", Status::Pending)
        .unwrap();
    a.board
        .set_status(&a.root, "raven", Status::Approved)
        .unwrap();
    assert!(a.send("stale approval").is_err());
    assert!(
        matches!(a.ep.link, Link::Off),
        "lost authority must end exchange"
    );
}

#[test]
fn changed_binding_from_same_caller_retires_pair() {
    let (mut a, _) = connected();
    a.ep.authority.generation += 1;
    assert!(a.send("stale binding").is_err());
    assert!(matches!(a.ep.link, Link::Off));
}

impl Node {
    fn queue(&mut self, body: &str) -> Result<WriteKey> {
        self.ep.queue_write(&mut self.board, &self.lease, body)
    }
    fn attempt(
        &mut self,
        key: &WriteKey,
        writer: impl FnOnce(&[u8]) -> std::io::Result<usize>,
    ) -> Result<WriteProgress> {
        self.ep
            .write_pending(&mut self.board, &self.lease, key, writer)
    }
    fn age_write(&mut self) {
        let Link::Paired(live) = &mut self.ep.link else {
            panic!("paired")
        };
        live.write.as_mut().unwrap().started = Instant::now() - Duration::from_secs(5);
    }
}

#[test]
fn pending_write_keeps_bytes_sequence_and_single_rate_charge() {
    let (mut a, mut b) = connected();
    let key = a.queue("deliberate text").unwrap();
    assert!(a.queue("replacement draft").is_err());
    assert!(a.send("immediate overlap").is_err());
    let live = a.ep.live_mut().unwrap();
    let started = live.write.as_ref().unwrap().started;
    let charged = live.last_sent;
    let mut bytes = Vec::new();
    assert_eq!(
        a.attempt(&key, |remaining| {
            bytes.extend_from_slice(&remaining[..7]);
            Ok(7)
        })
        .unwrap(),
        WriteProgress::Pending
    );
    let mut blocked = Vec::new();
    assert_eq!(
        a.attempt(&key, |remaining| {
            blocked.extend_from_slice(remaining);
            Err(std::io::ErrorKind::WouldBlock.into())
        })
        .unwrap(),
        WriteProgress::Pending
    );
    let live = a.ep.live_mut().unwrap();
    assert_eq!(live.write.as_ref().unwrap().started, started);
    assert_eq!(live.last_sent, charged);
    assert_eq!(live.sent, 1);
    assert_eq!(
        a.attempt(&key, |remaining| {
            assert_eq!(remaining, blocked);
            bytes.extend_from_slice(remaining);
            Ok(remaining.len())
        })
        .unwrap(),
        WriteProgress::Complete
    );
    let text = String::from_utf8(bytes).unwrap();
    assert!(text.starts_with("PRIVMSG #shared :"));
    assert!(text.ends_with(" O 1 raven deliberate text\r\n"));
    assert!(!text.contains("private only") && !text.contains("replacement draft"));
    let payload = text
        .strip_prefix("PRIVMSG #shared :")
        .unwrap()
        .strip_suffix("\r\n")
        .unwrap();
    b.receive(from("blackbbs", payload)).unwrap();
    assert_eq!(b.poll().unwrap().sequence, 1);
    assert!(
        a.attempt(&key, |_| panic!("completed write replayed"))
            .is_err()
    );
    assert!(a.send("rate charged once").is_err());
    a.ep.live_mut().unwrap().last_sent = Some(Instant::now() - Duration::from_secs(2));
    let second = a.queue("next").unwrap();
    assert!(
        a.attempt(&key, |_| panic!("earlier same-pair key"))
            .is_err()
    );
    assert_eq!(
        a.attempt(&second, |bytes| {
            assert!(
                std::str::from_utf8(bytes)
                    .unwrap()
                    .contains(" O 2 raven next")
            );
            Ok(bytes.len())
        })
        .unwrap(),
        WriteProgress::Complete
    );
    a.private_only();
    b.private_only();
}

#[test]
fn wrong_write_caller_or_endpoint_cannot_hijack_or_evict() {
    let (mut a, mut b) = connected();
    let key = a.queue("held").unwrap();
    let other = a.board.chat_open(&a.member).unwrap();
    assert!(
        a.ep.write_pending(&mut a.board, &other, &key, |_| panic!("wrong lease"))
            .is_err()
    );
    assert!(
        a.ep.write_pending(&mut b.board, &b.lease, &key, |_| panic!("wrong board"))
            .is_err()
    );
    let bkey = b.queue("other endpoint").unwrap();
    assert!(a.attempt(&bkey, |_| panic!("wrong endpoint")).is_err());
    assert_eq!(
        a.attempt(&key, |bytes| Ok(bytes.len())).unwrap(),
        WriteProgress::Complete
    );
    assert_eq!(
        b.attempt(&bkey, |bytes| Ok(bytes.len())).unwrap(),
        WriteProgress::Complete
    );
}

#[test]
fn delayed_write_rechecks_authority_after_partial_progress() {
    for cause in 0..9 {
        let (mut a, mut b) = connected();
        let key = a.queue("held").unwrap();
        let mut attempts = 0;
        a.attempt(&key, |_| {
            attempts += 1;
            Ok(1)
        })
        .unwrap();
        match cause {
            0 => a.board.chat_close(&a.lease).unwrap(),
            1 => {
                a.board
                    .set_status(&a.root, "raven", Status::Pending)
                    .unwrap();
            }
            2 => {
                a.grant(false);
                a.grant(true);
            }
            3 => {
                a.ep.kick(&mut a.board, &a.root).unwrap();
            }
            4 => {
                let notice = b.ep.leave(&mut b.board, &b.lease).unwrap();
                a.ep.withdrawn(subscriber(&notice)).unwrap();
            }
            5 => a.ep.authority.generation += 1,
            6 => {
                a.ep.authority.ends[a.ep.side.index()].generation += 1;
            }
            7 => {
                a.board
                    .set_status(&a.root, "raven", Status::Pending)
                    .unwrap();
                a.board
                    .set_status(&a.root, "raven", Status::Approved)
                    .unwrap();
            }
            _ => a.ep.live_mut().unwrap().ready = false,
        }
        assert!(
            a.attempt(&key, |_| {
                attempts += 1;
                Ok(1)
            })
            .is_err(),
            "cause {cause}"
        );
        assert_eq!(attempts, 1);
        assert!(matches!(a.ep.link, Link::Off), "cause {cause}");
        assert!(a.send("no local fallback").is_err());
        if ![0, 1, 7].contains(&cause) {
            a.private_only();
        } else {
            assert!(a.board.chat_read(&a.lease, "#shared", 0).is_err());
        }
        b.private_only();
    }
}

#[test]
fn original_write_deadline_survives_progress_and_no_readiness() {
    for partial in [false, true] {
        let (mut a, _) = connected();
        let key = a.queue("expired").unwrap();
        if partial {
            a.attempt(&key, |_| Ok(1)).unwrap();
        }
        a.age_write();
        assert!(a.ep.poll_write(&mut a.board, &a.lease, &key).is_err());
        assert!(matches!(a.ep.link, Link::Off));
        assert!(a.attempt(&key, |_| panic!("expired write")).is_err());
    }
    let (mut a, _) = connected();
    let key = a.queue("direct expiry").unwrap();
    a.age_write();
    assert!(a.attempt(&key, |_| panic!("expired write")).is_err());
    assert!(matches!(a.ep.link, Link::Off));
}

#[test]
fn uncertain_zero_and_excessive_progress_drop_without_replay() {
    for result in [
        Ok(0),
        Ok(usize::MAX),
        Err(std::io::ErrorKind::Interrupted),
        Err(std::io::ErrorKind::BrokenPipe),
    ] {
        let (mut a, mut b) = connected();
        let key = a.queue("old").unwrap();
        assert!(a.attempt(&key, |_| result.map_err(Into::into)).is_err());
        assert!(matches!(a.ep.link, Link::Off));
        b.ep.disconnect();
        pair(&mut a, &mut b);
        join(&mut a, &mut b);
        let fresh = a.queue("fresh").unwrap();
        assert!(
            a.attempt(&key, |_| panic!("stale readiness wrote new line"))
                .is_err()
        );
        assert_eq!(
            a.attempt(&fresh, |bytes| {
                assert!(
                    std::str::from_utf8(bytes)
                        .unwrap()
                        .ends_with(" O 1 raven fresh\r\n")
                );
                Ok(bytes.len())
            })
            .unwrap(),
            WriteProgress::Complete
        );
    }
}

#[test]
fn pending_write_invalid_input_does_not_consume_sequence_or_slot() {
    let (mut a, _) = connected();
    for body in ["", "/quit", "private\ntext", &"x".repeat(282)] {
        assert!(a.queue(body).is_err());
    }
    let key = a.queue("valid").unwrap();
    assert_eq!(
        a.attempt(&key, |bytes| {
            assert!(
                std::str::from_utf8(bytes)
                    .unwrap()
                    .contains(" O 1 raven valid")
            );
            Ok(bytes.len())
        })
        .unwrap(),
        WriteProgress::Complete
    );
}

#[test]
fn expired_write_ends_the_pair_before_releasing_a_held_incoming_line() {
    let (mut a, mut b) = connected();
    a.receive(subscriber(&b.send("held for display").unwrap()))
        .unwrap();
    let key = a.queue("outbound").unwrap();
    a.age_write();
    assert!(a.poll().is_err());
    assert!(matches!(a.ep.link, Link::Off));
    assert!(a.attempt(&key, |_| panic!("late output")).is_err());
    a.private_only();
}

#[test]
fn failed_current_lease_retires_the_exchange_once() {
    let (mut a, _) = connected();
    let key = a.queue("held").unwrap();
    let generation = a.ep.authority.generation;
    a.board.chat_close(&a.lease).unwrap();
    assert!(a.attempt(&key, |_| panic!("closed lease")).is_err());
    assert!(matches!(a.ep.link, Link::Off));
    assert_eq!(a.ep.authority.generation, generation + 1);
}
