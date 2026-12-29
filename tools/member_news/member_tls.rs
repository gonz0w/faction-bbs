//! #593 staged only. The receiving board owns the pending member response.
use super::*;

fn ready(f: &mut Fixture) -> Vec<u8> {
    login(f);
    assert!(
        f.command("GROUP faction.local.r1")
            .unwrap()
            .text
            .starts_with("211 ")
    );
    let bytes = f.command("ARTICLE 1").unwrap().text.into_bytes();
    assert!(bytes.starts_with(b"220 ") && bytes.ends_with(b"\r\n.\r\n"));
    bytes
}

#[test]
fn exact_retry_then_stop_before_any_unauthorized_write() {
    for fault in ["member", "hidden", "expiry", "changed"] {
        let owned = Owned::new();
        let mut f = owned.fixture(Mode::Invited(Access::Visible));
        let mut bytes = ready(&mut f);
        if fault == "changed" {
            bytes[10] ^= 1;
        }
        let mut pending = Pending::new(bytes).unwrap();
        let mut discarded = [false; 2];
        let mut attempt = |f: &mut Fixture, now, write: &mut dyn FnMut(&[u8]) -> Result<usize>| {
            pending.step(f, now, true, &mut discarded, write).unwrap()
        };
        if fault != "changed" {
            assert_eq!(
                attempt(&mut f, 0, &mut |b| {
                    assert_eq!(b, b"220 ");
                    Ok(4)
                }),
                Progress::More
            );
            let mut last = None;
            for now in [1, 2] {
                assert_eq!(
                    attempt(&mut f, now, &mut |b| {
                        let snapshot = (b.as_ptr(), b.to_vec());
                        if let Some(previous) = last.replace(snapshot.clone()) {
                            assert_eq!(previous, snapshot);
                        }
                        Ok(0)
                    }),
                    Progress::Wait
                );
            }
        }
        match fault {
            "member" => f.source.status(Status::Revoked).unwrap(),
            "hidden" => {
                let Source::Invited(r) = &mut f.source else {
                    unreachable!()
                };
                r.hide();
            }
            _ => (),
        }
        let now = if fault == "expiry" { 15000 } else { 3 };
        assert_eq!(
            attempt(&mut f, now, &mut |_| panic!("released stale bytes")),
            Progress::Stop
        );
        assert_eq!(pending.accepted, if fault == "changed" { 0 } else { 4 });
        f.finish().unwrap();
    }
}

#[test]
fn bounded_pending_and_exact_incremental_delivery() {
    assert!(Pending::new(vec![]).is_err());
    assert!(Pending::new(vec![0; 32769]).is_err());
    let owned = Owned::new();
    let mut f = owned.fixture(Mode::Invited(Access::Visible));
    let expected = ready(&mut f);
    let mut pending = Pending::new(expected.clone()).unwrap();
    let mut got = Vec::new();
    for _ in 0..128 {
        let result = pending
            .step(&mut f, 0, false, &mut [false; 2], &mut |b| {
                assert!(!b.is_empty() && b.len() <= 256);
                got.extend_from_slice(b);
                Ok(b.len())
            })
            .unwrap();
        if result == Progress::Done {
            break;
        }
        assert_eq!(result, Progress::More);
    }
    assert_eq!(got, expected);
    assert_eq!(pending.accepted, expected.len());
    f.finish().unwrap();
}

#[test]
#[ignore = "requires approved private board and member loopbacks"]
fn verified_member_delivery_and_expiry() {
    for silent in [false, true] {
        let report = trial(silent).unwrap();
        assert!(report.waits > 0);
        assert_eq!(report.received, report.accepted);
        assert_eq!(report.accepted, if silent { 4 } else { report.total });
        assert!(report.total > 4);
        assert_eq!(report.discarded, [silent; 2]);
    }
}

use openssl::ssl::{
    ErrorCode, Ssl, SslContextBuilder, SslFiletype, SslMethod, SslStream, SslVerifyMode, SslVersion,
};
use std::net::{TcpListener, TcpStream};
use std::time::{Duration, Instant};

#[derive(Debug, PartialEq)]
enum Progress {
    More,
    Wait,
    Done,
    Stop,
}

