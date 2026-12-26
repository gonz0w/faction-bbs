//! #545 standalone native test. Staged under publisher by check_paired_pull.py.
//! It uses the existing private NNTP fixture credentials and test-only X545
//! proof framing. This command is an experiment, with no product adoption.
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

#[derive(Clone, Copy, Debug, PartialEq)]
enum Fault {
    None,
    OtherConnection,
    Substitute,
    Missing,
    Gap,
    Lost,
    Restored,
    Withdrawn,
    ResponseId,
    AfterRelease,
    BeforeProofWithdrawn,
    BeforeProofModerated,
}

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
        .export_keying_material(&mut value, "EXPORTER-Faction-545", None)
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
fn line(tls: &mut SslStream<TcpStream>) -> Result<Vec<u8>, Failure> {
    let mut bytes = Vec::new();
    while bytes.len() < 1024 {
        let mut byte = [0];
        tls.read_exact(&mut byte).map_err(|_| Stop)?;
        bytes.push(byte[0]);
        if bytes.ends_with(b"\r\n") {
            return Ok(bytes);
        }
    }
    Err(Stop)
}
fn serve(mut source: Endpoint, side: usize, fault: Fault) -> (SocketAddr, thread::JoinHandle<()>) {
    let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).unwrap();
    let addr = listener.local_addr().unwrap();
    listener.set_nonblocking(true).unwrap();
    let worker = thread::spawn(move || {
        let mut old = None;
        let count = if fault == Fault::OtherConnection {
            2
        } else {
            1
        };
        for round in 0..count {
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
            let mut tls = SslStream::new(Ssl::new(&context(side, true)).unwrap(), raw).unwrap();
            tls.accept().unwrap();
            assert!(pinned(&tls, 1 - side));
            let binding = key(&tls);
            tls.write_all(b"201 read only\r\n").unwrap();
            if count == 2 && round == 0 {
                old = Some(binding);
                assert_eq!(line(&mut tls).unwrap(), b"QUIT\r\n");
                tls.write_all(b"205 closing\r\n").unwrap();
                continue;
            }
            let mut selected = false;
            let mut publication = None;
            let mut served = false;
            for _ in 0..12 {
                let Ok(command) = line(&mut tls) else { break };
                match command.as_slice() {
                    b"GROUP faction.invited\r\n" => {
                        selected = true;
                        tls.write_all(b"211 1 1 1 faction.invited\r\n").unwrap();
                    }
                    b"ARTICLE 1\r\n" if selected => {
                        if served {
                            tls.write_all(b"400 unavailable\r\n").unwrap();
                            break;
                        }
                        if publication.is_none() {
                            if fault == Fault::Withdrawn {
                                let post =
                                    source.active.as_ref().unwrap().pending.as_ref().unwrap().0;
                                source.withdraw_at_source(post);
                            }
                            if fault == Fault::Restored {
                                let snapshot = fixture("snapshot");
                                let restored = fixture("restored");
                                source.site.board.export_local(&snapshot).unwrap();
                                source.restore(&snapshot, &restored);
                            }
                            let local = source.site.local();
                            let (packet, grant) = match release_retained(&mut source) {
                                Ok(released) => released,
                                Err(Stop) => {
                                    tls.write_all(b"400 unavailable\r\n").unwrap();
                                    break;
                                }
                                Err(e) => panic!("unexpected release {e:?}"),
                            };
                            assert_eq!(source.site.local(), local);
                            let (packet, grant) = if fault == Fault::Gap {
                                let post = source.site.post("second instead of first");
                                assert!(source.stage(post));
                                release_retained(&mut source).unwrap()
                            } else {
                                (packet, grant)
                            };
                            publication = Some((
                                packet.record.wire.clone(),
                                packet.original.unwrap().stream().unwrap(),
                                grant,
                            ));
                        }
                        let (wire, _, _) = publication.as_ref().unwrap();
                        let changed;
                        let wire = if fault == Fault::Substitute {
                            let article = Article::parse(wire.as_bytes()).unwrap();
                            changed = Article::new(article.headers().clone(), "substituted".into())
                                .unwrap()
                                .to_wire()
                                .unwrap();
                            &changed
                        } else {
                            wire
                        };
                        let id = if fault == Fault::ResponseId {
                            "<wrong@response.invalid>".into()
                        } else {
                            identity(wire).unwrap()
                        };
                        tls.write_all(format!("220 1 {id} article\r\n").as_bytes())
                            .unwrap();
                        if fault == Fault::Lost {
                            tls.write_all(&wire.as_bytes()[..wire.len() / 2]).unwrap();
                            break;
                        }
                        for part in wire.as_bytes().split_inclusive(|b| *b == b'\n') {
                            if part.starts_with(b".") {
                                tls.write_all(b".").unwrap();
                            }
                            tls.write_all(part).unwrap();
                        }
                        tls.write_all(b".\r\n").unwrap();
                        served = true;
                        if matches!(
                            fault,
                            Fault::BeforeProofWithdrawn | Fault::BeforeProofModerated
                        ) {
                            let post = source.active.as_ref().unwrap().publisher.exports()[0].1;
                            if fault == Fault::BeforeProofWithdrawn {
                                source.withdraw_at_source(post);
                            } else {
                                source.moderate_at_source(post);
                            }
                        }
                    }
                    b"X545\r\n" if publication.is_some() => {
                        if fault == Fault::Missing {
                            tls.write_all(b"500 no publication evidence\r\n").unwrap();
                            continue;
                        }
                        let (wire, assertion, grant) = publication.as_ref().unwrap();
                        let current = source.active.as_ref().and_then(|run| {
                            let site = &mut source.site;
                            site.board
                                .invited_article(&site.author, run.publisher.invitation(), &grant.1)
                                .ok()
                        });
                        if current.as_ref() != Some(wire) {
                            drop(publication.take());
                            source.stop();
                            tls.write_all(b"400 unavailable\r\n").unwrap();
                            break;
                        }
                        let bytes = assertion.bytes.get_ref();
                        tls.write_all(format!("290 {}\r\n", bytes.len()).as_bytes())
                            .unwrap();
                        let sent = old.unwrap_or(binding);
                        if old.is_some() {
                            assert!(sent != binding);
                        }
                        tls.write_all(&sent).unwrap();
                        tls.write_all(bytes).unwrap();
                        if fault == Fault::AfterRelease {
                            let post = source.active.as_ref().unwrap().publisher.exports()[0].1;
                            source.withdraw_at_source(post);
                        }
                        // One authorized network handoff. Discard outbound
                        // bytes instead of keeping a cache for retransmission.
                        publication = None;
                    }
                    b"QUIT\r\n" => {
                        tls.write_all(b"205 closing\r\n").unwrap();
                        break;
                    }
                    _ => tls.write_all(b"500 unsupported\r\n").unwrap(),
                }
            }
            source.stop();
            assert!(source.off());
        }
    });
    (addr, worker)
}

