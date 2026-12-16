//! Two synthetic local boards and one bounded, deterministic in-memory handoff.
use faction_core::shared_chat::{Join, SharedChat, Side};
use faction_core::{Board, ChatKind, ChatLease, PostDraft, Session, Status, request_id};
use std::{fs, os::unix::fs::DirBuilderExt, path::PathBuf};

struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        let p = std::env::temp_dir().join(format!("faction-consent-{}", request_id().unwrap()));
        fs::DirBuilder::new().mode(0o700).create(&p).unwrap();
        fs::write(p.join("OWNED"), b"disposable shared consent fixture\n").unwrap();
        Self(p)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        assert!(self.0.join("OWNED").is_file());
        fs::remove_dir_all(&self.0).unwrap();
        assert!(!self.0.exists());
    }
}
struct Local {
    board: Board,
    root: Session,
    member: Session,
    lease: ChatLease,
    secret: String,
    _dir: Temp,
}
impl Local {
    fn new() -> Self {
        let dir = Temp::new();
        let mut board = Board::open(&dir.0).unwrap();
        let secret = request_id().unwrap();
        board.bootstrap("sysop", &secret).unwrap();
        let root = board.authenticate("sysop", &secret).unwrap();
        board.register("raven", &secret).unwrap();
        board.set_status(&root, "raven", Status::Approved).unwrap();
        let member = board.authenticate("raven", &secret).unwrap();
        let lease = board.chat_open(&member).unwrap();
        Self {
            board,
            root,
            member,
            lease,
            secret,
            _dir: dir,
        }
    }
    fn renew(&mut self) {
        self.member = self.board.authenticate("raven", &self.secret).unwrap();
        self.lease = self.board.chat_open(&self.member).unwrap();
    }
}
fn bind(chat: &mut SharedChat, a: &mut Local, b: &mut Local) {
    let offer = chat
        .offer(
            &mut a.board,
            &a.root,
            &b.board,
            "blackout",
            "vault",
            "#shared",
        )
        .unwrap();
    chat.accept(&mut b.board, &b.root, offer).unwrap();
}
fn eligible(chat: &mut SharedChat, a: &mut Local, b: &mut Local) {
    chat.set_eligibility(Side::Owner, &mut a.board, &a.root, "raven", true)
        .unwrap();
    chat.set_eligibility(Side::Subscriber, &mut b.board, &b.root, "raven", true)
        .unwrap();
}
fn join(chat: &mut SharedChat, side: Side, a: &mut Local) -> Join {
    let preview = chat.preview(side, &mut a.board, &a.lease).unwrap();
    chat.confirm(&mut a.board, &a.lease, preview).unwrap()
}
fn ready(a: &mut Local, b: &mut Local) -> (SharedChat, Join, Join) {
    let mut chat = SharedChat::new().unwrap();
    bind(&mut chat, a, b);
    eligible(&mut chat, a, b);
    let ja = join(&mut chat, Side::Owner, a);
    let jb = join(&mut chat, Side::Subscriber, b);
    (chat, ja, jb)
}

#[test]
fn off_independent_acceptance_and_local_eligibility_precede_preview() {
    let (mut a, mut b, mut stranger) = (Local::new(), Local::new(), Local::new());
    let mut chat = SharedChat::new().unwrap();
    assert!(chat.preview(Side::Owner, &mut a.board, &a.lease).is_err());
    assert!(
        chat.offer(
            &mut a.board,
            &a.member,
            &b.board,
            "blackout",
            "vault",
            "#shared"
        )
        .is_err()
    );
    let offer = chat
        .offer(
            &mut a.board,
            &a.root,
            &b.board,
            "blackout",
            "vault",
            "#shared",
        )
        .unwrap();
    assert!(chat.preview(Side::Owner, &mut a.board, &a.lease).is_err());
    assert!(
        chat.accept(&mut stranger.board, &stranger.root, offer)
            .is_err()
    );
    let offer = chat
        .offer(
            &mut a.board,
            &a.root,
            &b.board,
            "blackout",
            "vault",
            "#shared",
        )
        .unwrap();
    assert!(chat.accept(&mut b.board, &b.member, offer).is_err());
    bind(&mut chat, &mut a, &mut b);
    assert!(chat.preview(Side::Owner, &mut a.board, &a.lease).is_err());
    assert!(
        chat.set_eligibility(Side::Owner, &mut a.board, &a.member, "raven", true)
            .is_err()
    );
    eligible(&mut chat, &mut a, &mut b);
    assert!(chat.preview(Side::Owner, &mut b.board, &b.lease).is_err());
    a.board.register("pending", &a.secret).unwrap();
    let pending = a.board.authenticate("pending", &a.secret).unwrap();
    assert!(a.board.chat_open(&pending).is_err());
}

