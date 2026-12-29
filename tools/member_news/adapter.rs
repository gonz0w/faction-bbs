//! Test-only member NNTP projection. The caller owns transport and timeout.
use faction_articles::Article;
use faction_core::{Board, PostDraft, Session, Status, request_id};

#[path = "tests.rs"]
#[cfg(test)]
mod tests;

use std::{
    fs,
    io::{self, BufRead, Read, Write},
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const GROUP: &str = "faction.local.r1";
const SUBJECT: &str = "Faction570Subject";
const BODY: &str = "First570Line\n.Dot570Line\nLast570Line";
const MEMBER: &str = "member570";
const COMMANDS: usize = 128;
#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Approved,
    Pending,
    Revoked,
    AfterList,
    AfterGroup,
    AfterHead,
    #[cfg(invited)]
    Invited(Access),
}
#[cfg(invited)]
#[derive(Clone, Copy, PartialEq)]
enum Access {
    Visible,
    Pending,
    Hidden,
    Expired,
    Revoked,
    #[cfg(peer_tls)]
    Lost,
}

impl Mode {
    fn parse(value: &str) -> Result<Self> {
        match value {
            "approved" => Ok(Self::Approved),
            "pending" => Ok(Self::Pending),
            "revoked" => Ok(Self::Revoked),
            "after-list" => Ok(Self::AfterList),
            "after-group" => Ok(Self::AfterGroup),
            "after-head" => Ok(Self::AfterHead),
            #[cfg(invited)]
            "invited" => Ok(Self::Invited(Access::Visible)),
            #[cfg(invited)]
            "invited-pending" => Ok(Self::Invited(Access::Pending)),
            #[cfg(invited)]
            "invited-hidden" => Ok(Self::Invited(Access::Hidden)),
            #[cfg(invited)]
            "invited-expired" => Ok(Self::Invited(Access::Expired)),
            #[cfg(invited)]
            "invited-revoked" => Ok(Self::Invited(Access::Revoked)),
            #[cfg(peer_tls)]
            "invited-lost" => Ok(Self::Invited(Access::Lost)),
            _ => Err("unknown fixture mode".into()),
        }
    }
}
struct OwnedRoot(PathBuf);
impl Drop for OwnedRoot {
    fn drop(&mut self) {
        assert_eq!(fs::read(self.0.join("OWNED")).unwrap(), b"570\n");
        fs::remove_dir_all(&self.0).unwrap();
        assert!(!self.0.exists());
    }
}
struct Reply {
    text: String,
    close: bool,
}
impl Reply {
    fn line(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            close: false,
        }
    }
    fn closing(text: &str) -> Self {
        Self {
            text: text.into(),
            close: true,
        }
    }
}
enum Source {
    Local(Board, Session),
    #[cfg(invited)]
    Invited(Box<crate::model::Receipt>),
}

impl Source {
    fn board(&mut self) -> &mut Board {
        match self {
            Self::Local(board, _) => board,
            #[cfg(invited)]
            Self::Invited(receipt) => receipt.receiver(),
        }
    }

    fn status(&mut self, status: Status) -> Result<()> {
        match self {
            Self::Local(board, root) => board.set_status(root, MEMBER, status)?,
            #[cfg(invited)]
            Self::Invited(receipt) => receipt.set_member_status(MEMBER, status),
        }
        Ok(())
    }
}

struct Fixture {
    source: Source,
    token: String,
    mode: Mode,
    #[cfg(not(bound_reader))]
    author: Option<Session>,
    #[cfg(bound_reader)]
    author: Option<std::rc::Rc<Session>>,
    username: Option<String>,
    selected: bool,
    post: i64,
    read: i64,
    baseline: Vec<faction_core::Post>,
    commands: usize,
    #[cfg(peer_tls)]
    disconnect_after_head: bool,
    // Board drops before the directory guard.
    _owned: OwnedRoot,
}
impl Fixture {
    fn new(path: &Path, mode: Mode, token: String) -> Result<Self> {
        Self::start(path, mode, token, None)
    }