fn release_retained(source: &mut Endpoint) -> Result<(Delivery, Grant), Failure> {
    let run = source.active.as_mut().ok_or(Stop)?;
    let grant = run.pending.take().ok_or(Stop)?;
    let result = run
        .publisher
        .release_retained(&mut source.site, grant, &run.receipts);
    if matches!(result, Err(Stop)) {
        source.stop();
    }
    result
}

#[test]
fn another_connection_cannot_supply_publication_evidence() {
    let (mut a, mut b, _dir) = super::super::super::boards();
    super::super::super::connect(&mut a, &mut b);
    let post = a.site.post("future consented article");
    assert!(a.stage(post));
    let (addr, worker) = serve(a, A, Fault::OtherConnection);
    let mut old = connect_tls(addr, B);
    assert!(line(&mut old).unwrap().starts_with(b"201 "));
    old.write_all(b"QUIT\r\n").unwrap();
    assert!(line(&mut old).unwrap().starts_with(b"205 "));
    drop(old);
    let mut current = connect_tls(addr, B);
    assert!(line(&mut current).unwrap().starts_with(b"201 "));
    assert_eq!(pull_bound(&mut b, &mut current, A), Err(Stop));
    assert!(b.off());
    drop(current);
    worker.join().unwrap();
    assert!(TcpStream::connect_timeout(&addr, Duration::from_millis(100)).is_err());
}

