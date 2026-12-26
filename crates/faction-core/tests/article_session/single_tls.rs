//! #555 staged native carrier. Only verified TLS supplies fragment authority.
use super::*;
use openssl::{
    hash::MessageDigest,
    ssl::{
        Ssl, SslContext, SslContextBuilder, SslFiletype, SslMethod, SslOptions,
        SslSessionCacheMode, SslStream, SslVerifyMode, SslVersion,
    },
    x509::{X509, X509VerifyResult, store::X509StoreBuilder},
};
use std::{
    io::{Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    thread,
    time::{Duration, Instant},
};

fn fixture(name: &str) -> std::path::PathBuf {
    std::path::PathBuf::from(std::env::var_os("PAIRED_PULL_FIXTURES").unwrap()).join(name)
}
fn cert(side: usize) -> X509 {
    X509::from_pem(&fs::read(fixture(&format!("{}.crt", ["owner", "subscriber"][side]))).unwrap())
        .unwrap()
}
fn context(side: usize, server: bool) -> SslContext {
    let name = ["owner", "subscriber"][side];
    let mut b = SslContextBuilder::new(SslMethod::tls()).unwrap();
    b.set_min_proto_version(Some(SslVersion::TLS1_3)).unwrap();
    b.set_max_proto_version(Some(SslVersion::TLS1_3)).unwrap();
    b.set_session_cache_mode(SslSessionCacheMode::OFF);
    b.set_options(SslOptions::NO_TICKET);
    b.set_num_tickets(0).unwrap();
    b.set_max_early_data(0).unwrap();
    b.set_certificate_file(fixture(&format!("{name}.crt")), SslFiletype::PEM)
        .unwrap();
    b.set_private_key_file(fixture(&format!("{name}.key")), SslFiletype::PEM)
        .unwrap();
    b.check_private_key().unwrap();
    let mut trust = X509StoreBuilder::new().unwrap();
    trust.add_cert(cert(1 - side)).unwrap();
    b.set_verify_cert_store(trust.build()).unwrap();
    b.set_verify(
        SslVerifyMode::PEER
            | if server {
                SslVerifyMode::FAIL_IF_NO_PEER_CERT
            } else {
                SslVerifyMode::empty()
            },
    );
    b.set_verify_depth(1);
    b.build()
}
fn pinned(tls: &SslStream<TcpStream>, peer: usize) -> bool {
    tls.ssl().verify_result() == X509VerifyResult::OK
        && tls
            .ssl()
            .peer_certificate()
            .unwrap()
            .digest(MessageDigest::sha256())
            .unwrap()
            .as_ref()
            == cert(peer).digest(MessageDigest::sha256()).unwrap().as_ref()
}
fn key(tls: &SslStream<TcpStream>) -> [u8; 32] {
    let mut value = [0; 32];
    tls.ssl()
        .export_keying_material(&mut value, "EXPORTER-Faction-555", None)
        .unwrap();
    value
}
fn connect_tls(addr: SocketAddr, side: usize) -> SslStream<TcpStream> {
    assert!(addr.ip().is_loopback());
    let socket = TcpStream::connect_timeout(&addr, Duration::from_secs(2)).unwrap();
    socket
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    socket
        .set_write_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    let mut ssl = Ssl::new(&context(side, false)).unwrap();
    ssl.param_mut().set_ip(addr.ip()).unwrap();
    let mut tls = SslStream::new(ssl, socket).unwrap();
    tls.connect().unwrap();
    assert!(pinned(&tls, 1 - side));
    tls
}

struct Native {
    endpoint: Offline,
    tls: SslStream<TcpStream>,
    peer: Binding,
    bytes_sent: usize,
    requested: bool,
    expecting: Option<usize>,
    response_size: Option<usize>,
    received: usize,
    offset: u64,
    origin: Instant,
}

impl Native {
    fn new(endpoint: Endpoint, tls: SslStream<TcpStream>) -> Self {
        assert!(pinned(&tls, 1 - endpoint.side));
        let connection = key(&tls)[..16].try_into().unwrap();
        let endpoint = Offline::new(endpoint, connection, 0);
        let mut peer = endpoint.session.as_ref().unwrap().binding.clone();
        std::mem::swap(&mut peer.sender, &mut peer.recipient);
        Self {
            endpoint,
            tls,
            peer,
            bytes_sent: 0,
            requested: false,
            expecting: None,
            response_size: None,
            received: 0,
            offset: 0,
            origin: Instant::now(),
        }
    }

    fn now(&mut self, supplied: u64) -> u64 {
        let elapsed = u64::try_from(self.origin.elapsed().as_millis()).unwrap();
        self.offset = self.offset.max(supplied.saturating_sub(elapsed));
        elapsed.checked_add(self.offset).unwrap()
    }

    fn stop(&mut self) {
        self.endpoint.stop();
        self.requested = false;
        self.expecting = None;
        self.response_size = None;
        self.received = 0;
        self.peer.connection.fill(0);
        self.peer.generation = Default::default();
        let _ = self.tls.get_ref().shutdown(std::net::Shutdown::Both);
    }

    fn check(&mut self, now: u64) -> Result<(), Failure> {
        self.checked_time(now).map(|_| ())
    }

    fn checked_time(&mut self, now: u64) -> Result<u64, Failure> {
        let now = self.now(now);
        let result = self.endpoint.check(now);
        if result.is_err() {
            self.stop();
        }
        result.map(|()| now)
    }

    fn write(&mut self, bytes: &[u8]) -> Result<(), Failure> {
        if !pinned(&self.tls, 1 - self.endpoint.endpoint.side) {
            self.stop();
            return Err(Stop);
        }
        let mut rest = bytes;
        while !rest.is_empty() {
            self.limit_io()?;
            let sent = self.tls.write(rest).map_err(|_| Stop);
            self.check(0)?;
            match sent {
                Ok(0) | Err(_) => {
                    self.stop();
                    return Err(Stop);
                }
                Ok(sent) => rest = &rest[sent..],
            }
        }
        Ok(())
    }

    fn limit_io(&mut self) -> Result<(), Failure> {
        let now = self.checked_time(0)?;
        let deadline = self.endpoint.deadline().ok_or(Stop)?;
        let timeout = Duration::from_millis(deadline - now).min(Duration::from_secs(2));
        let result = self
            .tls
            .get_ref()
            .set_read_timeout(Some(timeout))
            .and_then(|()| self.tls.get_ref().set_write_timeout(Some(timeout)));
        if result.is_err() {
            self.stop();
            return Err(Stop);
        }
        Ok(())
    }

    fn read_bytes(&mut self, bytes: &mut [u8]) -> Result<(), Failure> {
        let mut rest = bytes;
        while !rest.is_empty() {
            self.limit_io()?;
            let received = self.tls.read(rest).map_err(|_| Stop);
            // Check the old deadline before interpreting a reply which could
            // otherwise replace it. Every syscall uses its remaining budget.
            self.check(0)?;
            match received {
                Ok(0) | Err(_) => return Err(Stop),
                Ok(count) => rest = &mut rest[count..],
            }
        }
        Ok(())
    }

    fn fragment(&mut self, now: u64) -> Result<(), Failure> {
        let now = self.checked_time(now)?;
        if !self.requested {
            self.stop();
            return Err(Stop);
        }
        let chunk = match self.endpoint.send(now, 64) {
            Ok(chunk) => chunk,
            Err(error) => {
                self.stop();
                return Err(error);
            }
        };
        self.send_fragment(&chunk)?;
        if !self.endpoint.pending() {
            self.requested = false;
        }
        Ok(())
    }

    fn pull(&mut self, now: u64) -> Result<(), Failure> {
        self.checked_time(now)?;
        if self.expecting.is_some() {
            self.stop();
            return Err(Stop);
        }
        let run = self.endpoint.endpoint.active.as_ref().ok_or(Stop)?;
        let position = run.receipts.len() + 1;
        let binding = self.endpoint.session.as_ref().ok_or(Stop)?.binding.clone();
        self.write(format!("X555 PULL {position}\r\n").as_bytes())?;
        self.write(
            &heartbeat(
                b'P',
                &Challenge {
                    binding,
                    serial: position as u64,
                    sent: 0,
                },
            )[1..],
        )?;
        self.expecting = Some(position);
        Ok(())
    }

    fn send_fragment(&mut self, chunk: &Chunk) -> Result<(), Failure> {
        if chunk.offset == 0 {
            let size = self
                .endpoint
                .session
                .as_ref()
                .and_then(|run| run.pending.as_ref())
                .map(|pending| pending.bytes.len())
                .ok_or(Stop)?;
            self.write(format!("290 {} {size}\r\n", chunk.transfer).as_bytes())?;
        }
        let mut bytes = vec![b'D'];
        bytes.extend_from_slice(&(chunk.transfer as u64).to_be_bytes());
        bytes.extend_from_slice(&(chunk.offset as u32).to_be_bytes());
        bytes.push(u8::try_from(chunk.bytes.len()).map_err(|_| Stop)?);
        bytes.extend_from_slice(&chunk.bytes);
        self.write(&bytes)?;
        self.bytes_sent += chunk.bytes.len();
        Ok(())
    }

    fn probe(&mut self, now: u64) -> Result<bool, Failure> {
        let now = self.checked_time(now)?;
        let challenge = match self.endpoint.challenge(now) {
            Ok(challenge) => challenge,
            Err(error) => {
                self.stop();
                return Err(error);
            }
        };
        let Some(challenge) = challenge else {
            return Ok(false);
        };
        self.write(&heartbeat(b'H', &challenge))?;
        Ok(true)
    }

    fn read(&mut self, now: u64) -> Result<Option<Outcome>, Failure> {
        let now = self.now(now);
        let result = self
            .endpoint
            .check(now)
            .and_then(|()| self.read_current(now));
        let after = self.now(now);
        let result = result.and_then(|outcome| self.endpoint.check(after).map(|()| outcome));
        if result.is_err() {
            self.stop();
        }
        result
    }

    fn read_current(&mut self, now: u64) -> Result<Option<Outcome>, Failure> {
        if !pinned(&self.tls, 1 - self.endpoint.endpoint.side) {
            return Err(Stop);
        }
        let mut tag = [0];
        self.read_bytes(&mut tag)?;
        match tag[0] {
            b'X' => {
                let line = self.line(b'X')?;
                let position = number_line(&line, "X555 PULL ")?;
                let mut bytes = [0; 128];
                self.read_bytes(&mut bytes)?;
                let request = parse_heartbeat(&bytes)?;
                let run = self.endpoint.session.as_ref().ok_or(Stop)?;
                let pending = run.pending.as_ref().ok_or(Stop)?;
                if self.requested
                    || !run.binding.peer(&request.binding)
                    || request.sent != 0
                    || request.serial != position as u64
                    || pending.record.position != Some(position)
                {
                    return Err(Stop);
                }
                self.requested = true;
                Ok(None)
            }
            b'2' => {
                let line = self.line(b'2')?;
                let position = self.expecting.ok_or(Stop)?;
                let size = number_line(&line, &format!("290 {position} "))?;
                if self.response_size.is_some() || !(1..=MAX_RESPONSE).contains(&size) {
                    return Err(Stop);
                }
                self.response_size = Some(size);
                self.read_current(now)
            }
            b'D' => {
                let mut header = [0; 13];
                self.read_bytes(&mut header)?;
                let transfer = usize::try_from(u64::from_be_bytes(header[..8].try_into().unwrap()))
                    .map_err(|_| Stop)?;
                if self.expecting != Some(transfer) {
                    return Err(Stop);
                }
                let offset = u32::from_be_bytes(header[8..12].try_into().unwrap()) as usize;
                let count = header[12] as usize;
                if !(1..=64).contains(&count) {
                    return Err(Stop);
                }
                let mut bytes = vec![0; count];
                self.read_bytes(&mut bytes)?;
                let total = self.response_size.ok_or(Stop)?;
                self.received = self.received.checked_add(count).ok_or(Stop)?;
                if self.received > total {
                    return Err(Stop);
                }
                // The peer and integrity originate in this exact TLS carrier.
                // Received record fields never mint their own authority.
                let chunk = Chunk::authenticated(self.peer.clone(), transfer, offset, bytes);
                let now = self.now(now);
                let result = self.endpoint.receive(now, &chunk)?;
                if result.is_some() {
                    if self.received != total {
                        return Err(Stop);
                    }
                    self.expecting = None;
                    self.response_size = None;
                    self.received = 0;
                } else if self.received == total {
                    return Err(Stop);
                }
                Ok(result)
            }
            tag @ (b'H' | b'R') => {
                let mut bytes = [0; 128];
                self.read_bytes(&mut bytes)?;
                let now = self.checked_time(now)?;
                let challenge = parse_heartbeat(&bytes)?;
                if tag == b'H' {
                    let reply = self.endpoint.answer(now, &challenge)?;
                    self.write(&heartbeat(b'R', &reply.challenge))?;
                } else {
                    self.endpoint.reply(
                        now,
                        &Reply {
                            binding: self.peer.clone(),
                            challenge,
                        },
                    )?;
                }
                Ok(None)
            }
            _ => Err(Stop),
        }
    }

    fn end(&mut self) {
        let _ = self.write(b"Q");
        self.stop();
    }

    fn line(&mut self, first: u8) -> Result<String, Failure> {
        let mut bytes = vec![first];
        while bytes.len() < 96 {
            let mut byte = [0];
            self.read_bytes(&mut byte)?;
            bytes.push(byte[0]);
            if bytes.ends_with(b"\r\n") {
                return String::from_utf8(bytes).map_err(|_| Stop);
            }
        }
        Err(Stop)
    }
}

fn number_line(line: &str, prefix: &str) -> Result<usize, Failure> {
    let value = line
        .strip_prefix(prefix)
        .and_then(|line| line.strip_suffix("\r\n"))
        .ok_or(Stop)?;
    let number = value.parse::<usize>().map_err(|_| Stop)?;
    if number == 0 || value != number.to_string() {
        return Err(Stop);
    }
    Ok(number)
}

impl Drop for Native {
    fn drop(&mut self) {
        self.stop();
    }
}

fn heartbeat(tag: u8, challenge: &Challenge) -> Vec<u8> {
    let mut bytes = vec![tag];
    let b = &challenge.binding;
    bytes.extend_from_slice(&b.sender);
    bytes.extend_from_slice(&b.recipient);
    bytes.extend_from_slice(&b.connection);
    for generation in &b.generation {
        assert_eq!(generation.len(), 32);
        bytes.extend_from_slice(generation.as_bytes());
    }
    bytes.extend_from_slice(&challenge.serial.to_be_bytes());
    bytes.extend_from_slice(&challenge.sent.to_be_bytes());
    bytes
}

fn parse_heartbeat(bytes: &[u8; 128]) -> Result<Challenge, Failure> {
    Ok(Challenge {
        binding: Binding {
            sender: bytes[..16].try_into().unwrap(),
            recipient: bytes[16..32].try_into().unwrap(),
            connection: bytes[32..48].try_into().unwrap(),
            generation: [
                std::str::from_utf8(&bytes[48..80])
                    .map_err(|_| Stop)?
                    .into(),
                std::str::from_utf8(&bytes[80..112])
                    .map_err(|_| Stop)?
                    .into(),
            ],
        },
        serial: u64::from_be_bytes(bytes[112..120].try_into().unwrap()),
        sent: u64::from_be_bytes(bytes[120..128].try_into().unwrap()),
    })
}

fn carrier() -> (SslStream<TcpStream>, SslStream<TcpStream>, SocketAddr) {
    let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).unwrap();
    let addr = listener.local_addr().unwrap();
    listener.set_nonblocking(true).unwrap();
    let worker = thread::spawn(move || {
        let until = Instant::now() + Duration::from_secs(5);
        let raw = loop {
            match listener.accept() {
                Ok((raw, _)) => break raw,
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    assert!(Instant::now() < until);
                    thread::sleep(Duration::from_millis(2));
                }
                Err(e) => panic!("accept {e}"),
            }
        };
        raw.set_nonblocking(false).unwrap();
        raw.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        raw.set_write_timeout(Some(Duration::from_secs(2))).unwrap();
        let mut tls = SslStream::new(Ssl::new(&context(A, true)).unwrap(), raw).unwrap();
        tls.accept().unwrap();
        assert!(pinned(&tls, B));
        tls
    });
    let b = connect_tls(addr, B);
    let a = worker.join().unwrap();
    assert!(TcpStream::connect_timeout(&addr, Duration::from_millis(100)).is_err());
    (a, b, addr)
}