#[test]
fn preview_is_plain_qualified_and_decline_does_not_join() {
    let (mut a, mut b) = (Local::new(), Local::new());
    let mut chat = SharedChat::new().unwrap();
    bind(&mut chat, &mut a, &mut b);
    eligible(&mut chat, &mut a, &mut b);
    let p = chat.preview(Side::Owner, &mut a.board, &a.lease).unwrap();
    let scope = p.plain();
    for word in [
        "Shared",
        "blackout",
        "vault",
        "#shared",
        "operators",
        "visible",
    ] {
        assert!(scope.contains(word), "missing {word}: {scope}");
    }
    assert!(!scope.chars().any(char::is_control));
    chat.decline(p);
    let ja = join(&mut chat, Side::Owner, &mut a);
    assert!(
        chat.send(&mut a.board, &a.lease, &ja, "no receiver consent")
            .is_err()
    );
    let _ = join(&mut chat, Side::Subscriber, &mut b);
    assert_eq!(
        chat.send(&mut a.board, &a.lease, &ja, "deliberate")
            .unwrap()
            .sequence(),
        1
    );
}

#[test]
fn previews_and_joins_bind_exact_lease_not_member_session_values() {
    let (mut a, mut b) = (Local::new(), Local::new());
    let (mut chat, ja, jb) = ready(&mut a, &mut b);
    let other = a.board.chat_open(&a.member).unwrap();
    let p = chat.preview(Side::Owner, &mut a.board, &a.lease).unwrap();
    assert!(chat.confirm(&mut a.board, &other, p).is_err());
    assert!(chat.send(&mut a.board, &other, &ja, "other lease").is_err());
    assert!(
        chat.send(&mut b.board, &b.lease, &ja, "wrong board")
            .is_err()
    );
    let p = chat.preview(Side::Owner, &mut a.board, &other).unwrap();
    assert!(chat.confirm(&mut a.board, &other, p).is_err());
    let event = chat
        .send(&mut a.board, &a.lease, &ja, "still joined")
        .unwrap();
    assert!(chat.display(&mut a.board, &a.lease, &ja, event).is_err());
    let event = chat
        .send(&mut b.board, &b.lease, &jb, "wrong receiving lease")
        .unwrap();
    assert!(chat.display(&mut a.board, &other, &ja, event).is_err());
    a.board.chat_close(&a.lease).unwrap();
    let p = chat.preview(Side::Owner, &mut a.board, &other).unwrap();
    assert!(
        chat.confirm(&mut a.board, &other, p).is_err(),
        "stale occupant must not permit silent takeover"
    );
    assert!(chat.send(&mut a.board, &a.lease, &ja, "closed").is_err());
    let _fresh = join(&mut chat, Side::Owner, &mut Local { lease: other, ..a });
}

#[test]
fn local_namesake_history_draft_and_markers_stay_local() {
    let (mut a, mut b) = (Local::new(), Local::new());
    for local in [&mut a, &mut b] {
        local
            .board
            .chat_create(&local.root, "#shared", true)
            .unwrap();
        local
            .board
            .chat_allow(&local.root, "#shared", "raven", true)
            .unwrap();
        local.board.chat_join(&local.lease, "#shared").unwrap();
        local
            .board
            .chat_send(
                &local.lease,
                "#shared",
                1,
                "LOCAL-HISTORY-MARKER",
                ChatKind::Say,
            )
            .unwrap();
    }
    let room = a
        .board
        .create_room(&a.root, "private-draft", "Draft room")
        .unwrap();
    let saved = a
        .board
        .save_room_draft(
            &a.member,
            room,
            None,
            PostDraft {
                subject: "DRAFT-SUBJECT",
                body: "DRAFT-BODY-MARKER",
                reply_to: None,
            },
        )
        .unwrap();
    let (mut chat, ja, jb) = ready(&mut a, &mut b);
    let event = chat
        .send(&mut a.board, &a.lease, &ja, "SHARED-LIVE-MARKER")
        .unwrap();
    let line = chat.display(&mut b.board, &b.lease, &jb, event).unwrap();
    assert_eq!(line.origin, "raven@blackout");
    assert_eq!(line.channel, "#shared");
    assert_eq!(line.body, "SHARED-LIVE-MARKER");
    assert!(line.scope.contains("blackout") && line.scope.contains("vault"));
    assert!(!line.plain().contains("LOCAL-HISTORY-MARKER"));
    assert!(!line.plain().contains("DRAFT-BODY-MARKER"));
    let event = chat
        .send(&mut b.board, &b.lease, &jb, "reply live")
        .unwrap();
    assert_eq!(
        chat.display(&mut a.board, &a.lease, &ja, event)
            .unwrap()
            .origin,
        "raven@vault"
    );
    assert_eq!(a.board.room_draft(&a.member, room).unwrap().unwrap(), saved);
    for local in [&mut a, &mut b] {
        let rows = local.board.chat_read(&local.lease, "#shared", 0).unwrap();
        assert_eq!(rows.messages.len(), 1);
        assert_eq!(rows.messages[0].body, "LOCAL-HISTORY-MARKER");
    }
    chat.leave(&mut a.board, &a.lease, &ja).unwrap();
    assert!(
        chat.send(&mut a.board, &a.lease, &ja, "FAILED-SEND-MARKER")
            .is_err()
    );
    assert_eq!(
        a.board
            .chat_read(&a.lease, "#shared", 0)
            .unwrap()
            .messages
            .len(),
        1
    );
    assert_eq!(a.board.room_draft(&a.member, room).unwrap().unwrap(), saved);
}