    fn start(path: &Path, mode: Mode, token: String, marker: Option<&str>) -> Result<Self> {
        #[cfg(not(peer_tls))]
        assert!(marker.is_none());
        if token.len() != 32 || !token.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err("32 hexadecimal token required".into());
        }
        fs::DirBuilder::new().mode(0o700).create(path)?;
        fs::write(path.join("OWNED"), b"570\n")?;
        let owned = OwnedRoot(path.into());
        let (source, read, post, baseline) = match mode {
            #[cfg(invited)]
            Mode::Invited(access) => {
                let mut receipt = Box::new(match marker {
                    #[cfg(peer_tls)]
                    Some(id) => crate::model::Receipt::live(transfer_marker(id)?),
                    None => crate::model::Receipt::new(),
                    #[cfg(not(peer_tls))]
                    Some(_) => return Err("live carrier unavailable".into()),
                });
                receipt.receiver().register(MEMBER, &token)?;
                receipt.set_member_status(MEMBER, Status::Approved);
                let board = receipt.receiver();
                let member = board.authenticate(MEMBER, &token)?;
                let baseline = board.posts(&member, 1, 0)?;
                let [first, last] = baseline.as_slice() else {
                    return Err("expected two local posts".into());
                };
                let (read, post) = (first.id, last.id);
                board.mark_read(&member, 1, read)?;
                assert_eq!(board.unread_cursor(&member, 1)?, read);
                match access {
                    Access::Pending => receipt.set_member_status(MEMBER, Status::Pending),
                    Access::Hidden => receipt.hide(),
                    _ => (),
                }
                (Source::Invited(receipt), read, post, baseline)
            }
            _ => Self::local(path, mode, &token)?,
        };
        Ok(Self {
            source,
            token,
            mode,
            author: None,
            username: None,
            selected: false,
            post,
            read,
            baseline,
            commands: 0,
            #[cfg(peer_tls)]
            disconnect_after_head: false,
            _owned: owned,
        })
    }
    fn local(
        path: &Path,
        mode: Mode,
        token: &str,
    ) -> Result<(Source, i64, i64, Vec<faction_core::Post>)> {
        let mut board = Board::open(&path.join("board"))?;
        let root_secret = request_id()?;
        board.bootstrap("sysop570", &root_secret)?;
        let root = board.authenticate("sysop570", &root_secret)?;
        board.register(MEMBER, token)?;
        board.set_status(&root, MEMBER, Status::Approved)?;
        let member = board.authenticate(MEMBER, token)?;
        let read = board
            .post(&member, 1, &request_id()?, "Earlier570Read", None)?
            .id;
        board.mark_read(&member, 1, read)?;
        let post = board
            .post_article(
                &member,
                1,
                &request_id()?,
                PostDraft {
                    subject: SUBJECT,
                    body: BODY,
                    reply_to: None,
                },
            )?
            .id;
        let hidden = board.create_room(&root, "hidden570", "Hidden570Room")?;
        board.post(&root, hidden, &request_id()?, "Hidden570Body", None)?;
        let baseline = board.posts(&member, 1, 0)?;
        let article = board.room_article(&member, post)?;
        assert_eq!(article.body(), BODY);
        assert_eq!(board.unread_cursor(&member, 1)?, read);
        eprintln!(
            "projection from={} message-id={} cursor={read}",
            article.headers().from,
            article.headers().message_id
        );
        match mode {
            Mode::Pending => board.set_status(&root, MEMBER, Status::Pending)?,
            Mode::Revoked => board.set_status(&root, MEMBER, Status::Revoked)?,
            _ => (),
        }
        Ok((Source::Local(board, root), read, post, baseline))
    }
    fn project(&mut self) -> Result<Article> {
        let member = self.author.as_ref().ok_or("not authenticated")?;
        #[cfg(invited)]
        if let Source::Invited(receipt) = &mut self.source {
            return receipt
                .article_for(member)
                .ok_or_else(|| "receipt unavailable".into());
        }
        Ok(self.source.board().room_article(member, self.post)?)
    }
    fn approved(&mut self) -> bool {
        self.author
            .as_ref()
            .is_some_and(|s| self.source.board().posts(s, 1, 0).is_ok())
    }
    fn command(&mut self, line: &str) -> Result<Reply> {
        #[cfg(peer_tls)]
        if std::mem::take(&mut self.disconnect_after_head) {
            let Source::Invited(receipt) = &mut self.source else {
                return Err("missing live receipt".into());
            };
            receipt.disconnect();
        }
        self.commands += 1;
        if self.commands > COMMANDS
            || line.len() > 510
            || line.bytes().any(|b| !(32..=126).contains(&b))
        {
            return Ok(Reply::closing("500 invalid command\r\n"));
        }
        let (verb, argument) = line.split_once(' ').unwrap_or((line, ""));
        let verb = verb.to_ascii_uppercase();
        if verb == "QUIT" {
            return Ok(Reply::closing("205 closing\r\n"));
        }
        if verb == "CAPABILITIES" {
            return Ok(Reply::line(
                "101 capabilities\r\nVERSION 2\r\nREADER\r\nAUTHINFO USER\r\nOVER\r\n.\r\n",
            ));
        }
        if verb == "MODE" && argument.eq_ignore_ascii_case("READER") {
            return Ok(Reply::line("201 posting prohibited\r\n"));
        }
        if verb == "AUTHINFO" {
            let (kind, value) = argument.split_once(' ').unwrap_or((argument, ""));
            if kind.eq_ignore_ascii_case("USER") {
                self.username = Some(value.into());
                self.author = None;
                self.selected = false;
                return Ok(Reply::line("381 password required\r\n"));
            }
            if kind.eq_ignore_ascii_case("PASS") {
                let matches = self.username.as_deref() == Some(MEMBER) && value == self.token;
                if matches {
                    let session = self.source.board().authenticate(MEMBER, value).ok();
                    #[cfg(bound_reader)]
                    let session = session.map(std::rc::Rc::new);
                    self.author = session;
                }
                if !matches || !self.approved() {
                    self.author = None;
                    return Ok(Reply::closing("481 authentication denied\r\n"));
                }
                return Ok(Reply::line("281 authentication accepted\r\n"));
            }
            return Ok(Reply::line("501 authentication syntax\r\n"));
        }
        if self.author.is_none() {
            return Ok(Reply::line("480 authentication required\r\n"));
        }
        if !self.approved() {
            self.author = None;
            self.selected = false;
            return Ok(Reply::closing("502 local access denied\r\n"));
        }
        #[cfg(invited)]
        if let Source::Invited(receipt) = &mut self.source
            && self
                .author
                .as_ref()
                .and_then(|session| receipt.article_for(session))
                .is_none()
        {
            self.author = None;
            self.selected = false;
            return Ok(Reply::closing("502 receipt unavailable\r\n"));
        }
        match verb.as_str() {
            "LIST" => {
                let listing = match argument {
                    "" | "ACTIVE" | "ACTIVE *" | "ACTIVE faction.local.r1" => {
                        if self.mode == Mode::AfterList {
                            self.source.status(Status::Revoked)?;
                        }
                        format!("215 active groups\r\n{GROUP} 1 1 n\r\n.\r\n")
                    }
                    "NEWSGROUPS" | "NEWSGROUPS *" => {
                        format!("215 descriptions\r\n{GROUP} Fixture570Room\r\n.\r\n")
                    }
                    "OVERVIEW.FMT" => concat!(
                        "215 overview format\r\nSubject:\r\nFrom:\r\nDate:\r\n",
                        "Message-ID:\r\nReferences:\r\n:bytes\r\n:lines\r\n.\r\n"
                    )
                    .into(),
                    _ => "215 empty\r\n.\r\n".into(),
                };
                Ok(Reply::line(listing))
            }
            "GROUP" | "LISTGROUP" => {
                if verb == "GROUP" || !argument.is_empty() {
                    self.selected = argument == GROUP;
                    if !self.selected {
                        return Ok(Reply::line("411 no such group\r\n"));
                    }
                }
                if !self.selected {
                    return Ok(Reply::line("412 select a group\r\n"));
                }
                if self.mode == Mode::AfterGroup {
                    self.source.status(Status::Revoked)?;
                }
                let ids = if verb == "LISTGROUP" {
                    "1\r\n.\r\n"
                } else {
                    ""
                };
                Ok(Reply::line(format!("211 1 1 1 {GROUP}\r\n{ids}")))
            }
            "POST" => Ok(Reply::line("440 posting prohibited\r\n")),
            "IHAVE" => Ok(Reply::line("435 article not wanted\r\n")),
            "OVER" | "XOVER" | "HEAD" | "BODY" | "ARTICLE" | "STAT" => {
                self.retrieve(&verb, argument)
            }
            _ => Ok(Reply::line("500 unsupported command\r\n")),
        }
    }
    fn retrieve(&mut self, verb: &str, argument: &str) -> Result<Reply> {
        if !self.selected {
            return Ok(Reply::line("412 select a group\r\n"));
        }
        let article = self.project()?;
        let h = article.headers();
        if verb == "OVER" || verb == "XOVER" {
            if !matches!(argument, "" | "1" | "1-1" | "1-") {
                return Ok(Reply::line("423 no articles\r\n"));
            }
            let wire = article.to_wire()?;
            return Ok(Reply::line(format!(
                "224 overview\r\n1\t{}\t{}\t{}\t{}\t{}\t{}\t{}\r\n.\r\n",
                h.subject,
                h.from,
                h.date,
                h.message_id,
                h.references.join(" "),
                wire.len(),
                article.body().lines().count()
            )));
        }
        if !argument.is_empty() && argument != "1" && argument != h.message_id {
            return Ok(Reply::line(if argument.starts_with('<') {
                "430 no article\r\n"
            } else {
                "423 no article\r\n"
            }));
        }
        let wire = article.to_wire()?;
        let (head, body) = wire
            .split_once("\r\n\r\n")
            .ok_or("missing canonical separator")?;
        let (code, text) = match verb {
            "HEAD" => (221, format!("{head}\r\n")),
            "BODY" => (222, body.into()),
            "STAT" => return Ok(Reply::line(format!("223 1 {}\r\n", h.message_id))),
            _ => (220, wire.clone()),
        };
        let mut response = format!("{code} 1 {}\r\n", h.message_id);
        for line in text.split_inclusive("\r\n") {
            if line.starts_with('.') {
                response.push('.');
            }
            response.push_str(line);
        }
        response.push_str(".\r\n");
        if response.len() > faction_articles::WIRE_BYTES + 2048 {
            return Err("response bound exceeded".into());
        }
        if verb == "HEAD" && self.mode == Mode::AfterHead {
            self.source.status(Status::Revoked)?;
        }
        #[cfg(invited)]
        if verb == "HEAD" {
            match self.mode {
                #[cfg(peer_tls)]
                Mode::Invited(Access::Lost) => self.disconnect_after_head = true,
                Mode::Invited(Access::Expired) => {
                    let Source::Invited(receipt) = &mut self.source else {
                        return Err("missing receipt".into());
                    };
                    receipt.expire();
                }
                Mode::Invited(Access::Revoked) => self.source.status(Status::Revoked)?,
                _ => (),
            }
        }
        Ok(Reply::line(response))
    }
    fn finish(mut self) -> Result<()> {
        // Transport is finished before this fixture-only inspection restores
        // approval and creates a fresh local session for checking the cursor.
        self.source.status(Status::Approved)?;
        let member = self.source.board().authenticate(MEMBER, &self.token)?;
        assert_eq!(self.source.board().unread_cursor(&member, 1)?, self.read);
        #[cfg(not(local_followup))]
        let expected = &self.baseline;
        #[cfg(local_followup)]
        let mut expected = self.baseline.clone();
        #[cfg(local_followup)]
        if let Source::Invited(r) = &self.source
            && let Some(post) = &r.saved
        {
            expected.push(post.clone());
        }
        assert_eq!(
            self.source.board().posts(&member, 1, 0)?.as_slice(),
            expected.as_slice()
        );
        match &mut self.source {
            Source::Local(board, _) => {
                assert_eq!(board.room_article(&member, self.post)?.body(), BODY)
            }
            #[cfg(invited)]
            Source::Invited(_) => assert_eq!(self.baseline.last().unwrap().id, self.post),
        }
        eprintln!(
            "intact posts={} cursor=unchanged value={}",
            expected.len(),
            self.read
        );
        Ok(())
    }
}
fn frame(out: &mut impl Write, text: &str) -> Result<()> {
    writeln!(out, "{}", text.len())?;
    out.write_all(text.as_bytes())?;
    out.flush()?;
    Ok(())
}
#[cfg(peer_tls)]
fn transfer_marker(value: &str) -> Result<&str> {
    let suffix = value
        .strip_prefix("Transfer581-")
        .ok_or("invalid transfer marker")?;
    if suffix.len() != 16
        || !suffix
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
    {
        return Err("invalid transfer marker".into());
    }
    Ok(value)
}

