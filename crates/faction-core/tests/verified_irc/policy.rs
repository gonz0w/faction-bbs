//! Test-only, one-process-local authority. The service account and nick arguments
//! must come from the verified wire parser, never client-supplied identity tags.
//! This node has no peer Board reference, event oracle, transcript or send queue.
use faction_core::{Board, ChatKind, ChatLease, Role, Session, Status, request_id};
use std::{
    fs,
    os::unix::fs::DirBuilderExt,
    path::PathBuf,
    time::{Duration, Instant},
};

type Result<T> = std::result::Result<T, &'static str>;
const CHANNEL: &str = "#shared";
const COMMAND: &str = "PRIVMSG #shared :";
// The service driver rejects prefixes/tags above this allowance. Account tags,
// service prefix, command, envelope and CRLF must all fit the 512-byte frame.
const SERVICE_OVERHEAD: usize = 128;
const MAX_GENERATIONS: usize = 32;

struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        let path =
            std::env::temp_dir().join(format!("faction-verified-irc-{}", request_id().unwrap()));
        fs::DirBuilder::new().mode(0o700).create(&path).unwrap();
        fs::write(path.join("OWNED"), b"disposable #471 synthetic board\n").unwrap();
        Self(path)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        assert!(self.0.join("OWNED").is_file());
        fs::remove_dir_all(&self.0).unwrap();
        assert!(!self.0.exists(), "owned Board state must be removed");
    }
}