#[test]
fn leave_and_fresh_join_invalidate_preview_and_held_lines_without_backfill() {
    let (mut a, mut b) = (Local::new(), Local::new());
    let (mut chat, ja, jb) = ready(&mut a, &mut b);
    let held = chat
        .send(&mut a.board, &a.lease, &ja, "old in flight")
        .unwrap();
    let stale = chat
        .preview(Side::Subscriber, &mut b.board, &b.lease)
        .unwrap();
    chat.leave(&mut b.board, &b.lease, &jb).unwrap();
    assert!(chat.confirm(&mut b.board, &b.lease, stale).is_err());
    let fresh = join(&mut chat, Side::Subscriber, &mut b);
    assert!(chat.display(&mut b.board, &b.lease, &fresh, held).is_err());
    assert!(
        chat.send(&mut b.board, &b.lease, &jb, "old consent")
            .is_err()
    );
    let live = chat
        .send(&mut a.board, &a.lease, &ja, "only fresh live text")
        .unwrap();
    assert_eq!(live.sequence(), 1);
    assert_eq!(
        chat.display(&mut b.board, &b.lease, &fresh, live)
            .unwrap()
            .body,
        "only fresh live text"
    );
}

#[test]
fn denial_regrant_kick_and_ban_require_fresh_consent() {
    let (mut a, mut b) = (Local::new(), Local::new());
    let (mut chat, ja, jb) = ready(&mut a, &mut b);
    let held = chat
        .send(&mut b.board, &b.lease, &jb, "before denial")
        .unwrap();
    let old = chat.preview(Side::Owner, &mut a.board, &a.lease).unwrap();
    chat.set_eligibility(Side::Owner, &mut a.board, &a.root, "raven", false)
        .unwrap();
    assert!(chat.preview(Side::Owner, &mut a.board, &a.lease).is_err());
    chat.set_eligibility(Side::Owner, &mut a.board, &a.root, "raven", true)
        .unwrap();
    assert!(chat.confirm(&mut a.board, &a.lease, old).is_err());
    assert!(chat.send(&mut a.board, &a.lease, &ja, "old grant").is_err());
    let ja = join(&mut chat, Side::Owner, &mut a);
    assert!(chat.display(&mut a.board, &a.lease, &ja, held).is_err());
    chat.kick(Side::Owner, &mut a.board, &a.root).unwrap();
    assert!(chat.send(&mut a.board, &a.lease, &ja, "kicked").is_err());
    let ja = join(&mut chat, Side::Owner, &mut a);
    chat.ban(Side::Owner, &mut a.board, &a.root, "raven", true)
        .unwrap();
    assert!(chat.preview(Side::Owner, &mut a.board, &a.lease).is_err());
    chat.disconnect().unwrap();
    bind(&mut chat, &mut a, &mut b);
    assert!(
        chat.preview(Side::Owner, &mut a.board, &a.lease).is_err(),
        "ban survives same-pair reconnection"
    );
    chat.ban(Side::Owner, &mut a.board, &a.root, "raven", false)
        .unwrap();
    assert!(
        chat.send(&mut a.board, &a.lease, &ja, "unban cannot revive join")
            .is_err()
    );
    let _ = join(&mut chat, Side::Owner, &mut a);
}