fn pair() -> (Native, Native, Owned) {
    let (mut a, mut b, owned) = super::super::super::boards();
    super::super::super::connect(&mut a, &mut b);
    let (ta, tb, _) = carrier();
    (Native::new(a, ta), Native::new(b, tb), owned)
}

fn stage(source: &mut Native, text: &str) -> i64 {
    let post = source.endpoint.endpoint.site.post(text);
    assert!(source.endpoint.endpoint.stage(post));
    let now = source.checked_time(0).unwrap();
    source.endpoint.prepare(now).unwrap();
    post
}

#[test]
fn one_response_each_way_uses_exact_tls_and_one_text_transfer() {
    let (mut a, mut b, _owned) = pair();
    for side in [A, B] {
        let (source, reader) = if side == A {
            (&mut a, &mut b)
        } else {
            (&mut b, &mut a)
        };
        let local = reader.endpoint.endpoint.site.local();
        stage(source, "single mutually authenticated handoff\n.dot");
        reader.pull(0).unwrap();
        assert_eq!(source.read(0), Ok(None));
        let expected = source
            .endpoint
            .session
            .as_ref()
            .unwrap()
            .pending
            .as_ref()
            .unwrap()
            .bytes
            .len();
        while source.endpoint.pending() {
            source.fragment(0).unwrap();
            assert_eq!(
                reader.read(0),
                Ok(if source.endpoint.pending() {
                    None
                } else {
                    Some(New)
                })
            );
        }
        assert_eq!(source.bytes_sent, expected);
        assert_eq!(reader.endpoint.endpoint.visible().len(), 1);
        assert_eq!(reader.endpoint.endpoint.site.local(), local);
    }
    assert!(!a.probe(0).unwrap());
    assert!(a.probe(5_000).unwrap());
    let expected = a
        .endpoint
        .session
        .as_ref()
        .unwrap()
        .challenges
        .last()
        .unwrap()
        .sent
        + EXPIRY;
    assert_eq!(b.read(5_000), Ok(None));
    assert_eq!(a.read(5_000), Ok(None));
    assert_eq!(a.endpoint.deadline(), Some(expected));
    assert_eq!(a.fragment(5_000), Err(Stop));
    a.end();
    b.end();
    assert!(a.endpoint.off() && b.endpoint.off());
}

