//! Command contracts and a deterministic two-board interaction transcript.
use faction_core::shared_chat::{Event, SharedChat, Side};
use faction_core::{Board, ChatKind, ChatLease, Session, Status, request_id};
use faction_pages::shared_chat::{Action, Prompt};
use std::{fs, os::unix::fs::DirBuilderExt, path::PathBuf};

struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        let path =
            std::env::temp_dir().join(format!("faction-shared-prompt-{}", request_id().unwrap()));
        fs::DirBuilder::new().mode(0o700).create(&path).unwrap();
        fs::write(path.join("OWNED"), b"disposable #478 command fixture\n").unwrap();
        Self(path)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        assert!(self.0.join("OWNED").is_file());
        fs::remove_dir_all(&self.0).unwrap();
        assert!(!self.0.exists());
    }
}
struct End {
    board: Board,
    root: Session,
    member: Session,
    lease: ChatLease,
    prompt: Prompt,
    _dir: Temp,
}
impl End {
    fn new(side: Side) -> Self {
        let dir = Temp::new();
        let mut board = Board::open(&dir.0).unwrap();
        let pass = request_id().unwrap();
        board.bootstrap("sysop", &pass).unwrap();
        let root = board.authenticate("sysop", &pass).unwrap();
        board.register("raven", &pass).unwrap();
        board.set_status(&root, "raven", Status::Approved).unwrap();
        let member = board.authenticate("raven", &pass).unwrap();
        let lease = board.chat_open(&member).unwrap();
        Self {
            board,
            root,
            member,
            lease,
            prompt: Prompt::new(side),
            _dir: dir,
        }
    }
    fn submit(&mut self, chat: &mut SharedChat, input: &str) -> Action {
        self.prompt
            .submit(&mut self.board, &self.lease, chat, input)
    }
    fn receive(&mut self, chat: &mut SharedChat, event: Event) -> String {
        self.prompt
            .receive(&mut self.board, &self.lease, chat, event)
    }
    fn choose(&mut self, chat: &mut SharedChat) -> String {
        let preview = notice(self.submit(chat, "/shared"));
        for required in [
            "Shared #",
            "Owner blackout",
            "Invited board vault",
            "both operators",
            "Type JOIN",
        ] {
            assert!(preview.contains(required), "missing {required}: {preview}");
        }
        assert_eq!(self.prompt.label(), Some("Join shared?> "));
        assert!(!self.prompt.joined());
        preview
    }
    fn join(&mut self, chat: &mut SharedChat) -> String {
        self.choose(chat);
        let scope = notice(self.submit(chat, "JOIN"));
        assert!(self.prompt.joined());
        for required in [
            "Shared #",
            "Owner blackout",
            "Invited board vault",
            "both operators",
        ] {
            assert!(scope.contains(required), "missing {required}: {scope}");
        }
        scope
    }
    fn detached(&self) {
        assert!(!self.prompt.joined());
        assert_eq!(self.prompt.label(), Some("chat[choose]> "));
    }
}
fn notice(action: Action) -> String {
    match action {
        Action::Notice(text) => text,
        _ => panic!("expected a notice"),
    }
}
fn send(action: Action) -> Event {
    match action {
        Action::Send(event) => event,
        _ => panic!("expected an explicit shared handoff"),
    }
}
fn rig(channel: &str) -> (End, End, SharedChat) {
    let (mut a, mut b) = (End::new(Side::Owner), End::new(Side::Subscriber));
    let mut chat = SharedChat::new().unwrap();
    let offer = chat
        .offer(
            &mut a.board,
            &a.root,
            &b.board,
            "blackout",
            "vault",
            channel,
        )
        .unwrap();
    chat.accept(&mut b.board, &b.root, offer).unwrap();
    chat.set_eligibility(Side::Owner, &mut a.board, &a.root, "raven", true)
        .unwrap();
    chat.set_eligibility(Side::Subscriber, &mut b.board, &b.root, "raven", true)
        .unwrap();
    (a, b, chat)
}