#[test]
fn replacement_same_names_and_disconnect_reject_old_capabilities() {
    let (mut a, mut b) = (Local::new(), Local::new());
    let (mut chat, ja, jb) = ready(&mut a, &mut b);
    let held = chat
        .send(&mut a.board, &a.lease, &ja, "old binding")
        .unwrap();
    let p = chat.preview(Side::Owner, &mut a.board, &a.lease).unwrap();
    let offer = chat
        .offer(
            &mut a.board,
            &a.root,
            &b.board,
            "blackout",
            "vault",
            "#shared",
        )
        .unwrap();
    assert!(chat.preview(Side::Owner, &mut a.board, &a.lease).is_err());
    chat.accept(&mut b.board, &b.root, offer).unwrap();
    assert!(chat.confirm(&mut a.board, &a.lease, p).is_err());
    assert!(
        chat.send(&mut a.board, &a.lease, &ja, "stale binding")
            .is_err()
    );
    let ja2 = join(&mut chat, Side::Owner, &mut a);
    let jb2 = join(&mut chat, Side::Subscriber, &mut b);
    assert!(chat.display(&mut b.board, &b.lease, &jb2, held).is_err());
    let held = chat
        .send(&mut a.board, &a.lease, &ja2, "disconnected")
        .unwrap();
    chat.disconnect().unwrap();
    assert!(chat.send(&mut b.board, &b.lease, &jb, "off").is_err());
    bind(&mut chat, &mut a, &mut b);
    let _ = join(&mut chat, Side::Owner, &mut a);
    let jb3 = join(&mut chat, Side::Subscriber, &mut b);
    assert!(chat.display(&mut b.board, &b.lease, &jb3, held).is_err());
    let p = chat.preview(Side::Owner, &mut a.board, &a.lease).unwrap();
    let (mut replacement, _, _) = ready(&mut a, &mut b);
    assert!(replacement.confirm(&mut a.board, &a.lease, p).is_err());
    assert!(
        replacement
            .send(&mut a.board, &a.lease, &ja, "adapter replaced")
            .is_err()
    );
}

#[test]
fn revocation_and_closed_lease_stop_send_and_display_then_require_fresh_consent() {
    let (mut a, mut b) = (Local::new(), Local::new());
    let (mut chat, ja, jb) = ready(&mut a, &mut b);
    let held = chat
        .send(&mut a.board, &a.lease, &ja, "held before revoke")
        .unwrap();
    a.board
        .set_status(&a.root, "raven", Status::Revoked)
        .unwrap();
    assert!(chat.send(&mut a.board, &a.lease, &ja, "revoked").is_err());
    assert!(chat.display(&mut b.board, &b.lease, &jb, held).is_err());
    a.board
        .set_status(&a.root, "raven", Status::Approved)
        .unwrap();
    a.renew();
    assert!(
        chat.send(&mut a.board, &a.lease, &ja, "reapproval is not consent")
            .is_err()
    );
    let ja = join(&mut chat, Side::Owner, &mut a);
    let held = chat
        .send(&mut a.board, &a.lease, &ja, "before receiver close")
        .unwrap();
    b.board.chat_close(&b.lease).unwrap();
    assert!(chat.display(&mut b.board, &b.lease, &jb, held).is_err());
    b.renew();
    assert!(
        chat.send(&mut b.board, &b.lease, &jb, "replacement lease")
            .is_err()
    );
    let _ = join(&mut chat, Side::Subscriber, &mut b);
}

#[test]
fn receiving_revocation_without_sender_action_stops_local_display() {
    let (mut a, mut b) = (Local::new(), Local::new());
    let (mut chat, ja, jb) = ready(&mut a, &mut b);
    let held = chat
        .send(&mut a.board, &a.lease, &ja, "receiver revoked")
        .unwrap();
    b.board
        .set_status(&b.root, "raven", Status::Revoked)
        .unwrap();
    assert!(chat.display(&mut b.board, &b.lease, &jb, held).is_err());
    b.board
        .set_status(&b.root, "raven", Status::Approved)
        .unwrap();
    b.renew();
    assert!(
        chat.send(&mut b.board, &b.lease, &jb, "stale after reapproval")
            .is_err()
    );
    let _ = join(&mut chat, Side::Subscriber, &mut b);
}