#[test]
fn partial_withdrawal_never_displays_or_releases_more_text() {
    let (mut a, mut b, _owned) = pair();
    let post = stage(&mut a, "withdraw while response incomplete");
    b.pull(0).unwrap();
    assert_eq!(a.read(0), Ok(None));
    a.fragment(0).unwrap();
    assert_eq!(b.read(0), Ok(None));
    assert!(b.endpoint.endpoint.visible().is_empty());
    assert_eq!(a.endpoint.endpoint.exports(), 1);
    a.endpoint.endpoint.withdraw_at_source(post);
    assert_eq!(a.fragment(1), Err(Stop));
    a.end();
    assert_eq!(b.read(1), Err(Stop));
    assert!(a.endpoint.off() && b.endpoint.off());
}

#[test]
fn authenticated_challenges_use_send_time_and_reject_late_or_stale_replies() {
    let (mut a, mut b, _owned) = pair();
    assert!(!a.probe(0).unwrap());
    assert!(a.probe(5_000).unwrap());
    let expected = a
        .endpoint
        .session
        .as_ref()
        .unwrap()
        .challenges
        .last()
        .unwrap()
        .sent
        + EXPIRY;
    assert!(a.probe(10_000).unwrap());
    assert_eq!(b.read(14_000), Ok(None));
    assert_eq!(a.read(14_000), Ok(None));
    assert_eq!(a.endpoint.deadline(), Some(expected));
    assert_eq!(b.read(14_000), Ok(None));
    assert_eq!(a.read(expected), Err(Stop));
    assert!(a.endpoint.off());

    let (mut a, mut b, _owned) = pair();
    let now = a.checked_time(5_000).unwrap();
    let challenge = a.endpoint.challenge(now).unwrap().unwrap();
    a.write(&heartbeat(b'H', &challenge)).unwrap();
    assert_eq!(b.read(5_000), Ok(None));
    assert_eq!(a.read(5_000), Ok(None));
    b.write(&heartbeat(b'R', &challenge)).unwrap();
    assert_eq!(a.read(6_000), Err(Stop));
    assert!(a.endpoint.off());
}

