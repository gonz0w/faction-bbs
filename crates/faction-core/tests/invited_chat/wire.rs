//! Bounded, test-only IRC research. The ignored test requires private loopback
//! daemons supplied by the lead; normal tests never open a socket.
use super::*;
use model::Event;
use std::{
    io::{Read, Write},
    net::{Ipv4Addr, Shutdown, SocketAddr, SocketAddrV4, TcpStream},
    os::unix::fs::PermissionsExt,
    path::Path,
    time::{Duration, Instant},
};

const OWNER: &str = "fown100";
const SUBSCRIBER: &str = "fsub100";
const MAX_LINE: usize = 512;

#[test]
fn transport_is_bounded_and_rejects_malformed_frames() {
    let message = Message::parse(b":fown100!u@localhost PRIVMSG #shared :hello\r\n").unwrap();
    assert_eq!(message.nick(), Some(OWNER));
    assert_eq!(message.command, "PRIVMSG");
    assert_eq!(message.params, ["#shared", "hello"]);
    for bad in [
        b"PRIVMSG #shared :hello\n".to_vec(),
        b":nick PRIVMSG #shared :hi\r\nextra".to_vec(),
        b":nick PRIVMSG #shared :\x01ACTION bad\x01\r\n".to_vec(),
        b":nick PRIVMSG #shared :line\rnext\r\n".to_vec(),
        b"PING :\xff\r\n".to_vec(),
        vec![b'x'; MAX_LINE + 1],
    ] {
        assert!(Message::parse(&bad).is_err());
    }
    assert!(command_bytes("PRIVMSG #shared :line\nnext").is_err());
    assert!(command_bytes(&"x".repeat(MAX_LINE - 1)).is_err());
    assert_eq!(
        command_bytes(&"x".repeat(MAX_LINE - 2)).unwrap().len(),
        MAX_LINE
    );
    assert_eq!(fixture_port("49152\n").unwrap(), 49152);
    for bad in ["80", "0", "65536", "127.0.0.1:50000", "50000\n50001"] {
        assert!(fixture_port(bad).is_err());
    }
}

#[test]
fn binding_requires_exact_pending_event_and_fresh_generation() {
    let (mut a, mut b) = (Fixture::new(), Fixture::new());
    let mut link = Link::new(&mut a.board, &mut b.board);
    consent(&mut link, &a.root, &b.root, &a.member, &b.member);
    let mut binding = Binding::new();
    let event = link
        .send(Side::Owner, &a.member, "current live body")
        .unwrap();
    let command = binding.prepare(event.clone()).unwrap();
    assert!(
        binding.prepare(event).is_err(),
        "one outstanding event per direction"
    );
    let frame = format!(":{OWNER}!u@localhost {command}\r\n");
    for bad in [
        frame.replace(OWNER, "forged"),
        frame.replace("#shared", "#private"),
        frame.replace("current live body", "forged body"),
        frame.replace(" 1 ", " 18446744073709551616 "),
        frame.replace("current live body", "\x01ACTION bad\x01"),
    ] {
        assert!(binding.accept(Side::Subscriber, bad.as_bytes()).is_err());
    }
    assert!(binding.accept(Side::Owner, frame.as_bytes()).is_err());
    let received = binding.accept(Side::Subscriber, frame.as_bytes()).unwrap();
    let delivery = link.deliver(Side::Subscriber, &b.member, received).unwrap();
    assert_eq!(delivery.body, "current live body");
    assert_eq!(delivery.origin, "same@owner-board");
    assert!(binding.accept(Side::Subscriber, frame.as_bytes()).is_err());
    link.disconnect();
    link.reconnect();
    consent(&mut link, &a.root, &b.root, &a.member, &b.member);
    binding = Binding::new();
    binding
        .prepare(
            link.send(Side::Owner, &a.member, "current live body")
                .unwrap(),
        )
        .unwrap();
    assert!(
        binding.accept(Side::Subscriber, frame.as_bytes()).is_err(),
        "old nonce cannot bind new sequence one"
    );
    let oversized = link
        .send(Side::Subscriber, &b.member, &"x".repeat(MAX_BODY))
        .unwrap();
    assert!(
        binding.prepare(oversized).is_err(),
        "IRC envelope reduces the model body ceiling; never truncate"
    );
}