#[cfg(peer_tls)]
fn idle_trial(name: &str, response: &str) -> Option<bool> {
    if !response.starts_with("221 ") {
        return None;
    }
    match name {
        "invited-live-idle" => Some(false),
        "invited-live-silent" => Some(true),
        _ => None,
    }
}

#[cfg(peer_tls)]
fn member_command(
    input: &mut impl Read,
    mut service: impl FnMut(&[u8]) -> Result<()>,
) -> Result<Option<Vec<u8>>> {
    let mut raw = Vec::with_capacity(513);
    loop {
        service(&raw)?;
        let mut byte = [0];
        match input.read(&mut byte) {
            Ok(0) => return Ok((!raw.is_empty()).then_some(raw)),
            Ok(1) => raw.push(byte[0]),
            Ok(_) => unreachable!("one-byte input buffer"),
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::TimedOut
                        | io::ErrorKind::WouldBlock
                        | io::ErrorKind::Interrupted
                ) =>
            {
                continue;
            }
            Err(error) => return Err(error.into()),
        }
        service(&raw)?;
        if byte[0] == b'\n' || raw.len() == 513 {
            return Ok(Some(raw));
        }
    }
}

#[cfg(peer_tls)]
fn member_output(
    output: &mut impl Write,
    bytes: &[u8],
    mut service: impl FnMut() -> Result<bool>,
) -> Result<usize> {
    if bytes.is_empty() || bytes.len() > 32768 {
        return Err("pending output bound exceeded".into());
    }
    let mut sent = 0;
    for _ in 0..4096 {
        if !service()? {
            return Ok(sent);
        }
        match output.write(&bytes[sent..bytes.len().min(sent + 256)]) {
            Ok(0) => return Err(io::Error::from(io::ErrorKind::WriteZero).into()),
            Ok(count) => sent += count,
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) =>
            {
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => (),
            Err(error) => return Err(error.into()),
        }
        if !service()? || sent == bytes.len() {
            return Ok(sent);
        }
    }
    Err("output attempt bound exceeded".into())
}

