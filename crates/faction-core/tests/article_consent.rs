use faction_articles::Article;
use faction_core::{Board, PostDraft, Session, Status, request_id};
use std::{fs, os::unix::fs::DirBuilderExt, path::PathBuf};

const SECRET: &str = "synthetic-article-473";
const PEER: [u8; 16] = [0xab; 16];

struct Owned(PathBuf);
impl Drop for Owned {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
        assert!(!self.0.exists());
    }
}

fn board() -> (Owned, Board, Session, Session) {
    let path = std::env::temp_dir().join(format!("faction473-OWNED-{}", request_id().unwrap()));
    fs::DirBuilder::new().mode(0o700).create(&path).unwrap();
    let owned = Owned(path);
    let mut b = Board::open(&owned.0.join("board")).unwrap();
    b.bootstrap("private-root", SECRET).unwrap();
    let root = b.authenticate("private-root", SECRET).unwrap();
    b.register("private-author", SECRET).unwrap();
    b.set_status(&root, "private-author", Status::Approved)
        .unwrap();
    let author = b.authenticate("private-author", SECRET).unwrap();
    (owned, b, root, author)
}

fn post(b: &mut Board, s: &Session, room: i64, subject: &str, body: &str) -> i64 {
    b.post_article(
        s,
        room,
        &request_id().unwrap(),
        PostDraft {
            subject,
            body,
            reply_to: None,
        },
    )
    .unwrap()
    .id
}

#[test]
fn only_an_exact_author_grant_can_produce_the_previewed_article() {
    let (_dir, mut b, root, author) = board();
    let room = b
        .create_room(&root, "local-only-name", "Private title")
        .unwrap();
    let old = post(&mut b, &author, room, "Older", "pre-invitation");
    assert!(b.invite_room(&author, room, "harbor", PEER).is_err());
    assert!(b.invite_room(&root, 999, "harbor", PEER).is_err());
    assert!(b.invite_room(&root, room, "bad\nname", PEER).is_err());
    assert!(b.invite_room(&root, room, "harbor", [0; 16]).is_err());
    let invite = b.invite_room(&root, room, "harbor", PEER).unwrap();
    assert!(b.invite_room(&root, room, "harbor", [1; 16]).is_err());
    let private = post(&mut b, &author, 1, "Private", "secret");
    let body = "Two lines\nCafé with trailing space \n";
    let id = post(&mut b, &author, room, "Night café", body);
    let before = b.rooms(&author).unwrap();
    let local = b.room_article(&author, id).unwrap();
    for p in [private, old] {
        assert!(b.preview_article(&author, &invite, p).is_err());
    }
    assert!(b.preview_article(&root, &invite, id).is_err());
    let preview = b.preview_article(&author, &invite, id).unwrap();
    assert_eq!(preview.peer(), ("harbor", PEER));
    assert!(preview.warning().contains("operators"));
    assert!(preview.warning().contains("retain"));
    let h = preview.headers().clone();
    assert_eq!(h.date, local.headers().date);
    assert_eq!(h.subject, "Night café");
    assert_eq!(preview.body(), body);
    assert_eq!(h.newsgroups, ["faction.invited"]);
    assert_eq!(h.path, "origin.invalid!not-for-mail");
    assert!(h.from.ends_with("@origin.invalid"));
    assert!(h.message_id.ends_with("@origin.invalid>"));
    let expected = Article::new(h, body.into()).unwrap();
    let consent = b.consent_article(&author, &invite, preview).unwrap();
    let wire = b.invited_article(&author, &invite, &consent).unwrap();
    assert_eq!(wire, expected.to_wire().unwrap());
    assert_eq!(Article::parse(wire.as_bytes()).unwrap(), expected);
    assert_eq!(b.invited_article(&author, &invite, &consent).unwrap(), wire);
    for sentinel in [
        "private-author",
        "private-root",
        "Private title",
        "local-only-name",
        "faction.local",
        "harbor",
        &local.headers().message_id[1..33],
    ] {
        assert!(!wire.contains(sentinel));
    }
    assert_eq!(b.rooms(&author).unwrap(), before);
    assert_eq!(b.room_article(&author, id).unwrap(), local);
    assert!(b.withdraw_article(&root, &invite, id).is_err());
    b.withdraw_article(&author, &invite, id).unwrap();
    assert!(b.invited_article(&author, &invite, &consent).is_err());
    let fresh = b.preview_article(&author, &invite, id).unwrap();
    assert!(b.consent_article(&root, &invite, fresh).is_err());
    assert!(b.invited_article(&author, &invite, &consent).is_err());
}