#[test]
#[ignore = "manual: two linked ngIRCd 29 daemons in FACTION_IRC_FIXTURE; private loopback only"]
fn two_boards_over_irc() {
    let deadline = Instant::now() + Duration::from_secs(90);
    let fixture = WireFixture::load().expect("private fixture required");
    let mut owner = Client::connect(&fixture, Side::Owner, deadline).unwrap();
    let mut subscriber = Client::connect(&fixture, Side::Subscriber, deadline).unwrap();
    owner.online(SUBSCRIBER).unwrap();
    owner.join().unwrap();
    owner.send("MODE #shared +ins").unwrap();
    owner.send("MODE #shared").unwrap();
    let modes = owner.wait(|m| m.command == "324").unwrap();
    assert!(
        modes
            .params
            .iter()
            .any(|p| p.starts_with('+') && ['i', 'n', 's'].iter().all(|c| p.contains(*c))),
        "invite-only, no-external and secret modes required"
    );
    subscriber.denied_join().unwrap();
    invite_join(&mut owner, &mut subscriber).unwrap();

    let (mut a, mut b) = (Fixture::new(), Fixture::new());
    let mut leases = Vec::new();
    for (f, private) in [(&mut a, true), (&mut b, false)] {
        f.board.chat_create(&f.root, CHANNEL, private).unwrap();
        if private {
            f.board.chat_allow(&f.root, CHANNEL, "same", true).unwrap();
        }
        let lease = f.board.chat_open(&f.member).unwrap();
        f.board.chat_join(&lease, CHANNEL).unwrap();
        f.board
            .chat_send(&lease, CHANNEL, 1, "local same-name only", ChatKind::Say)
            .unwrap();
        leases.push(lease);
    }
    let mut link = Link::new(&mut a.board, &mut b.board);
    assert!(link.send(Side::Owner, &a.member, "before consent").is_err());
    consent(&mut link, &a.root, &b.root, &a.member, &b.member);
    let mut binding = Binding::new();
    exchange(
        &mut owner,
        &mut subscriber,
        &mut binding,
        &mut link,
        Side::Owner,
        &a.member,
        &b.member,
        "owner live",
    )
    .unwrap();
    exchange(
        &mut subscriber,
        &mut owner,
        &mut binding,
        &mut link,
        Side::Subscriber,
        &b.member,
        &a.member,
        "subscriber live",
    )
    .unwrap();
    owner.no_privmsg().unwrap();
    subscriber.no_privmsg().unwrap();
    for (side, lease) in [(Side::Owner, &leases[0]), (Side::Subscriber, &leases[1])] {
        let rows = link.board(side).chat_read(lease, CHANNEL, 0).unwrap();
        assert_eq!(rows.messages.len(), 1);
        assert_eq!(rows.messages[0].body, "local same-name only");
    }

    let held = link
        .send(Side::Owner, &a.member, "revoked in flight")
        .unwrap();
    owner.send(&binding.prepare(held).unwrap()).unwrap();
    let frame = subscriber.privmsg().unwrap();
    link.board(Side::Subscriber)
        .set_status(&b.root, "same", Status::Revoked)
        .unwrap();
    let event = binding.accept(Side::Subscriber, &frame).unwrap();
    assert!(link.deliver(Side::Subscriber, &b.member, event).is_err());
    assert!(link.send(Side::Owner, &a.member, "revoked").is_err());
    link.board(Side::Subscriber)
        .set_status(&b.root, "same", Status::Approved)
        .unwrap();
    let fresh_member = link
        .board(Side::Subscriber)
        .authenticate("same", &b.secret)
        .unwrap();
    assert!(link.join(Side::Subscriber, &fresh_member).is_err());

    owner
        .send(&format!("KICK #shared {SUBSCRIBER} :research removal"))
        .unwrap();
    subscriber
        .wait(|m| m.command == "KICK" && m.params.get(1).is_some_and(|p| p == SUBSCRIBER))
        .unwrap();
    link.remove(Side::Owner, &a.root).unwrap();
    subscriber.denied_join().unwrap();
    invite_join(&mut owner, &mut subscriber).unwrap();
    consent(&mut link, &a.root, &b.root, &a.member, &fresh_member);
    binding = Binding::new();
    subscriber.no_privmsg().unwrap();
    exchange(
        &mut owner,
        &mut subscriber,
        &mut binding,
        &mut link,
        Side::Owner,
        &a.member,
        &fresh_member,
        "after kick fresh consent",
    )
    .unwrap();

    // Drop the actual TCP connection, not merely a model flag. The owner sees QUIT.
    subscriber.close().unwrap();
    owner
        .wait(|m| m.command == "QUIT" && m.nick() == Some(SUBSCRIBER))
        .unwrap();
    link.disconnect();
    assert!(
        link.send(Side::Owner, &a.member, "no offline queue")
            .is_err()
    );
    // Revocation killed the subscriber's local lease as well. A new join
    // has its own request sequence and cannot read the previous session.
    let board = link.board(Side::Subscriber);
    assert!(
        board
            .chat_send(&leases[1], CHANNEL, 2, "stale lease", ChatKind::Say)
            .is_err()
    );
    leases[1] = board.chat_open(&fresh_member).unwrap();
    board.chat_join(&leases[1], CHANNEL).unwrap();
    assert!(
        board
            .chat_read(&leases[1], CHANNEL, 0)
            .unwrap()
            .messages
            .is_empty()
    );
    for (side, lease, request) in [
        (Side::Owner, &leases[0], 2),
        (Side::Subscriber, &leases[1], 1),
    ] {
        let board = link.board(side);
        board
            .chat_send(
                lease,
                CHANNEL,
                request,
                "local while wire down",
                ChatKind::Say,
            )
            .unwrap();
        let rows = board.chat_read(lease, CHANNEL, 0).unwrap();
        assert_eq!(rows.messages.len(), request as usize);
        assert_eq!(rows.messages.last().unwrap().body, "local while wire down");
    }
    subscriber = Client::connect(&fixture, Side::Subscriber, deadline).unwrap();
    owner.online(SUBSCRIBER).unwrap();
    subscriber.denied_join().unwrap();
    link.reconnect();
    assert!(link.send(Side::Owner, &a.member, "old join").is_err());
    invite_join(&mut owner, &mut subscriber).unwrap();
    consent(&mut link, &a.root, &b.root, &a.member, &fresh_member);
    binding = Binding::new();
    subscriber.no_privmsg().unwrap();
    exchange(
        &mut subscriber,
        &mut owner,
        &mut binding,
        &mut link,
        Side::Subscriber,
        &fresh_member,
        &a.member,
        "only fresh live text",
    )
    .unwrap();
    owner.no_privmsg().unwrap();
    subscriber.no_privmsg().unwrap();
    owner.close().unwrap();
    subscriber.close().unwrap();
}

