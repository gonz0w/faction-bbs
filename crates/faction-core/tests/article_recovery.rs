//! #509: isolated receipt and restart experiment, no product storage.
#[path = "article_recovery/ledger.rs"]
mod ledger;
use faction_articles::Article;
use faction_core::{Board, PostDraft, Session, Status, article_consent::Invitation, request_id};
use ledger::{Binding, Decision, Ledger, Reject};
use std::{
    fs,
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
};

const LOCAL: [u8; 16] = [0xab; 16];
const PEER: [u8; 16] = [0xcd; 16];
const SOURCE: Binding = Binding {
    local: LOCAL,
    peer: PEER,
    room: 1,
    generation: [0x77; 16],
    floor: 40,
};

struct Owned(PathBuf);
impl Owned {
    fn new() -> Self {
        let dir = std::env::temp_dir()
            .canonicalize()
            .unwrap()
            .join(format!("faction509-OWNED-{}", request_id().unwrap()));
        fs::DirBuilder::new().mode(0o700).create(&dir).unwrap();
        fs::write(dir.join("OWNED"), b"509").unwrap();
        Self(dir)
    }
}
impl Drop for Owned {
    fn drop(&mut self) {
        assert_eq!(fs::read(self.0.join("OWNED")).unwrap(), b"509");
        fs::remove_dir_all(&self.0).unwrap();
        assert!(!self.0.exists());
    }
}

struct Publisher {
    board: Board,
    author: Session,
    invitation: Invitation,
}

impl Publisher {
    fn new(path: &Path, recipient: [u8; 16]) -> Self {
        let mut board = Board::open(path).unwrap();
        let pass = request_id().unwrap();
        board.bootstrap("sysop", &pass).unwrap();
        let root = board.authenticate("sysop", &pass).unwrap();
        board.register("raven", &pass).unwrap();
        board.set_status(&root, "raven", Status::Approved).unwrap();
        let author = board.authenticate("raven", &pass).unwrap();
        let invitation = board.invite_room(&root, 1, "harbor", recipient).unwrap();
        Self {
            board,
            author,
            invitation,
        }
    }
    fn post(&mut self, body: &str) -> i64 {
        self.board
            .post_article(
                &self.author,
                1,
                &request_id().unwrap(),
                PostDraft {
                    subject: "Night café",
                    body,
                    reply_to: None,
                },
            )
            .unwrap()
            .id
    }
    fn publish(&mut self, body: &str) -> String {
        let id = self.post(body);
        let p = self
            .board
            .preview_article(&self.author, &self.invitation, id)
            .unwrap();
        let expected = Article::new(p.headers().clone(), p.body().into()).unwrap();
        let consent = self
            .board
            .consent_article(&self.author, &self.invitation, p)
            .unwrap();
        let wire = self
            .board
            .invited_article(&self.author, &self.invitation, &consent)
            .unwrap();
        assert_eq!(wire, expected.to_wire().unwrap());
        wire
    }
}

#[test]
fn exact_receipt_and_conflict_survive_reopen_and_moderation() {
    let dir = Owned::new();
    let mut publisher = Publisher::new(&dir.0.join("sender"), LOCAL);
    let mut local = Publisher::new(&dir.0.join("reader"), PEER);
    let own = local.publish("own export");
    let read = local.board.posts(&local.author, 1, 0).unwrap()[0].id;
    local.board.mark_read(&local.author, 1, read).unwrap();
    local.post("pending local");
    let rooms = local.board.rooms(&local.author).unwrap();
    let posts = local.board.posts(&local.author, 1, 0).unwrap();
    assert_eq!(rooms[0].unread, 1);
    let wire = publisher.publish("Café  with spaces \nsecond line\n");
    let article = Article::parse(wire.as_bytes()).unwrap();
    let changed = Article::new(article.headers().clone(), "changed".into())
        .unwrap()
        .to_wire()
        .unwrap();
    let path = dir.0.join("receipts");
    let mut store = Ledger::start(&path, SOURCE, &own).unwrap();
    assert_eq!(store.receive(SOURCE, 41, &own), Err(Reject::Denied));
    assert_eq!(store.receive(SOURCE, 41, &wire), Ok(Decision::New));
    for pass in 0..3 {
        if pass > 0 {
            let current = store.checkpoint();
            drop(store);
            store = Ledger::resume(&path, SOURCE, current).unwrap();
        }
        assert_eq!(store.receive(SOURCE, 41, &wire), Ok(Decision::Duplicate));
        assert_eq!(store.receive(SOURCE, 41, &changed), Err(Reject::Conflict));
        assert_eq!(store.receive(SOURCE, 42, &own), Err(Reject::Denied));
        if pass < 2 {
            assert_eq!(store.visible().unwrap(), [wire.as_str()]);
        } else {
            assert!(store.visible().unwrap().is_empty());
        }
        if pass == 1 {
            store.suppress(41).unwrap();
            assert!(store.visible().unwrap().is_empty());
            assert_eq!(store.receive(SOURCE, 41, &wire), Ok(Decision::Duplicate));
        }
    }
    assert_eq!(local.board.posts(&local.author, 1, 0).unwrap(), posts);
    assert_eq!(local.board.rooms(&local.author).unwrap(), rooms);
}