#[test]
fn reply_arriving_after_deadline_during_blocking_read_cannot_extend_it() {
    let (mut a, mut b, _owned) = pair();
    let now = a.checked_time(5_000).unwrap();
    let challenge = a.endpoint.challenge(now).unwrap().unwrap();
    let worker = thread::spawn(move || {
        thread::sleep(Duration::from_millis(150));
        let _ = b.write(&heartbeat(b'R', &challenge));
    });
    assert_eq!(a.read(14_950), Err(Stop));
    assert!(a.endpoint.off());
    assert!(a.expecting.is_none() && !a.requested);
    worker.join().unwrap();
}

#[test]
fn one_way_loss_expires_independently_and_new_connection_rejects_old_traffic() {
    let (mut a, mut b, _owned) = pair();
    let now = a.checked_time(5_000).unwrap();
    let old = a.endpoint.challenge(now).unwrap().unwrap();
    a.write(&heartbeat(b'H', &old)).unwrap();
    assert_eq!(b.read(5_000), Ok(None));
    // The authenticated reply is intentionally unread. Unrelated sends and
    // incoming traffic cannot extend either endpoint's local deadline.
    assert!(a.probe(10_000).unwrap());
    assert_eq!(a.check(15_000), Err(Stop));
    assert_eq!(b.check(15_000), Err(Stop));
    assert!(a.endpoint.off() && b.endpoint.off());
    let (mut fresh, mut peer, _fresh_owned) = pair();
    peer.write(&heartbeat(b'R', &old)).unwrap();
    assert_eq!(fresh.read(0), Err(Stop));
    assert!(fresh.endpoint.off());
}