type WireResult<T> = std::result::Result<T, &'static str>;

struct Message {
    prefix: Option<String>,
    command: String,
    params: Vec<String>,
}
impl Message {
    fn parse(bytes: &[u8]) -> WireResult<Self> {
        if bytes.len() > MAX_LINE || !bytes.ends_with(b"\r\n") {
            return Err("bounded CRLF frame required");
        }
        let line = std::str::from_utf8(&bytes[..bytes.len() - 2]).map_err(|_| "UTF-8 required")?;
        if line.is_empty() || line.chars().any(char::is_control) {
            return Err("control-free IRC line required");
        }
        let (prefix, line) = if let Some(rest) = line.strip_prefix(':') {
            let (prefix, rest) = rest.split_once(' ').ok_or("missing command")?;
            if prefix.is_empty() {
                return Err("empty prefix");
            }
            (Some(prefix.to_string()), rest)
        } else {
            (None, line)
        };
        let (command, mut rest) = line.split_once(' ').unwrap_or((line, ""));
        if command.is_empty()
            || !command
                .bytes()
                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
        {
            return Err("unsupported command syntax");
        }
        let mut params = Vec::new();
        while !rest.is_empty() {
            if params.len() == 15 {
                return Err("too many parameters");
            }
            if let Some(trailing) = rest.strip_prefix(':') {
                params.push(trailing.to_string());
                break;
            }
            let (param, remaining) = rest.split_once(' ').unwrap_or((rest, ""));
            if param.is_empty() {
                return Err("empty middle parameter");
            }
            params.push(param.to_string());
            rest = remaining;
        }
        Ok(Self {
            prefix,
            command: command.to_string(),
            params,
        })
    }
    fn nick(&self) -> Option<&str> {
        self.prefix
            .as_deref()?
            .split_once('!')
            .map(|(nick, _)| nick)
    }
}