pub struct Node {
    // Declaration order drops Board before its marked private directory.
    board: Board,
    root: Session,
    member: Session,
    local_lease: ChatLease,
    _dir: Temp,
    owner: bool,
    epoch: Option<String>,
    used_epochs: Vec<String>,
    joined_handle: Option<String>,
    sent: u64,
    received: u64,
    last_send: Option<Instant>,
    last_receive: Option<Instant>,
    marker: String,
    local_calls: u64,
    local_request: i64,
}
impl Node {
    pub fn new(owner: bool) -> Self {
        let dir = Temp::new();
        let mut board = Board::open(&dir.0).unwrap();
        let secret = request_id().unwrap();
        board.bootstrap("sysop", &secret).unwrap();
        let root = board.authenticate("sysop", &secret).unwrap();
        board.register("same", &secret).unwrap();
        board.set_status(&root, "same", Status::Approved).unwrap();
        let member = board.authenticate("same", &secret).unwrap();
        board.chat_create(&root, CHANNEL, owner).unwrap();
        if owner {
            board.chat_allow(&root, CHANNEL, "same", true).unwrap();
        }
        board.chat_create(&root, "#private", true).unwrap();
        board.chat_allow(&root, "#private", "same", true).unwrap();
        let local_lease = board.chat_open(&member).unwrap();
        board.chat_join(&local_lease, CHANNEL).unwrap();
        board.chat_join(&local_lease, "#private").unwrap();
        Self {
            board,
            root,
            member,
            local_lease,
            _dir: dir,
            owner,
            epoch: None,
            used_epochs: Vec::new(),
            joined_handle: None,
            sent: 0,
            received: 0,
            last_send: None,
            last_receive: None,
            marker: request_id().unwrap(),
            local_calls: 0,
            local_request: 0,
        }
    }
    /// Explicit fixture action: the local sysop accepts this exact exchange and
    /// the current approved session deliberately joins. Connecting alone never
    /// calls this. The wire harness obtains a fresh epoch after its handshake.
    pub fn join(&mut self, epoch: &str) -> Result<()> {
        if self.epoch.is_some()
            || !valid_epoch(epoch)
            || self.used_epochs.iter().any(|old| old == epoch)
            || self.used_epochs.len() >= MAX_GENERATIONS
        {
            return Err("fresh bounded exchange and deliberate join required");
        }
        let root = self
            .board
            .whoami(&self.root)
            .map_err(|_| "current local sysop required")?;
        if root.status != Status::Approved || root.role != Role::Sysop {
            return Err("local sysop acceptance required");
        }
        let member = self
            .board
            .whoami(&self.member)
            .map_err(|_| "current local member required")?;
        if member.status != Status::Approved {
            return Err("local approval required");
        }
        self.used_epochs.push(epoch.into());
        self.epoch = Some(epoch.into());
        self.joined_handle = Some(member.handle);
        self.sent = 0;
        self.received = 0;
        self.last_send = None;
        self.last_receive = None;
        Ok(())
    }
    pub fn withdraw(&mut self) {
        self.epoch = None;
        self.joined_handle = None;
        self.sent = 0;
        self.received = 0;
        self.last_send = None;
        self.last_receive = None;
    }
    pub fn revoke(&mut self) {
        self.board
            .set_status(&self.root, "same", Status::Revoked)
            .unwrap();
        self.withdraw();
    }
    fn current(&mut self) -> Result<String> {
        if self.epoch.is_none() {
            return Err("shared destination disabled or not joined");
        }
        match self.board.whoami(&self.member) {
            Ok(member)
                if member.status == Status::Approved
                    && self.joined_handle.as_deref() == Some(member.handle.as_str()) =>
            {
                Ok(member.handle)
            }
            _ => {
                self.withdraw();
                Err("local authority lost; fresh consent required")
            }
        }
    }
    fn direction(&self) -> &'static str {
        if self.owner { "owner" } else { "subscriber" }
    }
    pub fn send(&mut self, body: &str) -> Result<String> {
        let handle = self.current()?;
        valid_body(body)?;
        let Some(sequence) = self.sent.checked_add(1) else {
            self.withdraw();
            return Err("sequence exhausted; fresh exchange required");
        };
        let payload = format!(
            "F471 {} {} {sequence} {handle} {body}",
            self.epoch.as_deref().unwrap(),
            self.direction()
        );
        bounded(&payload)?;
        rate(self.last_send)?;
        self.sent = sequence;
        self.last_send = Some(Instant::now());
        Ok(format!("{COMMAND}{payload}"))
    }
    pub fn receive(
        &mut self,
        account: &str,
        nick: &str,
        target: &str,
        payload: &str,
    ) -> Result<String> {
        self.current()?;
        let (expected_account, direction, home) = if self.owner {
            ("vaultbbs", "subscriber", "vault")
        } else {
            ("blackbbs", "owner", "blackout")
        };
        if account != expected_account || nick != expected_account || target != CHANNEL {
            return Err("exact authenticated participant and destination required");
        }
        bounded(payload)?;
        let fields: Vec<&str> = payload.splitn(6, ' ').collect();
        if fields.len() != 6
            || fields[0] != "F471"
            || Some(fields[1]) != self.epoch.as_deref()
            || fields[2] != direction
            || fields[4] != "same"
        {
            return Err("wrong generation, direction or joined remote handle");
        }
        let sequence = fields[3].parse::<u64>().map_err(|_| "invalid sequence")?;
        if sequence.to_string() != fields[3] || sequence == 0 {
            return Err("noncanonical sequence");
        }
        valid_body(fields[5])?;
        let Some(expected) = self.received.checked_add(1) else {
            self.withdraw();
            return Err("sequence exhausted; fresh exchange required");
        };
        if sequence < expected {
            return Err("duplicate or reflected sequence");
        }
        if sequence > expected {
            self.withdraw();
            return Err("missing line; stop exchange and require fresh consent");
        }
        rate(self.last_receive)?;
        self.received = sequence;
        self.last_receive = Some(Instant::now());
        Ok(format!("[IRC #shared] same@{home}: {}", fields[5]))
    }
    /// Exercise real local chat without exporting any row. Repeated calls inspect
    /// both channels, including earlier retained rows, around wire state changes.
    pub fn local(&mut self) -> Result<()> {
        self.board
            .chat_heartbeat(&self.local_lease)
            .map_err(|_| "local lease lost")?;
        self.local_calls = self
            .local_calls
            .checked_add(1)
            .ok_or("local marker exhausted")?;
        for (channel, scope) in [(CHANNEL, "same-name-local"), ("#private", "private-local")] {
            self.local_request = self
                .local_request
                .checked_add(1)
                .ok_or("local request exhausted")?;
            let body = format!("LOCAL-{}-{scope}-{}", self.marker, self.local_calls);
            self.board
                .chat_send(
                    &self.local_lease,
                    channel,
                    self.local_request,
                    &body,
                    ChatKind::Say,
                )
                .map_err(|_| "local send failed")?;
            let mut cursor = 0;
            let mut count = 0;
            loop {
                let page = self
                    .board
                    .chat_read(&self.local_lease, channel, cursor)
                    .map_err(|_| "local read failed")?;
                for row in page.messages {
                    let expected = format!("LOCAL-{}-{scope}-{}", self.marker, row.sequence);
                    if row.body != expected || row.author != "same" || row.kind != ChatKind::Say {
                        return Err("shared text contaminated local rows");
                    }
                    count += 1;
                }
                if !page.more {
                    break;
                }
                if page.cursor <= cursor {
                    return Err("local read did not advance");
                }
                cursor = page.cursor;
            }
            if count != self.local_calls.min(64) {
                return Err("unexpected local history rows");
            }
        }
        Ok(())
    }
}
fn valid_epoch(epoch: &str) -> bool {
    epoch.len() == 32
        && epoch
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
fn bounded(payload: &str) -> Result<()> {
    if payload.len() + COMMAND.len() + SERVICE_OVERHEAD + 2 > 512 {
        return Err("IRC frame exceeds conservative prefix-inclusive budget");
    }
    Ok(())
}
fn rate(last: Option<Instant>) -> Result<()> {
    if last.is_some_and(|at| at.elapsed() < Duration::from_secs(1)) {
        return Err("one line per second per direction without bursts");
    }
    Ok(())
}
fn valid_body(body: &str) -> Result<()> {
    if body.is_empty()
        || body.len() > 512
        || body.chars().any(char::is_control)
        || body.trim_start().starts_with('/')
    {
        return Err("nonempty bounded live text without controls or commands required");
    }
    let folded = body.to_ascii_lowercase();
    if ["faction-file:", "file:", "[file:", "xmpp:"]
        .iter()
        .any(|marker| folded.contains(marker))
    {
        return Err("file and private-message markers cannot cross shared chat");
    }
    Ok(())
}
