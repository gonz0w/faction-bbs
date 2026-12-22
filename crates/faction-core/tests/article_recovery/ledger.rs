//! Single-generation test store. The reader supplies a trusted binding and a
//! current checkpoint independently of both the article and the database.
use faction_articles::Article;
use rusqlite::{Connection, OpenFlags, Transaction, TransactionBehavior, params};
use std::{
    fs,
    os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    path::Path,
};

const MAX_SEEN: u32 = 16;
const WINDOW: u32 = 4;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Binding {
    pub local: [u8; 16],
    pub peer: [u8; 16],
    pub room: u32,
    pub generation: [u8; 16],
    pub floor: u32,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Checkpoint {
    pub seen: u32,
    pub hidden: u16,
    pub revision: String,
}

#[derive(Debug, Eq, PartialEq)]
pub enum Decision {
    New,
    Duplicate,
}
#[derive(Debug, Eq, PartialEq)]
pub enum Reject {
    Denied,
    Conflict,
    Order,
    Full,
    State,
}
type Result<T> = std::result::Result<T, Reject>;
impl From<rusqlite::Error> for Reject {
    fn from(_: rusqlite::Error) -> Self {
        Self::State
    }
}

fn id(wire: &str) -> Result<String> {
    if wire.len() > 4096 {
        return Err(Reject::Denied);
    }
    let article = Article::parse(wire.as_bytes()).map_err(|_| Reject::Denied)?;
    let h = article.headers();
    let alias = h
        .message_id
        .strip_prefix('<')
        .and_then(|v| v.strip_suffix("@origin.invalid>"))
        .ok_or(Reject::Denied)?;
    if alias.len() != 32
        || !alias
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        || h.from != format!("author-{alias}@origin.invalid")
        || h.path != "origin.invalid!not-for-mail"
        || h.newsgroups != ["faction.invited"]
        || !h.references.is_empty()
        || [h.subject.as_str(), article.body()]
            .iter()
            .any(|s| s.to_ascii_lowercase().contains("faction-file:"))
        || article.to_wire().map_err(|_| Reject::Denied)? != wire
    {
        return Err(Reject::Denied);
    }
    Ok(h.message_id.clone())
}

pub struct Ledger {
    db: Connection,
    binding: Binding,
    current: Checkpoint,
}

struct Receipt {
    id: String,
    wire: String,
    hidden: bool,
}

// A full scan has a fixed upper bound. Validate order and metadata before
// returning any copy or permitting another mutation.
fn read(db: &Connection, source: Binding, expected: &Checkpoint) -> Result<(String, Vec<Receipt>)> {
    let own: String = db.query_row(
        "SELECT own FROM subscription
         WHERE local=? AND peer=? AND room=? AND generation=? AND floor=? AND revision=?",
        params![
            source.local,
            source.peer,
            source.room,
            source.generation,
            source.floor,
            expected.revision
        ],
        |r| r.get(0),
    )?;
    let mut q = db.prepare("SELECT pos,id,wire,hidden FROM receipts ORDER BY pos LIMIT 17")?;
    let mut rows = q.query([])?;
    let mut entries = Vec::new();
    let mut actual = Checkpoint {
        revision: expected.revision.clone(),
        ..Checkpoint::default()
    };
    while let Some(row) = rows.next()? {
        let pos: u32 = row.get(0)?;
        let entry = Receipt {
            id: row.get(1)?,
            wire: row.get(2)?,
            hidden: row.get(3)?,
        };
        if actual.seen >= MAX_SEEN
            || pos != source.floor + actual.seen + 1
            || entry.id == own
            || id(&entry.wire)? != entry.id
        {
            return Err(Reject::State);
        }
        if entry.hidden {
            actual.hidden |= 1 << actual.seen;
        }
        actual.seen += 1;
        entries.push(entry);
    }
    if &actual != expected {
        return Err(Reject::State);
    }
    Ok((own, entries))
}

fn advance(tx: &Transaction<'_>) -> Result<String> {
    let revision = faction_core::request_id().map_err(|_| Reject::State)?;
    if tx.execute("UPDATE subscription SET revision=?", [&revision])? != 1 {
        return Err(Reject::State);
    }
    Ok(revision)
}

impl Ledger {
    fn open(path: &Path) -> Result<Connection> {
        let db = Connection::open_with_flags(
            path.join("ledger.db"),
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW,
        )?;
        db.execute_batch(
            "PRAGMA page_size=4096; PRAGMA max_page_count=32;
            PRAGMA journal_mode=DELETE; PRAGMA synchronous=FULL; PRAGMA secure_delete=ON;",
        )?;
        let page: u32 = db.query_row("PRAGMA page_size", [], |r| r.get(0))?;
        let cap: u32 = db.query_row("PRAGMA max_page_count", [], |r| r.get(0))?;
        if (page, cap) != (4096, 32) {
            return Err(Reject::State);
        }
        Ok(db)
    }

    // Once only, in a new directory. Neither resume nor retirement can call it.
    pub fn start(path: &Path, binding: Binding, export: &str) -> Result<Self> {
        if binding.peer == binding.local
            || [binding.peer, binding.local, binding.generation].contains(&[0; 16])
            || binding.room == 0
            || binding.floor.checked_add(MAX_SEEN).is_none()
        {
            return Err(Reject::Denied);
        }
        let own = id(export)?;
        fs::DirBuilder::new()
            .mode(0o700)
            .create(path)
            .map_err(|_| Reject::State)?;
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(path.join("ledger.db"))
            .map_err(|_| Reject::State)?;
        let mut db = Self::open(path)?;
        let tx = db.transaction()?;
        tx.execute_batch(
            "CREATE TABLE subscription (
            singleton INTEGER PRIMARY KEY CHECK(singleton=1), local BLOB NOT NULL,
            peer BLOB NOT NULL, room INTEGER NOT NULL, generation BLOB NOT NULL,
            floor INTEGER NOT NULL, own TEXT NOT NULL, revision TEXT NOT NULL);
            CREATE TABLE receipts (pos INTEGER PRIMARY KEY, id TEXT UNIQUE NOT NULL,
            wire TEXT NOT NULL CHECK(length(CAST(wire AS BLOB)) <= 4096),
            hidden INTEGER NOT NULL DEFAULT 0 CHECK(hidden IN (0,1)));",
        )?;
        let revision = faction_core::request_id().map_err(|_| Reject::State)?;
        tx.execute(
            "INSERT INTO subscription VALUES(1,?,?,?,?,?,?,?)",
            params![
                binding.local,
                binding.peer,
                binding.room,
                binding.generation,
                binding.floor,
                own,
                revision
            ],
        )?;
        tx.commit()?;
        Ok(Self {
            db,
            binding,
            current: Checkpoint {
                revision,
                ..Checkpoint::default()
            },
        })
    }

    pub fn resume(path: &Path, binding: Binding, current: Checkpoint) -> Result<Self> {
        let db = Self::open(path)?;
        read(&db, binding, &current)?;
        Ok(Self {
            db,
            binding,
            current,
        })
    }
    pub fn checkpoint(&self) -> Checkpoint {
        self.current.clone()
    }

    pub fn visible(&mut self) -> Result<Vec<String>> {
        let tx = self.db.transaction()?;
        let (_, entries) = read(&tx, self.binding, &self.current)?;
        Ok(entries
            .into_iter()
            .skip(self.current.seen.saturating_sub(WINDOW) as usize)
            .filter(|entry| !entry.hidden)
            .map(|entry| entry.wire)
            .collect())
    }

    // Use a single transaction for the decision and its exact bytes.
    fn stage(
        &mut self,
        source: Binding,
        pos: u32,
        wire: &str,
    ) -> Result<Option<(Transaction<'_>, String)>> {
        if source != self.binding {
            return Err(Reject::Denied);
        }
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let (own, entries) = read(&tx, source, &self.current)?;
        let incoming = id(wire)?;
        if incoming == own {
            return Err(Reject::Denied);
        }
        if let Some((index, old)) = entries.iter().enumerate().find(|(_, r)| r.id == incoming) {
            if old.wire != wire {
                return Err(Reject::Conflict);
            }
            if pos != source.floor + index as u32 + 1 {
                return Err(Reject::Order);
            }
            return Ok(None);
        }
        if self.current.seen == MAX_SEEN {
            return Err(Reject::Full);
        }
        if pos != source.floor + self.current.seen + 1 {
            return Err(Reject::Order);
        }
        tx.execute(
            "INSERT INTO receipts(pos,id,wire) VALUES(?,?,?)",
            params![pos, incoming, wire],
        )?;
        let revision = advance(&tx)?;
        Ok(Some((tx, revision)))
    }

    pub fn receive(&mut self, source: Binding, pos: u32, wire: &str) -> Result<Decision> {
        let Some((tx, revision)) = self.stage(source, pos, wire)? else {
            return Ok(Decision::Duplicate);
        };
        tx.commit()?;
        self.current.revision = revision;
        self.current.seen += 1;
        Ok(Decision::New)
    }

    pub fn interrupt(&mut self, source: Binding, pos: u32, wire: &str) -> ! {
        let (tx, _) = self.stage(source, pos, wire).unwrap().unwrap();
        tx.cache_flush().unwrap();
        // Test subprocess only. Do not run drop or let SQLite roll back on close.
        std::process::exit(73)
    }

    pub fn suppress(&mut self, pos: u32) -> Result<()> {
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        read(&tx, self.binding, &self.current)?;
        if tx.execute(
            "UPDATE receipts SET hidden=1 WHERE pos=? AND hidden=0",
            [pos],
        )? != 1
        {
            return Err(Reject::Denied);
        }
        let revision = advance(&tx)?;
        tx.commit()?;
        self.current.revision = revision;
        self.current.hidden |= 1 << (pos - self.binding.floor - 1);
        Ok(())
    }

    pub fn retire(mut self) -> Result<()> {
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        read(&tx, self.binding, &self.current)?;
        tx.execute_batch("DELETE FROM receipts; DELETE FROM subscription;")?;
        tx.commit()?;
        Ok(())
    }
}