fn fixture(dir: &Owned) -> (Publisher, Ledger) {
    let mut local = Publisher::new(&dir.0.join("reader"), PEER);
    let own = local.publish("own export");
    let store = Ledger::start(&dir.0.join("receipts"), SOURCE, &own).unwrap();
    (Publisher::new(&dir.0.join("sender"), LOCAL), store)
}

#[test]
fn no_alias_authority_backfill_or_rebinding() {
    let dir = Owned::new();
    let (mut p, mut store) = fixture(&dir);
    let wire = p.publish("original");
    let a = Article::parse(wire.as_bytes()).unwrap();
    let path = dir.0.join("receipts");
    let empty = store.checkpoint();
    for other in [
        Binding {
            peer: [1; 16],
            ..SOURCE
        },
        Binding {
            peer: LOCAL,
            ..SOURCE
        },
        Binding {
            local: [2; 16],
            ..SOURCE
        },
        Binding {
            generation: [3; 16],
            ..SOURCE
        },
        Binding {
            floor: 41,
            ..SOURCE
        },
        Binding { room: 2, ..SOURCE },
    ] {
        assert_eq!(store.receive(other, 41, &wire), Err(Reject::Denied));
        assert!(Ledger::resume(&path, other, empty.clone()).is_err());
    }
    for pos in [0, 39, 40, 42, u32::MAX] {
        assert_eq!(store.receive(SOURCE, pos, &wire), Err(Reject::Order));
    }
    let mut bad = vec![
        String::new(),
        "x".repeat(4097),
        wire.replace("\r\n", "\n"),
        Article::new(a.headers().clone(), "FaCtIoN-FiLe:42".into())
            .unwrap()
            .to_wire()
            .unwrap(),
    ];
    for field in 0..6 {
        let mut h = a.headers().clone();
        match field {
            0 => h.path = "other.invalid!not-for-mail".into(),
            1 => h.from = "other@origin.invalid".into(),
            2 => h.newsgroups = vec!["faction.private".into()],
            3 => h.references.push("<parent@origin.invalid>".into()),
            4 => h.subject = "Café faction-file:7".into(),
            _ => h.message_id = "<foreign@owner.invalid>".into(),
        }
        bad.push(Article::new(h, a.body().into()).unwrap().to_wire().unwrap());
    }
    for candidate in bad {
        assert_eq!(store.receive(SOURCE, 41, &candidate), Err(Reject::Denied));
    }
    assert_eq!(store.checkpoint(), empty);
    assert_eq!(store.receive(SOURCE, 41, &wire), Ok(Decision::New));
    assert_eq!(store.receive(SOURCE, 42, &wire), Err(Reject::Order));
    assert_eq!(
        store.receive(SOURCE, 41, &p.publish("different")),
        Err(Reject::Order)
    );
    assert!(Ledger::resume(&path, SOURCE, empty).is_err());
    let current = store.checkpoint();
    store.retire().unwrap();
    let retired = rusqlite::Connection::open_with_flags(
        path.join("ledger.db"),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .unwrap();
    assert_eq!(
        retired
            .query_row(
                "SELECT (SELECT count(*) FROM receipts) + (SELECT count(*) FROM subscription)",
                [],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
        0
    );
    drop(retired);
    assert!(Ledger::resume(&path, SOURCE, current).is_err());
    assert!(Ledger::start(&path, SOURCE, &wire).is_err());
}

#[test]
fn full_ledger_never_forgets_an_evicted_or_suppressed_id() {
    let dir = Owned::new();
    let (mut p, mut store) = fixture(&dir);
    let mut wires = Vec::new();
    for n in 41..=56 {
        let wire = p.publish(&format!("article {n} {}", "é".repeat(480)));
        assert_eq!(store.receive(SOURCE, n, &wire), Ok(Decision::New));
        wires.push(wire);
    }
    assert_eq!(store.visible().unwrap(), wires[12..]);
    store.suppress(56).unwrap();
    // Free a sender grant only. It must not make space in the receipt ledger.
    let first = p.board.posts(&p.author, 1, 0).unwrap()[0].id;
    p.board
        .withdraw_article(&p.author, &p.invitation, first)
        .unwrap();
    let extra = p.publish("seventeenth");
    let current = store.checkpoint();
    drop(store);
    let path = dir.0.join("receipts");
    let mut store = Ledger::resume(&path, SOURCE, current.clone()).unwrap();
    assert_eq!(store.receive(SOURCE, 57, &extra), Err(Reject::Full));
    for (i, wire) in wires.iter().enumerate() {
        assert_eq!(
            store.receive(SOURCE, 41 + i as u32, wire),
            Ok(Decision::Duplicate)
        );
    }
    assert_eq!(store.visible().unwrap(), wires[12..15]);
    assert_eq!(store.checkpoint(), current);
    let bytes = fs::metadata(path.join("ledger.db")).unwrap().len();
    assert!(bytes <= 131072);
    println!(
        "16 receipts, {} wire bytes, {bytes} database bytes",
        wires.iter().map(String::len).sum::<usize>()
    );
}

#[test]
fn lost_replaced_or_incomplete_state_never_creates_an_empty_subscription() {
    let dir = Owned::new();
    let (mut p, mut store) = fixture(&dir);
    let wire = p.publish("first");
    let path = dir.0.join("receipts");
    let db = path.join("ledger.db");
    let initial = store.checkpoint();
    let before = fs::read(&db).unwrap();
    assert_eq!(store.receive(SOURCE, 41, &wire), Ok(Decision::New));
    let current = store.checkpoint();
    drop(store);
    let good = fs::read(&db).unwrap();
    fs::remove_file(&db).unwrap();
    assert!(Ledger::resume(&path, SOURCE, current.clone()).is_err());
    assert!(!db.exists());
    assert!(Ledger::start(&path, SOURCE, &wire).is_err());
    for bytes in [before.as_slice(), &good[..512], b"broken"] {
        fs::write(&db, bytes).unwrap();
        assert!(Ledger::resume(&path, SOURCE, current.clone()).is_err());
    }
    // Restore the empty snapshot and advance it along a different history.
    // Matching the count and moderation mask alone cannot identify the commit.
    fs::write(&db, &before).unwrap();
    let mut fork = Ledger::resume(&path, SOURCE, initial).unwrap();
    assert_eq!(
        fork.receive(SOURCE, 41, &p.publish("alternate")),
        Ok(Decision::New)
    );
    drop(fork);
    assert!(
        Ledger::resume(&path, SOURCE, current.clone()).is_err(),
        "accepted another history"
    );
    fs::write(&db, &good).unwrap();
    let mut again = Ledger::resume(&path, SOURCE, current).unwrap();
    assert_eq!(again.receive(SOURCE, 41, &wire), Ok(Decision::Duplicate));
}

#[test]
fn interrupted_receipt_reopens_at_the_last_commit() {
    const CHILD: &str = "FACTION509_INTERRUPTED_RECEIPT";
    if std::env::var_os(CHILD).is_some() {
        let root = std::env::current_dir().unwrap();
        assert!(
            root.file_name()
                .unwrap()
                .to_str()
                .unwrap()
                .starts_with("faction509-OWNED-")
        );
        assert_eq!(fs::read(root.join("OWNED")).unwrap(), b"509");
        let mut publisher = Publisher::new(&root.join("sender"), LOCAL);
        let mut local = Publisher::new(&root.join("reader"), PEER);
        let mut store =
            Ledger::start(&root.join("receipts"), SOURCE, &local.publish("own")).unwrap();
        let first = publisher.publish("first");
        let second = publisher.publish("second");
        assert_eq!(store.receive(SOURCE, 41, &first), Ok(Decision::New));
        fs::write("revision", store.checkpoint().revision).unwrap();
        fs::write("first", first).unwrap();
        fs::write("second", &second).unwrap();
        store.interrupt(SOURCE, 42, &second);
    }
    let dir = Owned::new();
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "interrupted_receipt_reopens_at_the_last_commit"])
        .current_dir(&dir.0)
        .env(CHILD, "1")
        .status()
        .unwrap();
    assert_eq!(status.code(), Some(73));
    let path = dir.0.join("receipts");
    assert!(fs::metadata(path.join("ledger.db-journal")).unwrap().len() > 512);
    let first = fs::read_to_string(dir.0.join("first")).unwrap();
    let second = fs::read_to_string(dir.0.join("second")).unwrap();
    let mut store = Ledger::resume(
        &path,
        SOURCE,
        ledger::Checkpoint {
            seen: 1,
            hidden: 0,
            revision: fs::read_to_string(dir.0.join("revision")).unwrap(),
        },
    )
    .unwrap();
    assert_eq!(store.visible().unwrap(), [first.as_str()]);
    assert_eq!(store.receive(SOURCE, 41, &first), Ok(Decision::Duplicate));
    assert_eq!(store.receive(SOURCE, 42, &second), Ok(Decision::New));
    assert_eq!(store.receive(SOURCE, 42, &second), Ok(Decision::Duplicate));
    assert!(!path.join("ledger.db-journal").exists());
}