fn command_bytes(command: &str) -> WireResult<Vec<u8>> {
    if command.is_empty() || command.len() + 2 > MAX_LINE || command.chars().any(char::is_control) {
        return Err("outbound command exceeds safe IRC frame");
    }
    Ok(format!("{command}\r\n").into_bytes())
}
fn index(side: Side) -> usize {
    match side {
        Side::Owner => 0,
        Side::Subscriber => 1,
    }
}
fn nick(side: Side) -> &'static str {
    match side {
        Side::Owner => OWNER,
        Side::Subscriber => SUBSCRIBER,
    }
}
fn peer(side: Side) -> Side {
    match side {
        Side::Owner => Side::Subscriber,
        Side::Subscriber => Side::Owner,
    }
}

// At most one live event per direction. This correlation is a harness oracle,
// not remote authentication: both original model events remain in this process.
struct Binding<'a> {
    nonce: String,
    pending: [Option<(Event<'a>, String)>; 2],
}
impl<'a> Binding<'a> {
    fn new() -> Self {
        Self {
            nonce: request_id().unwrap(),
            pending: [None, None],
        }
    }
    fn prepare(&mut self, event: Event<'a>) -> WireResult<String> {
        if event.channel != CHANNEL
            || event.body.is_empty()
            || event.body.len() > MAX_BODY
            || event.body.chars().any(char::is_control)
            || event.sequence == 0
        {
            return Err("invalid shared event");
        }
        let slot = index(event.source);
        if self.pending[slot].is_some() {
            return Err("pending event must be resolved first");
        }
        let payload = format!("F100 {} {} {}", self.nonce, event.sequence, event.body);
        let command = format!("PRIVMSG {CHANNEL} :{payload}");
        // Incoming frames also have the server-supplied nick!user@host prefix.
        // Reserve 128 bytes; this profile deliberately accepts less than 512 body bytes.
        if command.len() + 2 + 128 > MAX_LINE {
            return Err("shared text exceeds IRC profile");
        }
        command_bytes(&command)?;
        self.pending[slot] = Some((event, payload));
        Ok(command)
    }
    fn accept(&mut self, target: Side, bytes: &[u8]) -> WireResult<Event<'a>> {
        let message = Message::parse(bytes)?;
        let source = peer(target);
        if message.command != "PRIVMSG"
            || message.nick() != Some(nick(source))
            || message.params.len() != 2
            || message.params[0] != CHANNEL
        {
            return Err("wrong sender, command or channel");
        }
        let slot = index(source);
        let (event, expected) = self.pending[slot].as_ref().ok_or("no pending live event")?;
        let parts: Vec<_> = message.params[1].splitn(4, ' ').collect();
        if parts.len() != 4
            || parts[0] != "F100"
            || parts[1] != self.nonce
            || parts[2].parse::<u64>().ok() != Some(event.sequence)
            || parts[3] != event.body
            || &message.params[1] != expected
        {
            return Err("frame does not match pending generation, sequence and body");
        }
        Ok(self.pending[slot].take().unwrap().0)
    }
}