struct Pending {
    bytes: Vec<u8>,
    accepted: usize,
}

impl Pending {
    fn new(bytes: Vec<u8>) -> Result<Self> {
        if bytes.is_empty() || bytes.len() > 32768 {
            return Err("invalid article length".into());
        }
        Ok(Self { bytes, accepted: 0 })
    }

    fn step(
        &mut self,
        f: &mut Fixture,
        now: u64,
        silent: bool,
        discarded: &mut [bool; 2],
        write: &mut dyn FnMut(&[u8]) -> Result<usize>,
    ) -> Result<Progress> {
        let Source::Invited(receipt) = &mut f.source else {
            return Err("missing receipt".into());
        };
        receipt.service(now, silent, discarded);
        if !receipt.sharing()
            || !f.approved()
            || !f
                .retrieve("ARTICLE", "1")
                .is_ok_and(|reply| reply.text.as_bytes() == self.bytes)
        {
            return Ok(Progress::Stop);
        }
        // Retain the original allocation and exact range across WANT_WRITE.
        let width = if self.accepted == 0 { 4 } else { 256 };
        let end = self.bytes.len().min(self.accepted + width);
        let chunk = &self.bytes[self.accepted..end];
        match write(chunk)? {
            0 => return Ok(Progress::Wait),
            n if n == chunk.len() => self.accepted += n,
            _ => return Err("unexpected partial TLS success".into()),
        }
        Ok(if self.accepted == self.bytes.len() {
            Progress::Done
        } else {
            Progress::More
        })
    }
}

impl Drop for Pending {
    fn drop(&mut self) {
        self.bytes.fill(0);
    }
}

// Inject backpressure in the transport under SSL_write_ex, after the handshake.
struct Gate {
    socket: TcpStream,
    blocked: bool,
}
impl Read for Gate {
    fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
        self.socket.read(b)
    }
}
impl Write for Gate {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        if self.blocked {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        self.socket.write(b)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.socket.flush()
    }
}

fn member_pair() -> Result<(SslStream<Gate>, SslStream<TcpStream>)> {
    let root =
        PathBuf::from(std::env::var_os("MEMBER_TLS_FIXTURES").ok_or("missing test identities")?);
    let mut server = SslContextBuilder::new(SslMethod::tls_server())?;
    server.set_min_proto_version(Some(SslVersion::TLS1_3))?;
    server.set_num_tickets(0)?;
    server.set_certificate_file(root.join("trusted.crt"), SslFiletype::PEM)?;
    server.set_private_key_file(root.join("trusted.key"), SslFiletype::PEM)?;
    server.check_private_key()?;
    let mut client = SslContextBuilder::new(SslMethod::tls_client())?;
    client.set_ca_file(root.join("local.crt"))?;
    client.set_verify(SslVerifyMode::PEER);
    let mut ssl = Ssl::new(&client.build())?;
    let listener = TcpListener::bind(("127.0.0.1", 0))?;
    let addr = listener.local_addr()?;
    ssl.param_mut().set_ip(addr.ip())?;
    let timeout = Duration::from_secs(3);
    let outbound = TcpStream::connect_timeout(&addr, timeout)?;
    listener.set_nonblocking(true)?;
    let (inbound, peer) = listener.accept()?;
    drop(listener);
    assert_eq!(peer, outbound.local_addr()?);
    for socket in [&inbound, &outbound] {
        socket.set_nonblocking(false)?;
        socket.set_read_timeout(Some(timeout))?;
        socket.set_write_timeout(Some(timeout))?;
    }
    let mut writer = SslStream::new(
        Ssl::new(&server.build())?,
        Gate {
            socket: inbound,
            blocked: false,
        },
    )?;
    let mut reader = SslStream::new(ssl, outbound)?;
    std::thread::scope(|scope| -> Result<()> {
        let handshake = scope.spawn(|| reader.connect());
        writer.accept()?;
        handshake.join().unwrap()?;
        Ok(())
    })?;
    assert_eq!(
        reader.ssl().verify_result(),
        openssl::x509::X509VerifyResult::OK
    );
    assert_eq!(reader.ssl().version_str(), "TLSv1.3");
    writer.get_ref().socket.set_nonblocking(true)?;
    assert_eq!(
        TcpStream::connect_timeout(&addr, timeout)
            .unwrap_err()
            .kind(),
        io::ErrorKind::ConnectionRefused
    );
    Ok((writer, reader))
}