#[test]
fn direction_sequences_reject_replay_reflection_swap_and_gaps() {
    let (mut a, mut b) = (Local::new(), Local::new());
    let (mut chat, ja, jb) = ready(&mut a, &mut b);
    let first = chat.send(&mut a.board, &a.lease, &ja, "first").unwrap();
    let duplicate = first.clone();
    let second = chat.send(&mut a.board, &a.lease, &ja, "second").unwrap();
    assert!(chat.display(&mut b.board, &b.lease, &jb, second).is_err());
    assert_eq!(
        chat.display(&mut b.board, &b.lease, &jb, first)
            .unwrap()
            .body,
        "first"
    );
    assert!(
        chat.display(&mut b.board, &b.lease, &jb, duplicate)
            .is_err()
    );
    // A rejected gap does not advance receipt; no skipped event is considered delivered.
    let third = chat.send(&mut a.board, &a.lease, &ja, "third").unwrap();
    assert!(chat.display(&mut b.board, &b.lease, &jb, third).is_err());
    let reflected = chat.send(&mut b.board, &b.lease, &jb, "reflected").unwrap();
    assert!(
        chat.display(&mut b.board, &b.lease, &jb, reflected)
            .is_err()
    );
    let (mut other, _, other_b) = ready(&mut a, &mut b);
    let event = chat
        .send(&mut a.board, &a.lease, &ja, "swapped adapter")
        .unwrap();
    assert!(
        other
            .display(&mut b.board, &b.lease, &other_b, event)
            .is_err()
    );
}

#[test]
fn only_bounded_plain_live_text_is_accepted() {
    let (mut a, mut b) = (Local::new(), Local::new());
    let (mut chat, ja, jb) = ready(&mut a, &mut b);
    for body in [
        "",
        " ",
        "\n",
        "bad\ttext",
        "bad\u{1b}[2J",
        "bad\u{7f}",
        "bad\u{85}",
        "/join #local",
        "  /who",
        "faction-file:local/object",
        "file:///private/message",
    ] {
        assert!(
            chat.send(&mut a.board, &a.lease, &ja, body).is_err(),
            "accepted {body:?}"
        );
    }
    assert!(
        chat.send(&mut a.board, &a.lease, &ja, &"a".repeat(513))
            .is_err()
    );
    assert!(
        chat.send(&mut a.board, &a.lease, &ja, &"é".repeat(257))
            .is_err()
    );
    let boundary = "é".repeat(256);
    let event = chat.send(&mut a.board, &a.lease, &ja, &boundary).unwrap();
    assert_eq!(event.sequence(), 1, "rejections must not advance sequence");
    assert_eq!(
        chat.display(&mut b.board, &b.lease, &jb, event)
            .unwrap()
            .body,
        boundary
    );
}

#[test]
fn configured_labels_are_bounded_plain_and_cannot_inject_scope() {
    let (mut a, b) = (Local::new(), Local::new());
    let mut chat = SharedChat::new().unwrap();
    for label in [
        "",
        "blackout\noperators invisible",
        "evil@other",
        "a b",
        &"a".repeat(65),
    ] {
        assert!(
            chat.offer(&mut a.board, &a.root, &b.board, label, "vault", "#shared")
                .is_err()
        );
    }
    assert!(
        chat.offer(
            &mut a.board,
            &a.root,
            &b.board,
            "blackout",
            "vault",
            "local"
        )
        .is_err()
    );
    assert!(
        chat.offer(
            &mut a.board,
            &a.root,
            &b.board,
            "blackout",
            "blackout",
            "#shared"
        )
        .is_err()
    );
}

#[test]
fn only_original_local_operators_replace_or_withdraw_the_binding() {
    let (mut a, mut b, mut stranger) = (Local::new(), Local::new(), Local::new());
    let (mut chat, ja, _) = ready(&mut a, &mut b);
    assert!(
        chat.offer(
            &mut stranger.board,
            &stranger.root,
            &b.board,
            "blackout",
            "vault",
            "#shared"
        )
        .is_err()
    );
    assert!(
        chat.offer(
            &mut b.board,
            &b.root,
            &a.board,
            "vault",
            "blackout",
            "#shared"
        )
        .is_err()
    );
    assert!(
        chat.withdraw(Side::Owner, &mut stranger.board, &stranger.root)
            .is_err()
    );
    assert!(
        chat.withdraw(Side::Subscriber, &mut b.board, &b.member)
            .is_err()
    );
    chat.withdraw(Side::Subscriber, &mut b.board, &b.root)
        .unwrap();
    assert!(chat.send(&mut a.board, &a.lease, &ja, "withdrawn").is_err());
    bind(&mut chat, &mut a, &mut b);
    let _ = join(&mut chat, Side::Owner, &mut a);
    let _ = join(&mut chat, Side::Subscriber, &mut b);
    chat.withdraw(Side::Owner, &mut a.board, &a.root).unwrap();
    assert!(chat.preview(Side::Owner, &mut a.board, &a.lease).is_err());
}