fn fixture_port(value: &str) -> WireResult<u16> {
    let decimal = value.strip_suffix('\n').unwrap_or(value);
    if decimal.is_empty() || decimal.len() > 5 || !decimal.bytes().all(|b| b.is_ascii_digit()) {
        return Err("decimal high port required");
    }
    let port = decimal.parse::<u16>().map_err(|_| "invalid port")?;
    if port < 49152 {
        return Err("ephemeral high port required");
    }
    Ok(port)
}
struct WireFixture {
    ports: [u16; 2],
    passwords: [String; 2],
}
impl WireFixture {
    fn load() -> WireResult<Self> {
        let path = std::env::var_os("FACTION_IRC_FIXTURE").ok_or("explicit fixture required")?;
        let path = Path::new(&path);
        let meta = fs::symlink_metadata(path).map_err(|_| "fixture unavailable")?;
        if !path.is_absolute() || !meta.is_dir() || meta.permissions().mode() & 0o077 != 0 {
            return Err("absolute private fixture directory required");
        }
        fn read(path: &Path, name: &str) -> WireResult<String> {
            let path = path.join(name);
            let meta = fs::symlink_metadata(&path).map_err(|_| "fixture file unavailable")?;
            if !meta.is_file() || meta.permissions().mode() & 0o077 != 0 || meta.len() > 129 {
                return Err("bounded private regular fixture file required");
            }
            let mut bytes = Vec::new();
            fs::File::open(path)
                .map_err(|_| "fixture read failed")?
                .take(130)
                .read_to_end(&mut bytes)
                .map_err(|_| "fixture read failed")?;
            if bytes.len() > 129 {
                return Err("fixture input too large");
            }
            String::from_utf8(bytes).map_err(|_| "fixture input must be UTF-8")
        }
        let ports = [
            fixture_port(&read(path, "owner.port")?)?,
            fixture_port(&read(path, "subscriber.port")?)?,
        ];
        if ports[0] == ports[1] {
            return Err("independent server ports required");
        }
        let mut passwords = [read(path, "owner.pass")?, read(path, "subscriber.pass")?];
        for password in &mut passwords {
            if password.ends_with('\n') {
                password.pop();
            }
            if !(16..=128).contains(&password.len())
                || !password.bytes().all(|c| c.is_ascii_alphanumeric())
            {
                return Err("synthetic alphanumeric fixture password required");
            }
        }
        Ok(Self { ports, passwords })
    }
}