#[cfg(peer_tls)]
fn output_progress(result: Result<usize>) -> Result<Option<usize>> {
    match result {
        Ok(sent) => Ok(Some(sent)),
        Err(error)
            if error.downcast_ref::<io::Error>().is_some_and(|e| {
                matches!(
                    e.kind(),
                    io::ErrorKind::WriteZero
                        | io::ErrorKind::BrokenPipe
                        | io::ErrorKind::ConnectionReset
                        | io::ErrorKind::NotConnected
                )
            }) =>
        {
            Ok(None)
        }
        Err(error) => Err(error),
    }
}

#[cfg(peer_tls)]
struct StallOutput<'a> {
    output: &'a mut std::os::unix::net::UnixStream,
    prefix: usize,
    sent: usize,
    stalled: Option<std::time::Instant>,
}
#[cfg(peer_tls)]
impl Write for StallOutput<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if self.sent >= self.prefix {
            if self.stalled.is_none() {
                self.stalled = Some(std::time::Instant::now());
            }
            if self.stalled.unwrap().elapsed() < std::time::Duration::from_secs(16) {
                return Err(io::ErrorKind::WouldBlock.into());
            }
        }
        let limit = if self.sent < self.prefix {
            bytes.len().min(self.prefix - self.sent)
        } else {
            bytes.len()
        };
        let sent = self.output.write(&bytes[..limit])?;
        self.sent += sent;
        if self.sent == self.prefix && self.stalled.is_none() {
            self.stalled = Some(std::time::Instant::now());
        }
        Ok(sent)
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[cfg(peer_tls)]
fn run_output(mut fixture: Fixture, silent: bool) -> Result<()> {
    use std::{
        net::Shutdown,
        os::{fd::AsFd, unix::net::UnixStream},
        time::{Duration, Instant},
    };
    struct WaitingInput(UnixStream);
    impl Read for WaitingInput {
        fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
            let result = self.0.read(bytes);
            if matches!(&result, Err(error) if error.kind() == io::ErrorKind::WouldBlock) {
                std::thread::sleep(Duration::from_millis(20));
            }
            result
        }
    }
    let socket = UnixStream::from(io::stdin().as_fd().try_clone_to_owned()?);
    socket.set_nonblocking(true)?;
    let mut output = socket.try_clone()?;
    let mut input = WaitingInput(socket);
    let start = Instant::now();
    let mut discarded = [false; 2];
    fn service(
        fixture: &mut Fixture,
        silent: bool,
        discarded: &mut [bool; 2],
        start: Instant,
    ) -> Result<bool> {
        if start.elapsed() >= Duration::from_secs(40) {
            return Err("output trial time bound exceeded".into());
        }
        let Source::Invited(receipt) = &mut fixture.source else {
            return Err("live receipt required".into());
        };
        receipt.service(0, silent, discarded);
        Ok(receipt.sharing())
    }
    // Use the same bounded frame construction for greetings and all replies.
    let greeting_text = "201 Faction570 read-only fixture\r\n";
    let greeting = format!("{}\n{greeting_text}", greeting_text.len());
    let greeting_sent = member_output(&mut output, greeting.as_bytes(), || {
        service(&mut fixture, silent, &mut discarded, start)
    });
    let Some(sent) = output_progress(greeting_sent)? else {
        return fixture.finish();
    };
    if sent != greeting.len() {
        return Err("session expired before greeting".into());
    }
    loop {
        let raw = member_command(&mut input, |_| {
            service(&mut fixture, silent, &mut discarded, start)?;
            Ok(())
        })?;
        let Some(mut raw) = raw else { break };
        let mut reply = if !raw.ends_with(b"\r\n") || raw.len() > 512 {
            Reply::closing("500 invalid command\r\n")
        } else {
            raw.truncate(raw.len() - 2);
            match std::str::from_utf8(&raw) {
                Ok(command) => fixture.command(command)?,
                Err(_) => Reply::closing("500 invalid command\r\n"),
            }
        };
        let article = reply.text.starts_with("220 ");
        let length = reply.text.len();
        let header = format!("{length}\n");
        let mut pending = format!("{header}{}", reply.text).into_bytes();
        reply.text = String::new();
        let mut controlled = StallOutput {
            output: &mut output,
            prefix: header.len() + 4,
            sent: 0,
            stalled: None,
        };
        let progress = if article {
            member_output(&mut controlled, &pending, || {
                let alive = service(&mut fixture, silent, &mut discarded, start)?;
                Ok(alive && fixture.approved() && fixture.project().is_ok())
            })
        } else {
            member_output(controlled.output, &pending, || {
                service(&mut fixture, silent, &mut discarded, start)
            })
        };
        let Some(sent) = output_progress(progress)? else {
            pending.fill(0);
            break;
        };
        let stall_ms = controlled.stalled.map_or(0, |at| at.elapsed().as_millis());
        let complete = sent == pending.len();
        pending.fill(0);
        pending.clear();
        if article {
            let count = sent.saturating_sub(header.len());
            if complete {
                assert!(!silent);
                eprintln!("output587=complete {stall_ms} {count} {length}");
            } else {
                assert!(silent);
                // Stop writes after either endpoint loses authority, while both
                // local deadline checks complete before closing the response.
                while !discarded.iter().all(|value| *value) {
                    service(&mut fixture, silent, &mut discarded, start)?;
                    std::thread::sleep(Duration::from_millis(20));
                }
                assert_eq!(count, 4);
                eprintln!("output587=expired {stall_ms} {count} {length}");
                output.shutdown(Shutdown::Write)?;
                break;
            }
        }
        if !complete || reply.close {
            output.shutdown(Shutdown::Write)?;
            break;
        }
    }
    fixture.finish()
}