// This is the only native issuer of a receiving Assertion. Both its bytes and
// its peer identity come from this pinned live TLS connection. The exporter is
// connection binding, not evidence of a remote author's consent.
struct Pulled {
    data: Vec<u8>,
    proof: Vec<u8>,
    peer: usize,
}
impl Pulled {
    fn accept(&self, receiver: &mut Endpoint) -> Result<Outcome, Failure> {
        let mut assertion = Assertion {
            peer: PEERS[self.peer],
            bytes: std::io::Cursor::new(self.proof.clone()),
            chunk: 64,
        };
        receiver.read_streams(&mut self.data.as_slice(), &mut assertion)
    }
}
fn fetch_bound(tls: &mut SslStream<TcpStream>, peer: usize) -> Result<Pulled, Failure> {
    let result = (|| {
        if peer > 1 || !pinned(tls, peer) {
            return Err(Stop);
        }
        tls.write_all(b"GROUP faction.invited\r\n")
            .map_err(|_| Stop)?;
        if line(tls)? != b"211 1 1 1 faction.invited\r\n" {
            return Err(Stop);
        }
        tls.write_all(b"ARTICLE 1\r\n").map_err(|_| Stop)?;
        let response = line(tls)?;
        if !response.starts_with(b"220 1 ") {
            return Err(Stop);
        }
        let mut article = Vec::new();
        loop {
            let mut part = line(tls)?;
            if part == b".\r\n" {
                break;
            }
            if part.starts_with(b"..") {
                part.remove(0);
            }
            if part.len() > 4096 - article.len() {
                return Err(Stop);
            }
            article.extend_from_slice(&part);
        }
        let id = identity(std::str::from_utf8(&article).map_err(|_| Stop)?)?;
        if response != format!("220 1 {id} article\r\n").as_bytes() {
            return Err(Stop);
        }
        tls.write_all(b"X545\r\n").map_err(|_| Stop)?;
        let header = line(tls)?;
        let length = std::str::from_utf8(&header)
            .map_err(|_| Stop)?
            .strip_prefix("290 ")
            .and_then(|s| s.strip_suffix("\r\n"))
            .and_then(|s| s.parse::<usize>().ok())
            .filter(|n| *n <= stream::MAX_FRAME)
            .ok_or(Stop)?;
        let mut connection = [0; 32];
        tls.read_exact(&mut connection).map_err(|_| Stop)?;
        if connection != key(tls) {
            return Err(Stop);
        }
        let mut proof = vec![0; length];
        tls.read_exact(&mut proof).map_err(|_| Stop)?;
        let mut record = stream::decode(&mut proof.as_slice(), true)?;
        record.wire = String::from_utf8(article).map_err(|_| Stop)?;
        let data = stream::encode(&record)?;
        Ok(Pulled { data, proof, peer })
    })();
    result
}
fn pull_bound(
    receiver: &mut Endpoint,
    tls: &mut SslStream<TcpStream>,
    peer: usize,
) -> Result<Outcome, Failure> {
    let result = fetch_bound(tls, peer).and_then(|delivery| delivery.accept(receiver));
    if result.is_err() {
        receiver.stop();
    }
    result
}

#[test]
fn mutually_authenticated_pull_preserves_local_reading_and_suppresses_duplicates() {
    for side in [A, B] {
        let (mut a, mut b, _dir) = super::super::super::boards();
        super::super::super::connect(&mut a, &mut b);
        let (mut source, mut reader) = if side == A { (a, b) } else { (b, a) };
        let post = source.site.post("future consented article\n.dot-stuffed");
        assert!(source.stage(post));
        let local = reader.site.local();
        let (addr, worker) = serve(source, side, Fault::None);
        let mut tls = connect_tls(addr, 1 - side);
        assert!(line(&mut tls).unwrap().starts_with(b"201 "));
        let delivered = fetch_bound(&mut tls, side).unwrap();
        assert_eq!(delivered.accept(&mut reader), Ok(New));
        // Retry the same already delivered observation locally. The source
        // performs only one authorized network handoff.
        assert_eq!(delivered.accept(&mut reader), Ok(Duplicate));
        assert_eq!(reader.visible().len(), 1);
        assert_eq!(reader.site.local(), local);
        tls.write_all(b"QUIT\r\n").unwrap();
        assert!(line(&mut tls).unwrap().starts_with(b"205 "));
        drop(tls);
        worker.join().unwrap();
        reader.stop();
        assert!(reader.off());
        assert_eq!(delivered.accept(&mut reader), Err(Stop));
        assert!(TcpStream::connect_timeout(&addr, Duration::from_millis(100)).is_err());
    }
}

#[test]
fn uncertain_or_unauthorized_handoffs_end_the_reader_session() {
    for fault in [
        Fault::Substitute,
        Fault::Missing,
        Fault::Gap,
        Fault::Lost,
        Fault::Restored,
        Fault::Withdrawn,
    ] {
        let (mut a, mut b, _dir) = super::super::super::boards();
        super::super::super::connect(&mut a, &mut b);
        let post = a.site.post("hold for fresh authorization");
        assert!(a.stage(post));
        let local = b.site.local();
        let (addr, worker) = serve(a, A, fault);
        let mut tls = connect_tls(addr, B);
        assert!(line(&mut tls).unwrap().starts_with(b"201 "));
        assert_eq!(pull_bound(&mut b, &mut tls, A), Err(Stop), "{fault:?}");
        assert!(b.off());
        assert_eq!(b.site.local(), local);
        drop(tls);
        worker.join().unwrap();
        assert!(TcpStream::connect_timeout(&addr, Duration::from_millis(100)).is_err());
    }
}