#[test]
fn local_exit_removal_and_restore_signal_both_directions_to_stop() {
    for restore in [false, true] {
        let (mut a, mut b, _owned) = pair();
        stage(&mut a, "future local article survives session loss");
        let local = a.endpoint.endpoint.site.local();
        if restore {
            let directory = fixture("restore555");
            let snapshot = directory.join("snapshot");
            let restored = directory.join("restored");
            std::fs::create_dir(&directory).unwrap();
            a.endpoint
                .endpoint
                .site
                .board
                .export_local(&snapshot)
                .unwrap();
            a.endpoint.endpoint.restore(&snapshot, &restored);
        }
        a.end();
        assert_eq!(b.read(0), Err(Stop));
        assert!(a.endpoint.off() && b.endpoint.off());
        assert_eq!(a.endpoint.endpoint.site.local(), local);
        assert_eq!(b.pull(0), Err(Stop));
    }
}

#[test]
fn missing_wrong_connection_direction_position_and_identifier_fail_closed() {
    for fault in 0..7 {
        let (mut a, mut b, _owned) = pair();
        stage(&mut a, "reject invalid private evidence");
        let local = b.endpoint.endpoint.site.local();
        b.pull(0).unwrap();
        assert_eq!(a.read(0), Ok(None));
        let pending = a
            .endpoint
            .session
            .as_mut()
            .unwrap()
            .pending
            .as_mut()
            .unwrap();
        match fault {
            0 => pending.bytes[2] = b'?',
            1 => pending.bytes[6] ^= 1,
            2 => pending.bytes[23] = b'?',
            3 | 4 | 5 => {
                let mut record = pending.record.clone();
                if fault == 3 {
                    std::mem::swap(&mut record.sender, &mut record.recipient);
                }
                if fault == 4 {
                    record.position = Some(2);
                }
                if fault == 5 {
                    record.generation[0] = "0".repeat(32);
                }
                pending.bytes = response(&record, a.peer.connection).unwrap();
            }
            _ => {}
        }
        // A deliberately faulty authenticated publisher sends an altered
        // assertion. Receiver authority still comes solely from live TLS.
        let mut offset = 0;
        loop {
            let pending = a
                .endpoint
                .session
                .as_ref()
                .unwrap()
                .pending
                .as_ref()
                .unwrap();
            let total = pending.bytes.len();
            let end = pending.bytes.len().min(offset + 64);
            let bytes = pending.bytes[offset..end].to_vec();
            let chunk = Chunk::authenticated(
                a.peer.clone(),
                if fault == 6 { 2 } else { 1 },
                offset,
                bytes,
            );
            a.send_fragment(&chunk).unwrap();
            let result = b.read(0);
            if result.is_err() {
                break;
            }
            assert!(result.unwrap().is_none());
            assert!(end < total);
            offset = end;
        }
        assert!(b.endpoint.off());
        assert_eq!(b.endpoint.endpoint.site.local(), local);
    }
}