struct Report {
    waits: usize,
    accepted: usize,
    received: usize,
    total: usize,
    discarded: [bool; 2],
}

fn trial(silent: bool) -> Result<Report> {
    let owned = Owned::new();
    let (writer, mut reader) = member_pair()?;
    let mut f = Fixture::start(
        &owned.0.join("session"),
        Mode::Invited(Access::Visible),
        "a".repeat(32),
        Some("Transfer581-5930000000000001"),
    )?;
    let mut pending = Pending::new(ready(&mut f))?;
    let start = Instant::now();
    let (waits, discarded) = deliver(&mut f, writer, &mut pending, silent)?;
    let (accepted, total) = (pending.accepted, pending.bytes.len());
    let complete = !silent;
    let mut data = vec![0; total + 1];
    let mut received = 0;
    while received < data.len() {
        match reader.ssl_read(&mut data[received..]) {
            Ok(0) => return Err("zero length member TLS read".into()),
            Ok(n) => received += n,
            Err(e) if complete && e.code() == ErrorCode::ZERO_RETURN => break,
            // The Rust BIO can surface raw EOF as SYSCALL without a cause.
            // Confirm the transport really closed and never treat this as success.
            Err(e)
                if !complete
                    && e.code() == ErrorCode::SYSCALL
                    && e.io_error().is_none()
                    && e.ssl_error().is_none() =>
            {
                assert_eq!(reader.get_ref().peek(&mut [0; 1])?, 0);
                break;
            }
            // Some OpenSSL builds report an explicit truncation instead.
            Err(e)
                if !complete
                    && e.ssl_error().is_some_and(|stack| {
                        stack
                            .errors()
                            .iter()
                            .any(|reason| reason.reason() == Some("unexpected eof while reading"))
                    }) =>
            {
                break;
            }
            Err(e) => return Err(e.into()),
        }
    }
    assert_eq!(&data[..received], &pending.bytes[..accepted]);
    drop(reader);
    drop(pending);
    f.finish()?;
    eprintln!(
        "member593 silent={silent} waits={waits} accepted={accepted} received={received} pending={} elapsed_ms={}",
        total - accepted,
        start.elapsed().as_millis()
    );
    Ok(Report {
        waits,
        accepted,
        received,
        total,
        discarded,
    })
}

fn deliver(
    f: &mut Fixture,
    mut writer: SslStream<Gate>,
    pending: &mut Pending,
    silent: bool,
) -> Result<(usize, [bool; 2])> {
    let mut discarded = [false; 2];
    let mut waits = 0;
    let start = Instant::now();
    let mut complete = false;
    for _ in 0..2048 {
        if start.elapsed() >= Duration::from_secs(25) {
            return Err("member trial timeout".into());
        }
        writer.get_mut().blocked =
            pending.accepted > 0 && (silent || start.elapsed() < Duration::from_secs(16));
        match pending.step(
            f,
            0,
            silent,
            &mut discarded,
            &mut |b| match writer.ssl_write(b) {
                Ok(0) => Err("empty TLS success".into()),
                Ok(n) => Ok(n),
                Err(e) if e.code() == ErrorCode::WANT_WRITE => Ok(0),
                Err(e) => Err(e.into()),
            },
        )? {
            Progress::Done => {
                complete = true;
                break;
            }
            Progress::Stop => break,
            Progress::Wait => {
                waits += 1;
                std::thread::sleep(Duration::from_millis(20));
            }
            Progress::More => (),
        }
    }
    // Abort any unfinished SSL_write without another TLS operation on this stream.
    if complete {
        writer.shutdown()?;
    }
    drop(writer);
    assert_eq!(complete, !silent);
    if silent {
        let Source::Invited(receipt) = &mut f.source else {
            unreachable!()
        };
        while !discarded.iter().all(|d| *d) && start.elapsed() < Duration::from_secs(25) {
            receipt.service(0, true, &mut discarded);
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    Ok((waits, discarded))
}