#[cfg(peer_tls)]
fn member_trial(name: &str) -> Option<bool> {
    match name {
        "invited-live-early" | "invited-live-wait" => Some(false),
        "invited-live-split" => Some(true),
        _ => None,
    }
}

#[cfg(peer_tls)]
fn run_member(mut fixture: Fixture, silent: bool) -> Result<()> {
    use std::{
        os::{fd::AsFd, unix::net::UnixStream},
        time::{Duration, Instant},
    };
    let mut input = UnixStream::from(io::stdin().as_fd().try_clone_to_owned()?);
    input.set_read_timeout(Some(Duration::from_millis(20)))?;
    let mut output = io::stdout().lock();
    let start = Instant::now();
    let mut discarded = [false; 2];
    let mut header = false;
    let mut partial = false;
    let mut notified = false;
    let Source::Invited(receipt) = &mut fixture.source else {
        return Err("live receipt required".into());
    };
    assert!(!receipt.service(0, silent, &mut discarded));
    frame(&mut output, "201 Faction570 read-only fixture\r\n")?;
    loop {
        let raw = member_command(&mut input, |pending| {
            if start.elapsed() >= Duration::from_secs(40) {
                return Err("member trial time bound exceeded".into());
            }
            let Source::Invited(receipt) = &mut fixture.source else {
                return Err("live receipt required".into());
            };
            let stopped = receipt.service(0, silent, &mut discarded);
            if silent && header && pending == b"ART" && !partial {
                if stopped {
                    return Err("partial command arrived after expiry".into());
                }
                partial = true;
                // Private control frames are consumed by the driver.
                frame(&mut output, "partial\r\n")?;
            }
            if stopped && partial && !notified {
                notified = true;
                frame(&mut output, "discarded\r\n")?;
            }
            Ok(())
        })?;
        let Some(mut raw) = raw else { break };
        if !raw.ends_with(b"\r\n") || raw.len() > 512 {
            frame(&mut output, "500 invalid command\r\n")?;
            break;
        }
        raw.truncate(raw.len() - 2);
        let Ok(command) = std::str::from_utf8(&raw) else {
            frame(&mut output, "500 invalid command\r\n")?;
            break;
        };
        let reply = fixture.command(command)?;
        header |= reply.text.starts_with("221 ");
        frame(&mut output, &reply.text)?;
        if reply.close {
            break;
        }
    }
    fixture.finish()
}