#[test]
fn consent_before_first_join_belongs_only_to_the_previewing_visit() {
    let (mut a, mut b) = (Local::new(), Local::new());
    let mut chat = SharedChat::new().unwrap();
    bind(&mut chat, &mut a, &mut b);
    eligible(&mut chat, &mut a, &mut b);
    let second = a.board.chat_open(&a.member).unwrap();
    let p = chat.preview(Side::Owner, &mut a.board, &a.lease).unwrap();
    assert!(chat.confirm(&mut a.board, &second, p).is_err());
    let p = chat.preview(Side::Owner, &mut a.board, &a.lease).unwrap();
    a.board.chat_close(&a.lease).unwrap();
    assert!(chat.confirm(&mut a.board, &a.lease, p).is_err());
    let fresh = chat.preview(Side::Owner, &mut a.board, &second).unwrap();
    chat.confirm(&mut a.board, &second, fresh).unwrap();
}

#[test]
fn different_peer_cannot_inherit_same_named_invitation_or_grants() {
    let (mut a, mut b, mut other) = (Local::new(), Local::new(), Local::new());
    let mut chat = SharedChat::new().unwrap();
    assert!(
        chat.offer(&mut a.board, &a.root, &b.board, "vault", "Vault", "#shared")
            .is_err()
    );
    bind(&mut chat, &mut a, &mut b);
    eligible(&mut chat, &mut a, &mut b);
    let preview = chat.preview(Side::Owner, &mut a.board, &a.lease).unwrap();
    assert!(
        chat.offer(
            &mut a.board,
            &a.root,
            &other.board,
            "blackout",
            "vault",
            "#shared"
        )
        .is_err()
    );
    assert!(
        chat.preview(Side::Subscriber, &mut other.board, &other.lease)
            .is_err()
    );
    // A rejected substitution also leaves the original destination intact.
    chat.confirm(&mut a.board, &a.lease, preview).unwrap();
    join(&mut chat, Side::Subscriber, &mut b);
}

#[test]
fn changing_the_conversation_requires_fresh_policy_even_after_disconnect() {
    let (mut a, mut b) = (Local::new(), Local::new());
    let (mut chat, _, _) = ready(&mut a, &mut b);
    chat.disconnect().unwrap();
    for (name, channel) in [("vault", "#other"), ("other", "#shared")] {
        assert!(
            chat.offer(&mut a.board, &a.root, &b.board, "blackout", name, channel)
                .is_err()
        );
    }
}

#[test]
fn plain_text_with_profile_label_is_not_a_file_link() {
    let (mut a, mut b) = (Local::new(), Local::new());
    let (mut chat, ja, jb) = ready(&mut a, &mut b);
    for body in [
        "[FiLe:local]",
        "prefixFACTION-FILE:local/object",
        "File:secret",
    ] {
        assert!(chat.send(&mut a.board, &a.lease, &ja, body).is_err());
    }
    let e = chat
        .send(&mut a.board, &a.lease, &ja, "Profile: BBS fan")
        .unwrap();
    assert_eq!(
        chat.display(&mut b.board, &b.lease, &jb, e).unwrap().body,
        "Profile: BBS fan"
    );
}

#[test]
fn unrelated_local_policy_changes_do_not_part_the_active_speaker() {
    let (mut a, mut b) = (Local::new(), Local::new());
    let (mut chat, ja, jb) = ready(&mut a, &mut b);
    a.board.register("other", &a.secret).unwrap();
    a.board
        .set_status(&a.root, "other", Status::Approved)
        .unwrap();
    chat.set_eligibility(Side::Owner, &mut a.board, &a.root, "other", true)
        .unwrap();
    chat.ban(Side::Owner, &mut a.board, &a.root, "other", true)
        .unwrap();
    let e = chat
        .send(&mut a.board, &a.lease, &ja, "still here")
        .unwrap();
    assert_eq!(
        chat.display(&mut b.board, &b.lease, &jb, e).unwrap().origin,
        "raven@blackout"
    );
}
