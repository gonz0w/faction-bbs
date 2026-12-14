//! Research-only policy, projection and bounded replicas. No network or authoritative import.
//! A configured peer vouches for its reserved alias; this does not attest a person.
use faction_articles::{Article, IdentityMatch};
use faction_core::{Board, Post, PostDraft, Role, Session, Status, request_id};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
};

pub const MAX_REPLICA: usize = 4;
pub const MAX_SEEN: usize = 16;
const MAX_WIRE: usize = 4096;
type Result<T> = std::result::Result<T, &'static str>;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Owner,
    Subscriber,
}
impl Side {
    fn domain(self) -> &'static str {
        match self {
            Self::Owner => "owner.invalid",
            Self::Subscriber => "subscriber.invalid",
        }
    }
    fn other(self) -> Self {
        match self {
            Self::Owner => Self::Subscriber,
            Self::Subscriber => Self::Owner,
        }
    }
}
#[derive(Debug, PartialEq, Eq)]
pub enum Import {
    New,
    Duplicate,
}

pub struct Node {
    pub board: Board,
    pub root: Session,
    pub member: Session,
    pending: Session,
    pub side: Side,
    pub path: PathBuf,
    pub shared: i64,
    pub private: i64,
    pub old: i64,
    pub last_local: i64,
    secret: String,
    peer: bool,
    history: bool,
    fence: i64,
    grants: HashSet<i64>,
    denied: HashSet<i64>,
    exported: HashMap<i64, Article>,
    seen: HashMap<String, Article>,
    replica: Vec<(u64, Article)>,
    sequence: u64,
    cursor: u64,
}
impl Node {
    pub fn new(path: &Path, side: Side) -> Self {
        let mut board = Board::open(&path.join("board")).unwrap();
        let secret = request_id().unwrap();
        board.bootstrap("local-sysop", &secret).unwrap();
        let root = board.authenticate("local-sysop", &secret).unwrap();
        board.register("local-author", &secret).unwrap();
        let before = board.authenticate("local-author", &secret).unwrap();
        assert!(
            board.rooms(&before).is_err(),
            "pending account has no room access"
        );
        board
            .set_status(&root, "local-author", Status::Approved)
            .unwrap();
        let member = board.authenticate("local-author", &secret).unwrap();
        board.register("local-pending", &secret).unwrap();
        let pending = board.authenticate("local-pending", &secret).unwrap();
        let private = board
            .create_room(&root, "private-local", "PRIVATE101 local-only room")
            .unwrap();
        let shared = board
            .create_room(&root, "shared-local", "Explicitly consented room")
            .unwrap();
        let old = board
            .post_article(
                &member,
                shared,
                &request_id().unwrap(),
                PostDraft {
                    subject: "Pre-consent history",
                    body: "Historical local content is not automatically shared",
                    reply_to: None,
                },
            )
            .unwrap()
            .id;
        Self {
            board,
            root,
            member,
            pending,
            side,
            path: path.into(),
            shared,
            private,
            old,
            last_local: old,
            secret,
            peer: false,
            history: false,
            fence: old,
            grants: HashSet::new(),
            denied: HashSet::new(),
            exported: HashMap::new(),
            seen: HashMap::new(),
            replica: Vec::new(),
            sequence: 0,
            cursor: 0,
        }
    }
    fn admin(&mut self, member: bool) -> Result<()> {
        let s = if member { &self.member } else { &self.root };
        let m = self.board.whoami(s).map_err(|_| "stale administrator")?;
        if m.status != Status::Approved || m.role != Role::Sysop {
            return Err("local sysop required");
        }
        Ok(())
    }
    fn current(&mut self) -> Result<()> {
        if !self.peer {
            return Err("room/peer subscription disabled");
        }
        let m = self
            .board
            .whoami(&self.member)
            .map_err(|_| "stale author session")?;
        if m.status != Status::Approved {
            return Err("local approval required");
        }
        Ok(())
    }
    fn share_as(&mut self, member: bool, peer: bool, history: bool) -> Result<()> {
        self.admin(member)?;
        // New subscriptions begin at the current local chronological fence.
        if peer && !self.peer {
            let mut after = 0;
            for _ in 0..64 {
                let page = self
                    .board
                    .posts(&self.root, self.shared, after)
                    .map_err(|_| "room unavailable")?;
                if page.is_empty() {
                    self.fence = after;
                    break;
                }
                after = page.last().unwrap().id;
                self.fence = after;
            }
            // Refuse rather than silently claiming a complete fence beyond the work cap.
            if !self
                .board
                .posts(&self.root, self.shared, self.fence)
                .map_err(|_| "room unavailable")?
                .is_empty()
            {
                return Err("fence work bound");
            }
        }
        self.peer = peer;
        self.history = history;
        if !peer {
            self.grants.clear()
        }
        Ok(())
    }
    pub fn share(&mut self, peer: bool, history: bool) -> Result<()> {
        self.share_as(false, peer, history)
    }
    pub fn share_as_member(&mut self, peer: bool, history: bool) -> Result<()> {
        self.share_as(true, peer, history)
    }
    fn owned_post(&mut self, p: i64) -> Result<Post> {
        self.current()?;
        if p <= 0 {
            return Err("invalid post");
        }
        let author = self
            .board
            .whoami(&self.member)
            .map_err(|_| "author unavailable")?
            .handle;
        let post = self
            .board
            .posts(&self.member, self.shared, p - 1)
            .map_err(|_| "post unavailable")?
            .into_iter()
            .next()
            .ok_or("post unavailable")?;
        if post.id != p || post.room_id != self.shared || post.author != author {
            return Err("exact room/post/author required");
        }
        Ok(post)
    }
    pub fn consent_member(&mut self, p: i64, allow: bool) -> Result<()> {
        self.owned_post(p)?;
        if allow {
            if !self.grants.contains(&p) && self.grants.len() == MAX_SEEN {
                return Err("consent bound");
            }
            self.grants.insert(p);
        } else {
            self.grants.remove(&p);
        }
        Ok(())
    }
    pub fn export_pending(&mut self, p: i64, id: &str) -> Result<Article> {
        // Exercise the same live authorization and projection path with a pending session.
        std::mem::swap(&mut self.member, &mut self.pending);
        let result = self.export_member(p, id, &[]);
        std::mem::swap(&mut self.member, &mut self.pending);
        result
    }
    // MIME may fold a token across lines or encode an entire subject.
    // These fixture sentinels supplement the room and exact-post checks.
    fn check_metadata(&self, article: &Article, wire: &str) -> Result<()> {
        for private in [
            "PRIVATE101",
            "local-author",
            "local-sysop",
            "local-pending",
            "private-local",
            "shared-local",
            "faction-file:",
            self.path.to_str().ok_or("non-UTF8 private path")?,
        ] {
            if wire.contains(private)
                || article.headers().subject.contains(private)
                || article.body().contains(private)
            {
                return Err("private metadata");
            }
        }
        Ok(())
    }
    pub fn export_member(&mut self, p: i64, id: &str, refs: &[&str]) -> Result<Article> {
        let post = self.owned_post(p)?;
        if !self.grants.contains(&p) || self.denied.contains(&p) {
            return Err("exact post consent or moderator denial");
        }
        if p <= self.fence && !self.history {
            return Err("history was not consented");
        }
        let projected = self
            .board
            .room_article(&self.member, p)
            .map_err(|_| "unsupported projection")?;
        if projected.body() != post.body {
            return Err("projection changed body");
        }
        let mut h = projected.headers().clone();
        if !id.ends_with(&format!("@{}>", self.side.domain())) {
            return Err("foreign outbound ID");
        }
        if !h.references.is_empty() {
            return Err("local reply requires an explicit exported-parent mapping");
        }
        for r in refs {
            if !self.seen.contains_key(*r)
                && !self.exported.values().any(|a| a.headers().message_id == *r)
            {
                return Err("foreign reference");
            }
        }
        h.message_id = id.into();
        h.from = format!("specimen@{}", self.side.domain());
        h.newsgroups = vec!["faction.invited".into()];
        h.path = format!("{}!not-for-mail", self.side.domain());
        h.references = refs.iter().map(|s| (*s).into()).collect();
        let a = Article::new(h, projected.body().into()).map_err(|_| "article profile")?;
        let wire = a.to_wire().map_err(|_| "article profile")?;
        self.check_metadata(&a, &wire)?;
        if wire.len() > MAX_WIRE {
            return Err("wire bound");
        }
        if let Some(old) = self.exported.get(&p) {
            if old != &a {
                return Err("outbound identity conflict");
            }
        } else {
            if self.exported.len() == MAX_SEEN {
                return Err("outbound bound");
            }
            if self
                .exported
                .values()
                .any(|old| old.headers().message_id == id)
            {
                return Err("outbound ID reuse");
            }
            self.exported.insert(p, a.clone());
        }
        self.last_local = p;
        Ok(a)
    }
    pub fn moderate_as_member(&mut self, p: i64) -> Result<()> {
        self.moderate_as(true, p)
    }
    pub fn moderate(&mut self, p: i64) -> Result<()> {
        self.moderate_as(false, p)
    }
    fn moderate_as(&mut self, member: bool, p: i64) -> Result<()> {
        self.admin(member)?;
        if self.denied.len() == MAX_SEEN {
            return Err("moderation bound");
        }
        self.denied.insert(p);
        Ok(())
    }
    pub fn refresh_member(&mut self) {
        self.member = self
            .board
            .authenticate("local-author", &self.secret)
            .unwrap();
        self.grants.clear(); // Reapproval never restores an old export consent.
    }
    pub fn receive(&mut self, wire: &str) -> Result<Import> {
        self.current()?;
        if wire.len() > MAX_WIRE {
            return Err("wire bound");
        }
        let a = Article::parse(wire.as_bytes()).map_err(|_| "article profile")?;
        if a.to_wire().map_err(|_| "article profile")? != wire {
            return Err("canonical v2 required");
        }
        let h = a.headers();
        let remote = self.side.other().domain();
        if h.newsgroups != ["faction.invited"]
            || h.path != format!("{remote}!not-for-mail")
            || h.from != format!("specimen@{remote}")
            || !h.message_id.ends_with(&format!("@{remote}>"))
        {
            return Err("configured peer/group/alias/path only");
        }
        self.check_metadata(&a, wire)?;
        for r in &h.references {
            if !self.seen.contains_key(r)
                && !self.exported.values().any(|a| a.headers().message_id == *r)
            {
                return Err("foreign reference");
            }
        }
        if let Some(old) = self.seen.get(&h.message_id) {
            return if old.compare_identity(&a) == IdentityMatch::Duplicate {
                Ok(Import::Duplicate)
            } else {
                Err("conflicting ID")
            };
        }
        if self.seen.len() == MAX_SEEN {
            return Err("dedup history full; explicit new campaign needed");
        }
        self.sequence += 1;
        self.seen.insert(h.message_id.clone(), a.clone());
        self.replica.push((self.sequence, a));
        if self.replica.len() > MAX_REPLICA {
            self.replica.remove(0);
        }
        Ok(Import::New)
    }
    pub fn replicas(&self) -> &[(u64, Article)] {
        &self.replica
    }
    pub fn mark_replica_read(&mut self, through: u64) -> Result<()> {
        self.current()?;
        if through == 0 || through > self.sequence {
            return Err("unknown replica cursor");
        }
        self.cursor = self.cursor.max(through);
        Ok(())
    }
    pub fn replica_cursor(&self) -> u64 {
        self.cursor
    }
    fn remove_as(&mut self, member: bool, id: &str) -> Result<()> {
        self.admin(member)?;
        if !self.seen.contains_key(id) {
            return Err("unknown replica");
        }
        self.replica.retain(|(_, a)| a.headers().message_id != id);
        Ok(())
    }
    pub fn remove_replica_as_member(&mut self, id: &str) -> Result<()> {
        self.remove_as(true, id)
    }
    pub fn remove_replica(&mut self, id: &str) -> Result<()> {
        self.remove_as(false, id)
    }
}
