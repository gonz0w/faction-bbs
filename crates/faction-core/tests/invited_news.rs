//! Bounded research model, deliberately outside production. Rust performs no networking.
#[path = "invited_news/model.rs"]
mod model;

use faction_articles::Article;
use faction_core::{PostDraft, Status, request_id};
use model::{Import, MAX_REPLICA, MAX_SEEN, Node, Side};
use std::{
    fs,
    os::unix::fs::{DirBuilderExt, MetadataExt},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

pub const OWNER_SUBJECT: &str = "Invited owner specimen";
pub const OWNER_BODY: &str = "Consented synthetic owner post.\n.dot-stuff sentinel owner\n";
pub const SUBSCRIBER_SUBJECT: &str = "Invited subscriber specimen";
pub const SUBSCRIBER_BODY: &str =
    "Consented synthetic subscriber reply.\n.dot-stuff sentinel subscriber\n";
pub const OWNER_ID: &str = "<invited-owner-101@owner.invalid>";
pub const SUBSCRIBER_ID: &str = "<invited-subscriber-101@subscriber.invalid>";

struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("news101-{}", request_id().unwrap()));
        fs::DirBuilder::new().mode(0o700).create(&path).unwrap();
        fs::write(path.join("OWNED"), b"owned synthetic news fixture\n").unwrap();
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
struct Fixture {
    node: Node,
    _dir: Temp,
}
impl Fixture {
    fn new(side: Side) -> Self {
        let dir = Temp::new();
        Self {
            node: Node::new(&dir.0, side),
            _dir: dir,
        }
    }
}
fn post(n: &mut Node, room: i64, subject: &str, body: &str) -> i64 {
    n.board
        .post_article(
            &n.member,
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
fn post_shared(n: &mut Node, subject: &str, body: &str) -> i64 {
    let room = n.shared;
    post(n, room, subject, body)
}
fn post_private(n: &mut Node, subject: &str, body: &str) -> i64 {
    let room = n.private;
    post(n, room, subject, body)
}
fn authorize(n: &mut Node) {
    n.share(true, false).unwrap();
}
fn specimen(n: &mut Node) -> Article {
    let (subject, body, id) = if n.side == Side::Owner {
        (OWNER_SUBJECT, OWNER_BODY, OWNER_ID)
    } else {
        (SUBSCRIBER_SUBJECT, SUBSCRIBER_BODY, SUBSCRIBER_ID)
    };
    let p = post_shared(n, subject, body);
    n.consent_member(p, true).unwrap();
    n.export_member(p, id, &[]).unwrap()
}
fn altered(
    a: &Article,
    edit: impl FnOnce(&mut faction_articles::Headers),
    body: Option<&str>,
) -> String {
    let mut h = a.headers().clone();
    edit(&mut h);
    Article::new(h, body.unwrap_or(a.body()).into())
        .unwrap()
        .to_wire()
        .unwrap()
}

#[test]
fn exact_room_peer_author_post_and_history_consent_gate_real_projection() {
    let mut f = Fixture::new(Side::Owner);
    let n = &mut f.node;
    let p = post_shared(n, OWNER_SUBJECT, OWNER_BODY);
    assert!(n.consent_member(p, true).is_err());
    assert!(n.share_as_member(true, false).is_err());
    n.share(false, false).unwrap();
    assert!(n.consent_member(p, true).is_err());
    authorize(n);
    n.consent_member(p, true).unwrap();
    assert!(
        n.export_member(p, OWNER_ID, &[]).is_err(),
        "pre-consent history is fenced"
    );
    n.share(true, true).unwrap();
    let a = n.export_member(p, OWNER_ID, &[]).unwrap();
    let projected = n.board.room_article(&n.member, p).unwrap();
    assert_eq!(a.body(), projected.body());
    assert_eq!(a.headers().subject, projected.headers().subject);
    assert_eq!(a.headers().date, projected.headers().date);
    assert_eq!(a.headers().newsgroups, vec!["faction.invited"]);
    let private = post_private(n, "PRIVATE101", "PRIVATE101 local-only content");
    assert!(n.consent_member(private, true).is_err());
    assert!(
        n.export_member(private, "<private@owner.invalid>", &[])
            .is_err()
    );
    let other = n
        .board
        .post_article(
            &n.root,
            n.shared,
            &request_id().unwrap(),
            PostDraft {
                subject: "different author",
                body: "unconsented sysop post",
                reply_to: None,
            },
        )
        .unwrap();
    assert!(n.consent_member(other.id, true).is_err());
    assert!(
        n.export_member(other.id, "<other@owner.invalid>", &[])
            .is_err()
    );
    assert!(
        n.export_member(n.old, "<old@owner.invalid>", &[]).is_err(),
        "history also needs exact post consent"
    );
    let wire = a.to_wire().unwrap();
    for forbidden in [
        "PRIVATE101",
        "private-local",
        "shared-local",
        "local-author",
        "local-sysop",
        "faction.local",
        "faction-file:",
        n.path.to_str().unwrap(),
    ] {
        assert!(!wire.contains(forbidden));
    }
    assert_eq!(
        n.board.posts(&n.member, n.private, 0).unwrap()[0].body,
        "PRIVATE101 local-only content"
    );
}

#[test]
fn current_approval_withdrawal_revocation_and_local_moderation_are_enforced() {
    let mut f = Fixture::new(Side::Owner);
    let n = &mut f.node;
    authorize(n);
    let a = specimen(n);
    let p = n.last_local;
    n.consent_member(p, false).unwrap();
    assert!(n.export_member(p, OWNER_ID, &[]).is_err());
    n.consent_member(p, true).unwrap();
    assert!(n.moderate_as_member(p).is_err());
    n.moderate(p).unwrap();
    assert!(n.export_member(p, OWNER_ID, &[]).is_err());
    let fresh = post_shared(n, "approved", "another local post");
    n.consent_member(fresh, true).unwrap();
    assert!(n.export_pending(fresh, "<pending@owner.invalid>").is_err());
    n.board
        .set_status(&n.root, "local-author", Status::Revoked)
        .unwrap();
    assert!(
        n.export_member(fresh, "<revoked@owner.invalid>", &[])
            .is_err()
    );
    n.board
        .set_status(&n.root, "local-author", Status::Approved)
        .unwrap();
    assert!(
        n.export_member(fresh, "<stale@owner.invalid>", &[])
            .is_err(),
        "reapproval does not refresh an old session"
    );
    n.refresh_member();
    n.share(false, false).unwrap();
    assert!(
        n.export_member(fresh, "<removed@owner.invalid>", &[])
            .is_err()
    );
    assert_eq!(
        a.body(),
        OWNER_BODY,
        "withdrawal cannot erase an already retained copy"
    );
    assert!(
        n.board.posts(&n.member, n.shared, 0).is_ok(),
        "adapter off keeps local discussion useful"
    );
}

#[test]
fn two_independent_boards_keep_replicas_and_unread_outside_authoritative_storage() {
    let (mut af, mut bf) = (Fixture::new(Side::Owner), Fixture::new(Side::Subscriber));
    let (a, b) = (&mut af.node, &mut bf.node);
    authorize(a);
    authorize(b);
    assert!(b.board.whoami(&a.member).is_err());
    let article = specimen(a);
    let wire = article.to_wire().unwrap();
    assert_eq!(b.receive(&wire), Ok(Import::New));
    assert_eq!(b.receive(&wire), Ok(Import::Duplicate));
    assert_eq!(b.replicas().len(), 1);
    assert_eq!(b.replicas()[0].1, article);
    assert_eq!(a.board.unread_cursor(&a.member, a.shared).unwrap(), 0);
    assert_eq!(b.board.unread_cursor(&b.member, b.shared).unwrap(), 0);
    a.board
        .mark_read(&a.member, a.shared, a.last_local)
        .unwrap();
    b.mark_replica_read(1).unwrap();
    assert_eq!(b.replica_cursor(), 1);
    assert_eq!(b.board.unread_cursor(&b.member, b.shared).unwrap(), 0);
    assert_eq!(
        b.board.posts(&b.member, b.shared, 0).unwrap().len(),
        1,
        "remote article is not a local post"
    );
    let reply = post_shared(b, SUBSCRIBER_SUBJECT, SUBSCRIBER_BODY);
    b.consent_member(reply, true).unwrap();
    let r = b.export_member(reply, SUBSCRIBER_ID, &[OWNER_ID]).unwrap();
    assert_eq!(a.receive(&r.to_wire().unwrap()), Ok(Import::New));
    assert_eq!(r.headers().references, vec![OWNER_ID]);
    assert_eq!(a.replicas()[0].1.body(), SUBSCRIBER_BODY);
    assert!(b.remove_replica_as_member(OWNER_ID).is_err());
    b.remove_replica(OWNER_ID).unwrap();
    assert!(b.replicas().is_empty());
    assert_eq!(
        b.receive(&wire),
        Ok(Import::Duplicate),
        "removal keeps replay tombstone"
    );
    b.share(false, false).unwrap();
    assert!(b.receive(&wire).is_err());
    assert!(b.board.posts(&b.member, b.shared, 0).is_ok());
}

#[test]
fn hostile_headers_groups_paths_foreign_references_conflicts_and_loops_fail_closed() {
    let (mut af, mut bf) = (Fixture::new(Side::Owner), Fixture::new(Side::Subscriber));
    let (a, b) = (&mut af.node, &mut bf.node);
    authorize(a);
    authorize(b);
    let article = specimen(a);
    let wire = article.to_wire().unwrap();
    for line in [
        "Approved: local-sysop",
        "Control: cancel <target@owner.invalid>",
        "Supersedes: <target@owner.invalid>",
        "X-Account: local-sysop",
        "Injection-Info: private-host",
        "Newsgroups: faction.invited",
    ] {
        assert!(
            b.receive(&wire.replacen("\r\n", &format!("\r\n{line}\r\n"), 1))
                .is_err(),
            "{line}"
        );
    }
    for bad in [
        altered(
            &article,
            |h| h.newsgroups = vec!["faction.private".into()],
            None,
        ),
        altered(
            &article,
            |h| h.newsgroups.push("faction.other".into()),
            None,
        ),
        altered(
            &article,
            |h| h.path = "subscriber.invalid!owner.invalid!not-for-mail".into(),
            None,
        ),
        altered(
            &article,
            |h| h.path = "foreign.invalid!not-for-mail".into(),
            None,
        ),
        altered(
            &article,
            |h| h.from = "local-sysop@owner.invalid".into(),
            None,
        ),
        altered(
            &article,
            |h| h.message_id = "<foreign@foreign.invalid>".into(),
            None,
        ),
        altered(
            &article,
            |h| h.references = vec!["<foreign@owner.invalid>".into()],
            None,
        ),
        altered(&article, |_| {}, Some("faction-file:PRIVATE101/hidden")),
        wire.replace(OWNER_SUBJECT, "bad\x1b[2J"),
        wire.replace("\r\n", "\n"),
    ] {
        assert!(b.receive(&bad).is_err());
    }
    assert!(a.receive(&wire).is_err(), "own-path loop");
    assert!(b.replicas().is_empty());
    assert_eq!(b.receive(&wire), Ok(Import::New));
    let conflict = altered(&article, |h| h.subject = "changed".into(), None);
    assert!(b.receive(&conflict).is_err());
    assert_eq!(b.replicas()[0].1, article);
    b.board
        .set_status(&b.root, "local-author", Status::Revoked)
        .unwrap();
    assert!(
        b.receive(&wire).is_err(),
        "current local approval required even for replay"
    );
}

#[test]
fn bounded_chronological_replica_retains_dedup_state_and_refuses_overflow() {
    let (mut af, mut bf) = (Fixture::new(Side::Owner), Fixture::new(Side::Subscriber));
    let (a, b) = (&mut af.node, &mut bf.node);
    authorize(a);
    authorize(b);
    let mut first = String::new();
    for i in 0..MAX_SEEN {
        let p = post_shared(a, "bounded", &format!("post {i}"));
        a.consent_member(p, true).unwrap();
        let wire = a
            .export_member(p, &format!("<bounded-{i}@owner.invalid>"), &[])
            .unwrap()
            .to_wire()
            .unwrap();
        if i == 0 {
            first = wire.clone();
        }
        assert_eq!(b.receive(&wire), Ok(Import::New));
    }
    assert_eq!(b.replicas().len(), MAX_REPLICA);
    for rows in b.replicas().windows(2) {
        assert!(rows[0].0 < rows[1].0);
    }
    assert_eq!(
        b.replicas().last().unwrap().1.body(),
        format!("post {}", MAX_SEEN - 1)
    );
    assert_eq!(
        b.receive(&first),
        Ok(Import::Duplicate),
        "eviction never permits old duplicate reinsertion"
    );
    let overflow = altered(
        &Article::parse(first.as_bytes()).unwrap(),
        |h| h.message_id = "<overflow@owner.invalid>".into(),
        None,
    );
    assert!(b.receive(&overflow).is_err());
    assert_eq!(b.replicas().len(), MAX_REPLICA);
    assert!(b.mark_replica_read(MAX_SEEN as u64 + 1).is_err());
    assert_eq!(b.board.posts(&b.member, b.shared, 0).unwrap().len(), 1);
}

fn wait_article(root: &Path, name: &str) -> String {
    let path = root.join(name);
    let deadline = Instant::now() + Duration::from_secs(35);
    loop {
        match fs::symlink_metadata(&path) {
            Ok(meta) => {
                assert!(
                    meta.is_file()
                        && meta.mode() & 0o077 == 0
                        && meta.uid() == rustix::process::geteuid().as_raw()
                );
                assert!(meta.len() <= 4096);
                return fs::read_to_string(path).unwrap();
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            Err(e) => panic!("article delivery failed: {e}"),
        }
        assert!(Instant::now() < deadline, "timed out waiting for {name}");
        std::thread::sleep(Duration::from_millis(25));
    }
}
fn offer(root: &Path, a: &Article) {
    use std::io::Write;
    let tmp = root.join("offer.article.tmp");
    let mut file = fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&tmp)
        .unwrap();
    file.write_all(a.to_wire().unwrap().as_bytes()).unwrap();
    file.sync_all().unwrap();
    fs::rename(tmp, root.join("offer.article")).unwrap();
}
fn assert_specimen(a: &Article, side: Side) {
    let (id, subject, body, from, path) = if side == Side::Owner {
        (
            OWNER_ID,
            OWNER_SUBJECT,
            OWNER_BODY,
            "specimen@owner.invalid",
            "owner.invalid!not-for-mail",
        )
    } else {
        (
            SUBSCRIBER_ID,
            SUBSCRIBER_SUBJECT,
            SUBSCRIBER_BODY,
            "specimen@subscriber.invalid",
            "subscriber.invalid!not-for-mail",
        )
    };
    assert_eq!(a.headers().message_id, id);
    assert_eq!(a.headers().subject, subject);
    assert_eq!(a.body(), body);
    assert_eq!(a.headers().from, from);
    assert_eq!(a.headers().path, path);
    assert_eq!(a.headers().newsgroups, vec!["faction.invited"]);
    assert_eq!(
        a.headers().references,
        if side == Side::Owner {
            vec![]
        } else {
            vec![OWNER_ID]
        }
    );
}

/// Launched exactly once in each of two processes by the independent TLS NNTP driver.
#[test]
#[ignore = "requires two private board processes and the separately owned NNTP/TLS driver"]
fn board_peer() {
    static ONCE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    assert!(!ONCE.swap(true, std::sync::atomic::Ordering::SeqCst));
    let path = PathBuf::from(std::env::var_os("FACTION_NEWS_NODE").expect("private node path"));
    assert!(path.is_absolute());
    let meta = fs::symlink_metadata(&path).unwrap();
    assert!(
        meta.is_dir()
            && meta.mode() & 0o777 == 0o700
            && meta.uid() == rustix::process::geteuid().as_raw()
    );
    let side = match std::env::var("FACTION_NEWS_SIDE").unwrap().as_str() {
        "owner" => Side::Owner,
        "subscriber" => Side::Subscriber,
        _ => panic!("invalid node side"),
    };
    let mut n = Node::new(&path, side);
    authorize(&mut n);
    let private = post_private(&mut n, "PRIVATE101", "PRIVATE101 local-only control");
    assert!(n.consent_member(private, true).is_err());
    if side == Side::Owner {
        let a = specimen(&mut n);
        assert_specimen(&a, Side::Owner);
        offer(&path, &a);
    }
    let incoming = wait_article(&path, "incoming.article");
    assert_eq!(n.receive(&incoming), Ok(Import::New));
    let received = Article::parse(incoming.as_bytes()).unwrap();
    assert_specimen(
        &received,
        if side == Side::Owner {
            Side::Subscriber
        } else {
            Side::Owner
        },
    );
    if side == Side::Subscriber {
        let p = post_shared(&mut n, SUBSCRIBER_SUBJECT, SUBSCRIBER_BODY);
        n.consent_member(p, true).unwrap();
        let a = n.export_member(p, SUBSCRIBER_ID, &[OWNER_ID]).unwrap();
        assert_specimen(&a, Side::Subscriber);
        offer(&path, &a);
    }
    let count = n.board.posts(&n.member, n.shared, 0).unwrap().len();
    let replay = wait_article(&path, "replay.article");
    assert_eq!(replay, incoming);
    assert_eq!(n.receive(&replay), Ok(Import::Duplicate));
    assert_eq!(n.replicas().len(), 1);
    assert_eq!(n.board.posts(&n.member, n.shared, 0).unwrap().len(), count);
    assert_eq!(n.board.unread_cursor(&n.member, n.shared).unwrap(), 0);
    println!(
        "board_peer {:?}: real local projection, referenced exchange, replay dedup, local-only privacy and unchanged authoritative posts/unread passed",
        side
    );
}

#[test]
fn encoded_subject_and_folded_body_cannot_hide_file_markers() {
    let (mut af, mut bf) = (Fixture::new(Side::Owner), Fixture::new(Side::Subscriber));
    let (a, b) = (&mut af.node, &mut bf.node);
    authorize(a);
    authorize(b);
    let folded = format!("{}faction-file:local", "x".repeat(72));
    let subject = "Café faction-file:local";
    let clean = specimen(a);
    let incoming = altered(&clean, |h| h.subject = subject.into(), None);
    assert!(!incoming.contains("faction-file:"));
    let inbound_denied = b.receive(&incoming).is_err();
    let p = post_shared(a, "plain", &folded);
    a.consent_member(p, true).unwrap();
    let outbound_denied = a.export_member(p, "<fold@owner.invalid>", &[]).is_err();
    let q = post_shared(a, subject, "plain");
    a.consent_member(q, true).unwrap();
    let subject_denied = a.export_member(q, "<encoded@owner.invalid>", &[]).is_err();
    assert_eq!([inbound_denied, outbound_denied, subject_denied], [true; 3]);
    assert!(b.replicas().is_empty());
}