#[test]
fn response_without_private_pull_is_not_accepted() {
    let (mut a, mut b, _owned) = pair();
    stage(&mut a, "no unsolicited response");
    let chunk = a.endpoint.send(0, 64).unwrap();
    a.send_fragment(&chunk).unwrap();
    assert_eq!(b.read(0), Err(Stop));
    assert!(b.endpoint.off());
}

#[test]
fn private_pull_uses_an_explicit_nntp_extension_command() {
    let (mut a, mut b, _owned) = pair();
    b.pull(0).unwrap();
    let mut prefix = [0; 5];
    a.read_bytes(&mut prefix).unwrap();
    assert_eq!(&prefix, b"X555 ");
}

#[test]
fn termination_record_discards_state_before_transport_eof() {
    let (mut a, mut b, _owned) = pair();
    a.write(b"Q").unwrap();
    assert!(!a.endpoint.off());
    assert_eq!(b.read(0), Err(Stop));
    assert!(b.endpoint.off());
    assert!(b.expecting.is_none() && !b.requested);
}

#[test]
fn negative_status_malformed_lines_and_uncorrelated_success_end_the_session() {
    for line in [
        "400 unavailable\r\n".to_string(),
        "290 2 512\r\n".into(),
        "290 1 0\r\n".into(),
        "290 1 000512\r\n".into(),
        "290 1 999999\r\n".into(),
        "2".repeat(96),
    ] {
        let (mut a, mut b, _owned) = pair();
        b.pull(0).unwrap();
        a.write(line.as_bytes()).unwrap();
        assert_eq!(b.read(0), Err(Stop));
        assert!(b.endpoint.off());
    }
    for line in [
        "X555 PULL 01\r\n".to_string(),
        "X555 PULL 0\r\n".into(),
        "X555 PUSH 1\r\n".into(),
        "X".repeat(96),
    ] {
        let (mut a, mut b, _owned) = pair();
        b.write(line.as_bytes()).unwrap();
        assert_eq!(a.read(0), Err(Stop));
        assert!(a.endpoint.off());
    }
}