#[test]
fn invitation_and_moderation_never_follow_a_name() {
    let (_a, mut a, root, user) = board();
    let (_b, mut b, other, stranger) = board();
    let invite = a.invite_room(&root, 1, "harbor", PEER).unwrap();
    let foreign = b.invite_room(&other, 1, "harbor", [1; 16]).unwrap();
    let id = post(&mut a, &user, 1, "Here", "text");
    assert!(a.preview_article(&stranger, &invite, id).is_err());
    assert!(a.preview_article(&user, &foreign, id).is_err());
    let p = a.preview_article(&user, &invite, id).unwrap();
    let grant = a.consent_article(&user, &invite, p).unwrap();
    assert!(a.invited_article(&user, &foreign, &grant).is_err());
    assert!(a.invited_article(&stranger, &invite, &grant).is_err());
    assert!(b.invited_article(&stranger, &foreign, &grant).is_err());
    assert!(a.hold_article(&user, &invite, id).is_err());
    a.hold_article(&root, &invite, id).unwrap();
    assert!(a.invited_article(&user, &invite, &grant).is_err());
    assert!(a.preview_article(&user, &invite, id).is_err());
    let next = post(&mut a, &user, 1, "Next", "text");
    let p = a.preview_article(&user, &invite, next).unwrap();
    let grant = a.consent_article(&user, &invite, p).unwrap();
    assert!(a.remove_invitation(&user, &invite).is_err());
    assert!(a.remove_invitation(&root, &foreign).is_err());
    a.remove_invitation(&root, &invite).unwrap();
    assert!(a.invited_article(&user, &invite, &grant).is_err());
    let new = a.invite_room(&root, 1, "harbor", PEER).unwrap();
    assert!(a.invited_article(&user, &new, &grant).is_err());
    assert!(a.preview_article(&user, &new, next).is_err());
    let current = post(&mut a, &user, 1, "New", "new post");
    assert!(a.preview_article(&user, &invite, current).is_err());
}

#[test]
fn rechecks_content_and_both_epochs_before_consent_and_every_retry() {
    let (dir, mut b, root, author) = board();
    let invite = b.invite_room(&root, 1, "harbor", PEER).unwrap();
    b.register("pending", SECRET).unwrap();
    let pending = b.authenticate("pending", SECRET).unwrap();
    let id = post(&mut b, &author, 1, "Test", "first");
    assert!(b.preview_article(&pending, &invite, id).is_err());
    let edit = rusqlite::Connection::open(dir.0.join("board/faction.sqlite3")).unwrap();
    let change = |body: &str| {
        assert_eq!(
            edit.execute(
                "UPDATE posts SET body=?1 WHERE id=?2",
                rusqlite::params![body, id]
            )
            .unwrap(),
            1
        );
    };
    let p = b.preview_article(&author, &invite, id).unwrap();
    change("second");
    assert!(b.consent_article(&author, &invite, p).is_err());
    let p = b.preview_article(&author, &invite, id).unwrap();
    let grant = b.consent_article(&author, &invite, p).unwrap();
    change("third");
    assert!(b.invited_article(&author, &invite, &grant).is_err());
    change("second");
    b.invited_article(&author, &invite, &grant).unwrap();
    b.set_status(&root, "private-author", Status::Revoked)
        .unwrap();
    assert!(b.invited_article(&author, &invite, &grant).is_err());
    b.set_status(&root, "private-author", Status::Approved)
        .unwrap();
    let fresh = b.authenticate("private-author", SECRET).unwrap();
    assert!(b.invited_article(&author, &invite, &grant).is_err());
    assert!(b.invited_article(&fresh, &invite, &grant).is_err());
    let p = b.preview_article(&fresh, &invite, id).unwrap();
    let grant = b.consent_article(&fresh, &invite, p).unwrap();
    b.recover_local_sysop("private-root", "new-synthetic-473")
        .unwrap();
    assert!(b.invited_article(&fresh, &invite, &grant).is_err());
    drop(b);
    let mut reopened = Board::open_existing(&dir.0.join("board")).unwrap();
    assert!(reopened.preview_article(&fresh, &invite, id).is_err());
}