struct Client {
    stream: TcpStream,
    side: Side,
    deadline: Instant,
    remaining: usize,
}
impl Client {
    fn connect(fixture: &WireFixture, side: Side, deadline: Instant) -> WireResult<Self> {
        if Instant::now() >= deadline {
            return Err("campaign deadline reached");
        }
        let address = SocketAddr::V4(SocketAddrV4::new(
            Ipv4Addr::LOCALHOST,
            fixture.ports[index(side)],
        ));
        let stream = TcpStream::connect_timeout(&address, Duration::from_secs(2))
            .map_err(|_| "loopback connect failed")?;
        stream
            .set_read_timeout(Some(Duration::from_millis(200)))
            .map_err(|_| "timeout setup failed")?;
        stream
            .set_write_timeout(Some(Duration::from_secs(2)))
            .map_err(|_| "timeout setup failed")?;
        let mut client = Self {
            stream,
            side,
            deadline,
            remaining: 4096,
        };
        client.send(&format!("PASS {}", fixture.passwords[index(side)]))?;
        client.send(&format!("NICK {}", nick(side)))?;
        client.send("USER f100 0 * :synthetic wire research")?;
        client.wait(|message| message.command == "001")?;
        Ok(client)
    }
    fn send(&mut self, command: &str) -> WireResult<()> {
        if Instant::now() >= self.deadline {
            return Err("campaign deadline reached");
        }
        self.stream
            .write_all(&command_bytes(command)?)
            .map_err(|_| "IRC write failed")
    }
    fn read(&mut self, deadline: Instant) -> WireResult<Vec<u8>> {
        if self.remaining == 0 {
            return Err("frame budget exhausted");
        }
        self.remaining -= 1;
        let mut bytes = Vec::with_capacity(MAX_LINE);
        loop {
            if Instant::now() >= deadline.min(self.deadline) {
                return Err("IRC barrier timed out");
            }
            let mut byte = [0];
            match self.stream.read(&mut byte) {
                Ok(0) => return Err("IRC connection closed"),
                Ok(_) => {
                    bytes.push(byte[0]);
                    if bytes.len() > MAX_LINE {
                        return Err("IRC frame exceeds limit");
                    }
                    if byte[0] == b'\n' {
                        Message::parse(&bytes)?;
                        return Ok(bytes);
                    }
                }
                Err(error)
                    if matches!(
                        error.kind(),
                        std::io::ErrorKind::WouldBlock
                            | std::io::ErrorKind::TimedOut
                            | std::io::ErrorKind::Interrupted
                    ) => {}
                Err(_) => return Err("IRC read failed"),
            }
        }
    }
    fn next(&mut self, deadline: Instant) -> WireResult<(Message, Vec<u8>)> {
        for _ in 0..256 {
            let bytes = self.read(deadline)?;
            let message = Message::parse(&bytes)?;
            if message.command == "PING" {
                let token = message.params.last().ok_or("missing PING token")?;
                self.send(&format!("PONG :{token}"))?;
                continue;
            }
            return Ok((message, bytes));
        }
        Err("PING flood exceeds barrier budget")
    }
    fn wait(&mut self, predicate: impl Fn(&Message) -> bool) -> WireResult<Message> {
        let deadline = Instant::now() + Duration::from_secs(8);
        for _ in 0..256 {
            let (message, _) = self.next(deadline)?;
            if predicate(&message) {
                return Ok(message);
            }
            if message.command == "ERROR" || message.command == "PRIVMSG" {
                return Err("unexpected IRC error or unsolicited live text");
            }
        }
        Err("barrier frame budget exhausted")
    }
    fn online(&mut self, other: &str) -> WireResult<()> {
        self.send(&format!("ISON {other}"))?;
        let reply = self.wait(|message| message.command == "303")?;
        if !reply
            .params
            .last()
            .is_some_and(|p| p.split(' ').any(|n| n == other))
        {
            return Err("linked peer is not visible online");
        }
        Ok(())
    }
    fn join(&mut self) -> WireResult<()> {
        self.send("JOIN #shared")?;
        self.wait(|message| {
            message.command == "366" && message.params.get(1).is_some_and(|p| p == CHANNEL)
        })?;
        Ok(())
    }
    fn denied_join(&mut self) -> WireResult<()> {
        self.send("JOIN #shared")?;
        self.wait(|message| {
            message.command == "473" && message.params.get(1).is_some_and(|p| p == CHANNEL)
        })?;
        Ok(())
    }
    fn privmsg(&mut self) -> WireResult<Vec<u8>> {
        let deadline = Instant::now() + Duration::from_secs(8);
        for _ in 0..256 {
            let (message, bytes) = self.next(deadline)?;
            if message.command == "PRIVMSG" {
                return Ok(bytes);
            }
            if message.command == "ERROR" {
                return Err("IRC service error");
            }
        }
        Err("live text barrier budget exhausted")
    }
    fn no_privmsg(&mut self) -> WireResult<()> {
        let token = format!(
            "f100{}",
            request_id().map_err(|_| "barrier nonce unavailable")?
        );
        self.send(&format!("PING :{token}"))?;
        self.wait(|m| m.command == "PONG" && m.params.last() == Some(&token))?;
        Ok(())
    }
    fn close(&mut self) -> WireResult<()> {
        self.stream
            .shutdown(Shutdown::Both)
            .map_err(|_| "IRC shutdown failed")
    }
}
impl Drop for Client {
    fn drop(&mut self) {
        let _ = self.stream.shutdown(Shutdown::Both);
    }
}
fn invite_join(owner: &mut Client, subscriber: &mut Client) -> WireResult<()> {
    owner.send(&format!("INVITE {SUBSCRIBER} #shared"))?;
    subscriber.wait(|m| {
        m.command == "INVITE" && m.nick() == Some(OWNER) && m.params == [SUBSCRIBER, CHANNEL]
    })?;
    subscriber.join()?;
    owner.wait(|m| {
        m.command == "JOIN"
            && m.nick() == Some(SUBSCRIBER)
            && m.params.first().is_some_and(|p| p == CHANNEL)
    })?;
    Ok(())
}
#[allow(clippy::too_many_arguments)]
fn exchange<'a>(
    sender: &mut Client,
    receiver: &mut Client,
    binding: &mut Binding<'a>,
    link: &mut Link<'_, 'a>,
    source: Side,
    session: &Session,
    recipient: &Session,
    body: &str,
) -> WireResult<()> {
    if sender.side != source || receiver.side != peer(source) {
        return Err("wrong wire direction");
    }
    let event = link.send(source, session, body)?;
    sender.send(&binding.prepare(event)?)?;
    let frame = receiver.privmsg()?;
    let event = binding.accept(peer(source), &frame)?;
    let delivery = link.deliver(peer(source), recipient, event)?;
    if delivery.body != body || delivery.channel != CHANNEL {
        return Err("delivery mismatch");
    }
    let origin = match source {
        Side::Owner => "same@owner-board",
        Side::Subscriber => "same@subscriber-board",
    };
    if delivery.origin != origin {
        return Err("model origin mismatch");
    }
    if binding.accept(peer(source), &frame).is_ok() {
        return Err("duplicate accepted");
    }
    Ok(())
}