pub fn run() -> Result<()> {
    #[cfg(invited)]
    let mut args = [
        std::env::var("MEMBER_NEWS_ROOT")?,
        std::env::var("MEMBER_NEWS_MODE")?,
    ]
    .into_iter();
    #[cfg(not(invited))]
    let mut args = std::env::args().skip(1);
    let path = PathBuf::from(args.next().ok_or("fresh root required")?);
    let name = args.next().ok_or("mode required")?;
    if args.next().is_some() {
        return Err("unexpected argument".into());
    }
    let token = std::env::var("MEMBER_NEWS_TOKEN")?;
    #[cfg(peer_tls)]
    if name == "invited-live-untrusted" {
        crate::model::rejected_peer();
        return frame(&mut io::stdout().lock(), "502 peer unavailable\r\n");
    }
    #[cfg(peer_tls)]
    let mut fixture = if let Some(suffix) = name.strip_prefix("invited-live") {
        let mode = match suffix {
            "-idle" | "-silent" | "-early" | "-wait" | "-split" | "-drain" | "-stall" => {
                Mode::Invited(Access::Visible)
            }
            _ => Mode::parse(&format!("invited{suffix}"))?,
        };
        let marker = std::env::var("TRANSFER_MARKER")?;
        Fixture::start(&path, mode, token, Some(&marker))?
    } else {
        Fixture::new(&path, Mode::parse(&name)?, token)?
    };
    #[cfg(not(peer_tls))]
    let mut fixture = Fixture::new(&path, Mode::parse(&name)?, token)?;
    #[cfg(peer_tls)]
    if matches!(name.as_str(), "invited-live-drain" | "invited-live-stall") {
        return run_output(fixture, name == "invited-live-stall");
    }
    #[cfg(peer_tls)]
    if let Some(silent) = member_trial(&name) {
        return run_member(fixture, silent);
    }
    let mut input = io::stdin().lock();
    let mut output = io::stdout().lock();
    frame(&mut output, "201 Faction570 read-only fixture\r\n")?;
    loop {
        let mut raw = Vec::new();
        let read = Read::by_ref(&mut input)
            .take(513)
            .read_until(b'\n', &mut raw)?;
        if read == 0 {
            break;
        }
        if !raw.ends_with(b"\r\n") || raw.len() > 512 {
            frame(&mut output, "500 invalid command\r\n")?;
            break;
        }
        raw.truncate(raw.len() - 2);
        let Ok(command) = std::str::from_utf8(&raw) else {
            frame(&mut output, "500 invalid command\r\n")?;
            break;
        };
        let reply = fixture.command(command)?;
        frame(&mut output, &reply.text)?;
        #[cfg(peer_tls)]
        if let Some(silent) = idle_trial(&name, &reply.text) {
            let Source::Invited(receipt) = &mut fixture.source else {
                return Err("live receipt required".into());
            };
            receipt.idle(silent);
            // Private driver synchronization only. Never forwarded to the reader.
            frame(
                &mut output,
                if silent { "expired\r\n" } else { "healthy\r\n" },
            )?;
        }
        if reply.close {
            break;
        }
    }
    fixture.finish()
}