#[test]
fn rejects_file_markers_before_mime_encoding_and_unmapped_replies() {
    let (_d, mut b, root, user) = board();
    let invite = b.invite_room(&root, 1, "harbor", PEER).unwrap();
    let folded = format!("{}faction-file:hidden", "x".repeat(70));
    for (subject, body) in [
        ("é faction-file:hidden", "ok"),
        ("folded", folded.as_str()),
        ("body", "FACTION-FILE:secret"),
    ] {
        let id = post(&mut b, &user, 1, subject, body);
        let local = b.room_article(&user, id).unwrap();
        assert!(!local.to_wire().unwrap().contains("faction-file:"));
        assert!(b.preview_article(&user, &invite, id).is_err());
    }
    let parent = post(&mut b, &user, 1, "Parent", "hello");
    let reply = b
        .post(&user, 1, &request_id().unwrap(), "reply", Some(parent))
        .unwrap();
    assert!(b.preview_article(&user, &invite, reply.id).is_err());
    let generated = post(&mut b, &user, 1, "", "generated local number");
    assert!(b.preview_article(&user, &invite, generated).is_err());
}

#[test]
fn bounds_active_grants_and_releases_capacity_on_withdrawal() {
    let (_d, mut b, root, user) = board();
    let invite = b.invite_room(&root, 1, "harbor", PEER).unwrap();
    let mut grants = Vec::new();
    for _ in 0..16 {
        let id = post(&mut b, &user, 1, "Subject", &"=".repeat(1024));
        let preview = b.preview_article(&user, &invite, id).unwrap();
        grants.push((id, b.consent_article(&user, &invite, preview).unwrap()));
    }
    let id = post(&mut b, &user, 1, "Next", "beyond grant limit");
    let preview = b.preview_article(&user, &invite, id).unwrap();
    assert!(b.consent_article(&user, &invite, preview).is_err());
    b.withdraw_article(&user, &invite, grants[0].0).unwrap();
    let preview = b.preview_article(&user, &invite, id).unwrap();
    b.consent_article(&user, &invite, preview).unwrap();
    assert!(b.invited_article(&user, &invite, &grants[0].1).is_err());
}

#[test]
fn consent_stays_with_the_original_author_even_if_stored_ownership_changes() {
    let (dir, mut b, root, author) = board();
    b.register("second", SECRET).unwrap();
    b.set_status(&root, "second", Status::Approved).unwrap();
    let second = b.authenticate("second", SECRET).unwrap();
    let invite = b.invite_room(&root, 1, "harbor", PEER).unwrap();
    let id = post(&mut b, &author, 1, "Subject", "same content");
    let preview = b.preview_article(&author, &invite, id).unwrap();
    let grant = b.consent_article(&author, &invite, preview).unwrap();
    let edit = rusqlite::Connection::open(dir.0.join("board/faction.sqlite3")).unwrap();
    assert_eq!(
        edit.execute(
            "UPDATE posts SET author_id=(SELECT id FROM members WHERE handle='second') WHERE id=?1",
            [id]
        )
        .unwrap(),
        1
    );
    assert!(b.invited_article(&author, &invite, &grant).is_err());
    assert!(b.invited_article(&second, &invite, &grant).is_err());
}