#[test]
fn only_explicit_shared_previews_and_decline_consumes_the_entire_line() {
    let (mut a, _b, mut chat) = rig("#shared");
    assert_eq!(a.prompt.label(), None);
    for input in [
        "",
        "local draft",
        "/join #shared",
        "/part",
        "JOIN",
        "/shared extra",
    ] {
        assert!(matches!(a.submit(&mut chat, input), Action::Local));
    }
    for refusal in [
        "",
        "no",
        "/cancel",
        "join",
        " JOIN",
        "JOIN ",
        "/join #shared",
        "/local",
        "/shared",
        "pending private draft",
    ] {
        a.choose(&mut chat);
        notice(a.submit(&mut chat, refusal));
        a.detached();
        assert!(!matches!(
            a.submit(&mut chat, "must stay unsent"),
            Action::Local | Action::Send(_)
        ));
    }
    assert!(matches!(a.submit(&mut chat, "/local"), Action::Local));
    assert_eq!(a.prompt.label(), None);
    let mut off = SharedChat::new().unwrap();
    notice(a.submit(&mut off, "/shared"));
    a.detached();
}

#[test]
fn transcript_shows_scope_qualified_same_handle_and_explicit_local_return() {
    let (mut a, mut b, mut chat) = rig("#shared");
    let local_draft = String::from("PRIVATE LOCAL DRAFT");
    for end in [&mut a, &mut b] {
        end.board.chat_create(&end.root, "#shared", true).unwrap();
        end.board
            .chat_allow(&end.root, "#shared", "raven", true)
            .unwrap();
        end.board.chat_join(&end.lease, "#shared").unwrap();
        end.board
            .chat_send(&end.lease, "#shared", 1, "LOCAL HISTORY", ChatKind::Say)
            .unwrap();
    }
    let mut transcript = a.join(&mut chat);
    b.join(&mut chat);
    assert_eq!(a.prompt.label(), Some("shared[#shared]> "));
    let event = send(a.submit(&mut chat, "hello"));
    let line = b.receive(&mut chat, event);
    assert_eq!(line, "raven@blackout: hello");
    transcript.push_str(&line);
    let event = send(b.submit(&mut chat, "reply"));
    assert_eq!(a.receive(&mut chat, event), "raven@vault: reply");
    assert!(matches!(a.submit(&mut chat, ""), Action::Poll));
    assert!(matches!(a.submit(&mut chat, "/poll"), Action::Poll));
    notice(a.submit(&mut chat, "/part"));
    a.detached();
    assert!(!matches!(
        a.submit(&mut chat, &local_draft),
        Action::Local | Action::Send(_)
    ));
    assert!(matches!(a.submit(&mut chat, "/local"), Action::Local));
    assert_eq!(local_draft, "PRIVATE LOCAL DRAFT");
    for end in [&mut a, &mut b] {
        let page = end.board.chat_read(&end.lease, "#shared", 0).unwrap();
        assert_eq!(page.messages.len(), 1);
        assert_eq!(page.messages[0].body, "LOCAL HISTORY");
    }
    assert!(!transcript.contains("LOCAL HISTORY") && !transcript.contains(&local_draft));
}

#[test]
fn stale_confirmation_and_another_lease_never_join_or_fall_through() {
    let (mut a, _b, mut chat) = rig("#shared");
    a.choose(&mut chat);
    chat.kick(Side::Owner, &mut a.board, &a.root).unwrap();
    notice(a.submit(&mut chat, "JOIN"));
    a.detached();
    a.choose(&mut chat);
    let another = a.board.chat_open(&a.member).unwrap();
    notice(a.prompt.submit(&mut a.board, &another, &mut chat, "JOIN"));
    a.detached();
    a.join(&mut chat);
    notice(a.prompt.submit(&mut a.board, &another, &mut chat, "/poll"));
    a.detached();
    // The wrong lease must not be able to clear another lease's participation.
    chat.kick(Side::Owner, &mut a.board, &a.root).unwrap();
    a.join(&mut chat);
}

#[test]
fn poll_send_and_receive_recheck_authority_without_redirecting_a_failed_body() {
    let (mut a, mut b, mut chat) = rig("#shared");
    a.join(&mut chat);
    b.join(&mut chat);
    chat.set_eligibility(Side::Owner, &mut a.board, &a.root, "raven", false)
        .unwrap();
    notice(a.submit(&mut chat, "/poll"));
    a.detached();
    chat.set_eligibility(Side::Owner, &mut a.board, &a.root, "raven", true)
        .unwrap();
    notice(a.submit(&mut chat, "pending failed input"));
    a.detached();
    a.join(&mut chat);
    let held = send(b.submit(&mut chat, "not displayable after revoke"));
    a.board
        .set_status(&a.root, "raven", Status::Pending)
        .unwrap();
    let rejected = a.receive(&mut chat, held);
    assert!(!rejected.contains("not displayable after revoke"));
    a.detached();
    a.board
        .set_status(&a.root, "raven", Status::Approved)
        .unwrap();
    // A new session is required after approval/epoch changes.
    assert!(!matches!(a.submit(&mut chat, "/shared"), Action::Local));
    a.detached();
}