#[test]
fn mismatched_client_certificate_or_server_trust_cannot_reach_the_greeting() {
    use openssl::{pkey::PKey, ssl::ErrorCode};
    for wrong_client in [true, false] {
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
        let mut ssl = Ssl::new(&context(B, false)).unwrap();
        ssl.param_mut().set_ip(addr.ip()).unwrap();
        if wrong_client {
            ssl.set_certificate(&cert(A)).unwrap();
            let key = PKey::private_key_from_pem(&fs::read(fixture("owner.key")).unwrap()).unwrap();
            ssl.set_private_key(&key).unwrap();
        } else {
            let mut trust = X509StoreBuilder::new().unwrap();
            trust.add_cert(cert(B)).unwrap();
            ssl.set_verify_cert_store(trust.build()).unwrap();
        }
        let mut tls = SslStream::new(ssl, socket).unwrap();
        if wrong_client {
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

#[test]
fn mismatched_nntp_response_identifier_ends_the_session() {
    let (mut a, mut b, _dir) = super::super::super::boards();
    super::super::super::connect(&mut a, &mut b);
    let post = a.site.post("exact response identifier");
    assert!(a.stage(post));
    let (addr, worker) = serve(a, A, Fault::ResponseId);
    let mut tls = connect_tls(addr, B);
    assert!(line(&mut tls).unwrap().starts_with(b"201 "));
    assert_eq!(pull_bound(&mut b, &mut tls, A), Err(Stop));
    assert!(b.off());
    drop(tls);
    worker.join().unwrap();
    assert!(TcpStream::connect_timeout(&addr, Duration::from_millis(100)).is_err());
}

#[test]
fn withdrawal_after_release_cannot_serve_a_cached_duplicate() {
    let (mut a, mut b, _dir) = super::super::super::boards();
    super::super::super::connect(&mut a, &mut b);
    let post = a.site.post("revoke before next request");
    assert!(a.stage(post));
    let (addr, worker) = serve(a, A, Fault::AfterRelease);
    let mut tls = connect_tls(addr, B);
    assert!(line(&mut tls).unwrap().starts_with(b"201 "));
    assert_eq!(pull_bound(&mut b, &mut tls, A), Ok(New));
    assert_eq!(pull_bound(&mut b, &mut tls, A), Err(Stop));
    assert!(b.off());
    drop(tls);
    worker.join().unwrap();
    assert!(TcpStream::connect_timeout(&addr, Duration::from_millis(100)).is_err());
}

#[test]
fn authority_loss_between_article_and_proof_ends_the_session() {
    for fault in [Fault::BeforeProofWithdrawn, Fault::BeforeProofModerated] {
        let (mut a, mut b, _dir) = super::super::super::boards();
        super::super::super::connect(&mut a, &mut b);
        let post = a.site.post("stop before proof bytes leave");
        assert!(a.stage(post));
        let (addr, worker) = serve(a, A, fault);
        let mut tls = connect_tls(addr, B);
        assert!(line(&mut tls).unwrap().starts_with(b"201 "));
        assert_eq!(pull_bound(&mut b, &mut tls, A), Err(Stop));
        assert!(b.off());
        drop(tls);
        worker.join().unwrap();
        assert!(TcpStream::connect_timeout(&addr, Duration::from_millis(100)).is_err());
    }
}

#[test]
fn repeated_article_before_proof_cannot_retransmit_cached_text() {
    let (mut a, mut b, _dir) = super::super::super::boards();
    super::super::super::connect(&mut a, &mut b);
    let post = a.site.post("one article handoff");
    assert!(a.stage(post));
    let (addr, worker) = serve(a, A, Fault::None);
    let mut tls = connect_tls(addr, B);
    assert!(line(&mut tls).unwrap().starts_with(b"201 "));
    tls.write_all(b"GROUP faction.invited\r\n").unwrap();
    assert_eq!(line(&mut tls).unwrap(), b"211 1 1 1 faction.invited\r\n");
    tls.write_all(b"ARTICLE 1\r\n").unwrap();
    assert!(line(&mut tls).unwrap().starts_with(b"220 1 "));
    let mut total = 0;
    loop {
        let part = line(&mut tls).unwrap();
        if part == b".\r\n" {
            break;
        }
        total += part.len();
        assert!(total <= 4096);
    }
    tls.write_all(b"ARTICLE 1\r\n").unwrap();
    assert_eq!(line(&mut tls).unwrap(), b"400 unavailable\r\n");
    drop(tls);
    worker.join().unwrap();
    b.stop();
    assert!(TcpStream::connect_timeout(&addr, Duration::from_millis(100)).is_err());
}