#[test]
fn missing_or_mismatched_client_certificate_or_server_trust_cannot_reach_the_greeting() {
    use openssl::{pkey::PKey, ssl::ErrorCode};
    for fault in 0..3 {
        let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).unwrap();
        let addr = listener.local_addr().unwrap();
        listener.set_nonblocking(true).unwrap();
        let worker = thread::spawn(move || {
            let deadline = Instant::now() + Duration::from_secs(5);
            let raw = loop {
                match listener.accept() {
                    Ok((raw, _)) => break raw,
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        assert!(Instant::now() < deadline);
                        thread::sleep(Duration::from_millis(2));
                    }
                    Err(e) => panic!("accept {e}"),
                }
            };
            raw.set_nonblocking(false).unwrap();
            raw.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
            raw.set_write_timeout(Some(Duration::from_secs(2))).unwrap();
            let mut tls = SslStream::new(Ssl::new(&context(A, true)).unwrap(), raw).unwrap();
            let error = tls.accept().unwrap_err();
            assert_eq!(error.code(), ErrorCode::SSL);
        });
        let socket = TcpStream::connect_timeout(&addr, Duration::from_secs(2)).unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        socket
            .set_write_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let ctx = if fault == 2 {
            let mut builder = SslContextBuilder::new(SslMethod::tls()).unwrap();
            builder
                .set_min_proto_version(Some(SslVersion::TLS1_3))
                .unwrap();
            let mut trust = X509StoreBuilder::new().unwrap();
            trust.add_cert(cert(A)).unwrap();
            builder.set_verify_cert_store(trust.build()).unwrap();
            builder.set_verify(SslVerifyMode::PEER);
            builder.build()
        } else {
            context(B, false)
        };
        let mut ssl = Ssl::new(&ctx).unwrap();
        ssl.param_mut().set_ip(addr.ip()).unwrap();
        if fault == 0 {
            ssl.set_certificate(&cert(A)).unwrap();
            let key = PKey::private_key_from_pem(&fs::read(fixture("owner.key")).unwrap()).unwrap();
            ssl.set_private_key(&key).unwrap();
        } else if fault == 1 {
            let mut trust = X509StoreBuilder::new().unwrap();
            trust.add_cert(cert(B)).unwrap();
            ssl.set_verify_cert_store(trust.build()).unwrap();
        }
        let mut tls = SslStream::new(ssl, socket).unwrap();
        if fault != 1 {
            if tls.connect().is_ok() {
                assert!(tls.read(&mut [0]).is_err());
            }
        } else {
            assert_eq!(tls.connect().unwrap_err().code(), ErrorCode::SSL);
            assert_ne!(tls.ssl().verify_result(), X509VerifyResult::OK);
        }
        drop(tls);
        worker.join().unwrap();
        assert!(TcpStream::connect_timeout(&addr, Duration::from_millis(100)).is_err());
    }
}