#[test]
fn link_loss_and_failed_handoff_require_deliberate_choice() {
    let (mut a, mut b, mut chat) = rig("#shared");
    a.join(&mut chat);
    b.join(&mut chat);
    let held = send(b.submit(&mut chat, "stale link body"));
    chat.disconnect().unwrap();
    notice(a.submit(&mut chat, "FAILED SHARED INPUT"));
    a.detached();
    assert!(!a.receive(&mut chat, held).contains("stale link body"));
    notice(a.submit(&mut chat, "/join #shared"));
    a.detached();
    notice(a.submit(&mut chat, "/shared"));
    a.detached();
    assert!(matches!(a.submit(&mut chat, "/local"), Action::Local));
}

#[test]
fn explicit_exit_clears_shared_join_while_the_social_lease_continues() {
    let (mut a, mut b, mut chat) = rig("#shared");
    a.join(&mut chat);
    b.join(&mut chat);
    for command in ["/part", "/local", "/quit"] {
        let result = a.submit(&mut chat, command);
        match command {
            "/part" => {
                notice(result);
                a.detached();
            }
            "/local" => {
                assert!(matches!(result, Action::Local));
                assert_eq!(a.prompt.label(), None);
            }
            _ => assert!(matches!(result, Action::Quit)),
        }
        assert!(!a.prompt.joined());
        a.board.chat_heartbeat(&a.lease).unwrap();
        a.join(&mut chat);
    }
    a.prompt.exit(&mut a.board, &a.lease, &mut chat);
    assert!(!a.prompt.joined());
    a.prompt.exit(&mut a.board, &a.lease, &mut chat);
    a.join(&mut chat);
    let event = send(a.submit(&mut chat, "same lease fresh consent"));
    assert_eq!(
        b.receive(&mut chat, event),
        "raven@blackout: same lease fresh consent"
    );
}

#[test]
fn untrusted_bodies_are_inert_and_invalid_commands_never_reach_local_chat() {
    let (mut a, mut b, mut chat) = rig("#shared");
    a.join(&mut chat);
    b.join(&mut chat);
    for body in [
        "/join #private",
        " /quit",
        "file:private",
        "[File: secret]",
        "faction-file:secret",
        "bad\u{1b}[2J",
        "bad\nline",
        "bad\tline",
        "   ",
        &"x".repeat(513),
    ] {
        notice(a.submit(&mut chat, body));
        assert!(
            a.prompt.joined(),
            "invalid body must not silently abandon consent"
        );
    }
    let event = send(a.submit(&mut chat, "hello \u{202e} café [click](command)"));
    assert_eq!(
        b.receive(&mut chat, event),
        "raven@blackout: hello \\u{202e} caf\\u{e9} [click](command)"
    );
    let event = send(b.submit(&mut chat, &"x".repeat(512)));
    assert_eq!(
        a.receive(&mut chat, event).len(),
        "raven@vault: ".len() + 512
    );
}

#[test]
fn preview_channel_accessor_and_long_scope_keep_send_labels_bounded() {
    let channel = "#abcdefghijklmnopqrstuvwxyz12345";
    let (mut a, mut b, mut chat) = rig(channel);
    let preview = chat.preview(Side::Owner, &mut a.board, &a.lease).unwrap();
    assert_eq!(preview.channel(), channel);
    chat.decline(preview);
    let scope = a.join(&mut chat);
    b.join(&mut chat);
    assert!(scope.contains(channel));
    let label = a.prompt.label().unwrap();
    assert!(label.is_ascii() && label.len() <= 30 && label.starts_with("shared[#"));
    let event = send(a.submit(&mut chat, "bound label"));
    assert_eq!(b.receive(&mut chat, event), "raven@blackout: bound label");
}

#[test]
fn explicit_exit_is_honored_even_when_the_link_was_just_lost() {
    for input in ["/local", "/quit"] {
        let (mut a, mut b, mut chat) = rig("#shared");
        a.join(&mut chat);
        b.join(&mut chat);
        chat.disconnect().unwrap();
        let action = a.submit(&mut chat, input);
        if input == "/quit" {
            assert!(matches!(action, Action::Quit));
        } else {
            assert!(matches!(action, Action::Local));
            assert_eq!(a.prompt.label(), None);
        }
        assert!(!a.prompt.joined());
    }
}
