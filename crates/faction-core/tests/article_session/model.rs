//! One synthetic authenticated pair, fixed room 1. Both endpoints are local
//! to this experiment. The transport has no API to rebind an arbitrary wire.
use faction_articles::Article;
use faction_core::{
    Board, Post, PostDraft, Room, Session, Status,
    article_consent::{Consent, Invitation},
    request_id,
};
use std::{
    fs,
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
};

pub const A: usize = 0;
pub const B: usize = 1;
const PEERS: [[u8; 16]; 2] = [[0xab; 16], [0xcd; 16]];

struct Owned(PathBuf);
impl Drop for Owned {
    fn drop(&mut self) {
        assert_eq!(fs::read(self.0.join("OWNED")).unwrap(), b"522");
        fs::remove_dir_all(&self.0).unwrap();
        assert!(!self.0.exists());
    }
}

pub struct Site {
    pub board: Board,
    pub author: Session,
    pass: String,
    root: Session,
}

impl Site {
    fn new(path: &Path) -> Self {
        let pass = request_id().unwrap();
        let mut board = Board::open(path).unwrap();
        board.bootstrap("sysop", &pass).unwrap();
        let root = board.authenticate("sysop", &pass).unwrap();
        board.register("raven", &pass).unwrap();
        board.set_status(&root, "raven", Status::Approved).unwrap();
        drop(board);
        Self::open(path, &pass)
    }
    fn open(path: &Path, pass: &str) -> Self {
        let mut board = Board::open(path).unwrap();
        let root = board.authenticate("sysop", pass).unwrap();
        let author = board.authenticate("raven", pass).unwrap();
        Self {
            board,
            root,
            author,
            pass: pass.into(),
        }
    }
    pub fn post(&mut self, body: &str) -> i64 {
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
    pub fn local(&mut self) -> (Vec<Room>, Vec<Post>) {
        (
            self.board.rooms(&self.author).unwrap(),
            self.board.posts(&self.author, 1, 0).unwrap(),
        )
    }
}

#[derive(Debug, PartialEq)]
pub enum Outcome {
    New,
    Duplicate,
    Reflected,
    Reserved,
    Stale,
}
#[derive(Debug, PartialEq)]
pub enum Failure {
    Stop,
    Full,
}
pub use Failure::*;
pub use Outcome::*;

// A Frame is an in-flight test observation outside the session. Tests can
// corrupt bytes and positions, but only export creates the origin binding.
#[derive(Clone)]
pub struct Frame {
    generation: String,
    sender: usize,
    pub position: Option<usize>,
    pub wire: String,
}

pub struct Grant(i64, Consent);

struct Slot {
    id: String,
    post: i64,
    pending: Option<Consent>,
    received: Option<String>,
}

#[derive(Default)]
struct Direction {
    slots: Vec<Slot>,
    settled: usize,
}

struct Sharing {
    generation: String,
    invitations: [Invitation; 2],
    directions: [Direction; 2],
}

pub struct Pair {
    pub sites: [Site; 2],
    sharing: Option<Sharing>,
    dir: Owned,
}

impl Pair {
    pub fn new() -> Self {
        let path = std::env::temp_dir()
            .canonicalize()
            .unwrap()
            .join(format!("faction522-OWNED-{}", request_id().unwrap()));
        fs::DirBuilder::new().mode(0o700).create(&path).unwrap();
        fs::write(path.join("OWNED"), b"522").unwrap();
        let dir = Owned(path);
        Self {
            sites: [A, B].map(|i| Site::new(&dir.0.join(i.to_string()))),
            sharing: None,
            dir,
        }
    }
    pub fn path(&self, i: usize, suffix: &str) -> PathBuf {
        self.dir.0.join(format!("{i}-{suffix}"))
    }
    pub fn start(&mut self, approvals: [bool; 2]) -> bool {
        if self.sharing.is_some() || approvals != [true, true] {
            return false;
        }
        let invitations = [A, B].map(|i| {
            let s = &mut self.sites[i];
            s.board
                .invite_room(&s.root, 1, "harbor", PEERS[1 - i])
                .unwrap()
        });
        self.sharing = Some(Sharing {
            generation: request_id().unwrap(),
            invitations,
            directions: Default::default(),
        });
        true
    }
    pub fn remove(&mut self, side: usize) {
        if let Some(run) = self.sharing.take() {
            for i in [side, 1 - side] {
                let s = &mut self.sites[i];
                s.board
                    .remove_invitation(&s.root, &run.invitations[i])
                    .unwrap();
            }
        }
    }
    pub fn end(&mut self) {
        self.remove(A)
    }
    // Restore is an explicit loss signal, never inferred from a database counter.
    pub fn restore(&mut self, restored: [bool; 2]) {
        self.end();
        for side in [A, B] {
            if restored[side] {
                let dest = self.path(side, "restored");
                faction_core::restore_local(&self.path(side, "snapshot"), &dest).unwrap();
                self.sites[side] = Site::open(&dest, &self.sites[side].pass);
            }
        }
    }
    pub fn empty(&self) -> bool {
        self.sharing.is_none()
    }
    pub fn authorize(&mut self, i: usize, post: i64) -> Option<Grant> {
        let invite = &self.sharing.as_ref()?.invitations[i];
        let s = &mut self.sites[i];
        let preview = s.board.preview_article(&s.author, invite, post).ok()?;
        assert_eq!(preview.peer(), ("harbor", PEERS[1 - i]));
        Some(Grant(
            post,
            s.board.consent_article(&s.author, invite, preview).ok()?,
        ))
    }
    pub fn publish(&mut self, i: usize, body: &str) -> Frame {
        let post = self.sites[i].post(body);
        let grant = self.authorize(i, post).unwrap();
        self.export(i, grant).unwrap()
    }
    pub fn export(&mut self, i: usize, Grant(post, grant): Grant) -> Result<Frame, Failure> {
        let run = self.sharing.as_mut().ok_or(Stop)?;
        let s = &mut self.sites[i];
        let dir = &mut run.directions[i];
        if dir.slots.len() >= 16 {
            return Err(Full);
        }
        let Ok(wire) = s
            .board
            .invited_article(&s.author, &run.invitations[i], &grant)
        else {
            self.end();
            return Err(Stop);
        };
        let Ok(id) = identity(&wire) else {
            self.end();
            return Err(Stop);
        };
        if run
            .directions
            .iter()
            .any(|d| d.slots.iter().any(|slot| slot.id == id))
        {
            self.end();
            return Err(Stop);
        }
        let slots = &mut run.directions[i].slots;
        slots.push(Slot {
            id,
            post,
            pending: Some(grant),
            received: None,
        });
        Ok(Frame {
            generation: run.generation.clone(),
            sender: i,
            position: Some(slots.len()),
            wire,
        })
    }
    pub fn receive(&mut self, to: usize, f: &Frame) -> Result<Outcome, Failure> {
        let run = self.sharing.as_mut().ok_or(Stop)?;
        if f.generation != run.generation {
            return Ok(Stale);
        }
        let result = run.accept(to, f, &mut self.sites[1 - to]);
        if result.is_err() {
            self.end()
        }
        result
    }
    pub fn revoke(&mut self, i: usize, post: i64) {
        let s = &mut self.sites[i];
        let run = self.sharing.as_mut().unwrap();
        s.board
            .withdraw_article(&s.author, &run.invitations[i], post)
            .unwrap();
        self.cancel_pending(i, post);
    }
    pub fn hold(&mut self, i: usize, post: i64) {
        let s = &mut self.sites[i];
        let run = self.sharing.as_mut().unwrap();
        s.board
            .hold_article(&s.root, &run.invitations[i], post)
            .unwrap();
        self.cancel_pending(i, post);
    }
    fn cancel_pending(&mut self, i: usize, post: i64) {
        for slot in &mut self.sharing.as_mut().unwrap().directions[i].slots {
            if slot.post == post {
                slot.pending = None;
            }
        }
    }
    pub fn withdraw(&mut self, i: usize, index: usize) {
        let post = self.direction(i).slots[index].post;
        self.revoke(i, post);
    }
    pub fn suppress(&mut self, i: usize, index: usize) {
        let slot = &mut self.sharing.as_mut().unwrap().directions[i].slots[index];
        slot.pending = None;
        slot.received = None;
    }
    pub fn expire(&mut self, i: usize, index: usize) {
        self.suppress(i, index)
    }
    fn direction(&self, i: usize) -> &Direction {
        &self.sharing.as_ref().unwrap().directions[i]
    }
    pub fn count(&self, i: usize) -> usize {
        self.direction(i).slots.len()
    }
    pub fn visible(&self, i: usize) -> Vec<&str> {
        self.direction(i)
            .slots
            .iter()
            .filter_map(|s| s.received.as_deref())
            .collect()
    }
    pub fn discarded(&self, i: usize, index: usize) -> bool {
        let slot = &self.direction(i).slots[index];
        slot.pending.is_none() && slot.received.is_none()
    }
}

fn identity(wire: &str) -> Result<String, Failure> {
    if wire.len() > 4096 {
        return Err(Stop);
    }
    let article = Article::parse(wire.as_bytes()).map_err(|_| Stop)?;
    if article.to_wire().map_err(|_| Stop)? != wire {
        return Err(Stop);
    }
    Ok(article.headers().message_id.clone())
}

impl Sharing {
    fn accept(&mut self, to: usize, f: &Frame, source: &mut Site) -> Result<Outcome, Failure> {
        let id = identity(&f.wire)?;
        if f.sender != 1 - to {
            return Err(Stop);
        }
        let position = f.position.ok_or(Stop)?;
        let dir = &self.directions[f.sender];
        let index = position.checked_sub(1).ok_or(Stop)?;
        if index > dir.settled || index >= dir.slots.len() {
            return Err(Stop);
        }
        if self.directions[to].slots.iter().any(|s| s.id == id) {
            return Ok(Reflected);
        }
        let dir = &mut self.directions[f.sender];
        let slot = &mut dir.slots[index];
        if slot.id != id {
            return Err(Stop);
        }
        if let Some(saved) = &slot.received {
            return if saved == &f.wire {
                Ok(Duplicate)
            } else {
                Err(Stop)
            };
        }
        // A known suppressed position can be settled without displaying it.
        // A peer's claim alone can never create a position.
        dir.settled = dir.settled.max(position);
        let Some(grant) = slot.pending.take() else {
            return Ok(Reserved);
        };
        let expected = source
            .board
            .invited_article(&source.author, &self.invitations[f.sender], &grant)
            .map_err(|_| Stop)?;
        if expected != f.wire {
            return Err(Stop);
        }
        slot.received = Some(expected);
        Ok(New)
    }
}

#[path = "independent.rs"]
mod independent;
