//! #599. One synthetic board pair and one ordinary reader per connection.
use super::*;

#[test]
fn only_a_current_member_can_start_an_incremental_article() {
    let owned = Owned::new();
    let mut f = owned.fixture(Mode::Invited(Access::Visible));
    assert!(
        matches!(dispatch(&mut f, b"ARTICLE 1\r\n").unwrap(), Response::Control(r) if r.text.starts_with("480 "))
    );
    login(&mut f);
    assert!(
        matches!(dispatch(&mut f, b"GROUP faction.local.r1\r\n").unwrap(), Response::Control(r) if r.text.starts_with("211 "))
    );
    for invalid in [
        b"ARTICLE 1\n".as_slice(),
        b"ARTICLE 1\r\nNEXT\r\n",
        &[b'a'; 513],
    ] {
        assert!(dispatch(&mut f, invalid).is_err());
    }
    assert!(dispatch(&mut f, b"BODY 1\r\n").is_err());
    let Response::Article(mut pending) = dispatch(&mut f, b"ARTICLE 1\r\n").unwrap() else {
        panic!("missing pending article")
    };
    assert!(pending.bytes.starts_with(b"220 "));
    f.source.status(Status::Revoked).unwrap();
    assert_eq!(
        pending
            .step(&mut f, 0, false, &mut [false; 2], &mut |_| panic!(
                "revoked release"
            ))
            .unwrap(),
        Progress::Stop
    );
    f.finish().unwrap();
}

#[test]
#[ignore = "requires approved board and member loopbacks with staged slrn"]
fn serve_reader_tls() {
    run_reader().unwrap();
}

enum Response {
    Control(Reply),
    Article(Pending),
}

fn dispatch(f: &mut Fixture, bytes: &[u8]) -> Result<Response> {
    let line = bytes.strip_suffix(b"\r\n").ok_or("incomplete command")?;
    if line.len() > 510 || !line.iter().all(|b| (32..=126).contains(b)) {
        return Err("bad command".into());
    }
    let reply = f.command(std::str::from_utf8(line)?)?;
    match reply.text.get(..4) {
        Some("220 ") => Ok(Response::Article(Pending::new(reply.text.into_bytes())?)),
        // No alternate route for the body through a control response.
        Some("222 ") => Err("body-only retrieval outside trial".into()),
        _ => Ok(Response::Control(reply)),
    }
}

fn accept(root: &Path, wrong: bool) -> Result<Option<SslStream<Gate>>> {
    let name = if wrong { "wrong-name" } else { "trusted" };
    let mut ctx = SslContextBuilder::new(SslMethod::tls_server())?;
    ctx.set_min_proto_version(Some(SslVersion::TLS1_3))?;
    ctx.set_num_tickets(0)?;
    ctx.set_certificate_file(root.join(format!("{name}.crt")), SslFiletype::PEM)?;
    ctx.set_private_key_file(root.join(format!("{name}.key")), SslFiletype::PEM)?;
    ctx.check_private_key()?;
    let listener = TcpListener::bind(("127.0.0.1", 0))?;
    listener.set_nonblocking(true)?;
    // Only the private parent pipe receives this ephemeral port.
    eprintln!("port={}", listener.local_addr()?.port());
    let limit = Instant::now() + Duration::from_secs(5);
    let socket = loop {
        match listener.accept() {
            Ok((socket, _)) => break socket,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock && Instant::now() < limit => {
                std::thread::sleep(Duration::from_millis(5))
            }
            Err(e) => return Err(e.into()),
        }
    };
    drop(listener);
    socket.set_nonblocking(false)?;
    socket.set_read_timeout(Some(Duration::from_secs(3)))?;
    socket.set_write_timeout(Some(Duration::from_secs(3)))?;
    let mut tls = SslStream::new(
        Ssl::new(&ctx.build())?,
        Gate {
            socket,
            blocked: false,
        },
    )?;
    if wrong {
        assert!(tls.accept().is_err());
        return Ok(None);
    }
    tls.accept()?;
    tls.get_ref().socket.set_nonblocking(true)?;
    Ok(Some(tls))
}

fn run_reader() -> Result<()> {
    let mode = std::env::var("READER_CASE")?;
    let access = match mode.as_str() {
        "wrong-name" | "invited-live-drain" | "invited-live-stall" => Access::Visible,
        "invited-live-pending" => Access::Pending,
        _ => return Err("unknown reader scenario".into()),
    };
    let root = PathBuf::from(std::env::var("MEMBER_TLS_FIXTURES")?);
    let Some(mut tls) = accept(&root, mode == "wrong-name")? else {
        eprintln!("reader599=denied-before-login");
        return Ok(());
    };
    let silent = mode == "invited-live-stall";
    let owned = Owned::new();
    let mut f = Fixture::start(
        &owned.0.join("session"),
        Mode::Invited(access),
        std::env::var("MEMBER_NEWS_TOKEN")?,
        Some(&std::env::var("TRANSFER_MARKER")?),
    )?;
    let start = Instant::now();
    let mut discarded = [false; 2];
    // Fail closed on a short or unfinished control write. Only ARTICLE retries.
    let greeting = b"201 read-only fixture\r\n";
    assert_eq!(tls.ssl_write(greeting)?, greeting.len());
    for _ in 0..48 {
        let mut service = || -> Result<()> {
            if start.elapsed() >= Duration::from_secs(12) {
                return Err("input deadline".into());
            }
            let Source::Invited(r) = &mut f.source else {
                unreachable!()
            };
            r.service(0, silent, &mut discarded);
            if !r.sharing() {
                return Err("board session expired".into());
            }
            Ok(())
        };
        let line = member_command(&mut tls, |bytes| {
            service()?;
            if bytes.is_empty() {
                std::thread::sleep(Duration::from_millis(1));
            }
            Ok(())
        })?
        .ok_or("early member EOF")?;
        match dispatch(&mut f, &line)? {
            Response::Article(mut pending) => {
                let (waits, lost) = deliver(&mut f, tls, &mut pending, silent)?;
                assert!(waits > 0);
                assert_eq!(lost, [silent; 2]);
                assert_eq!(
                    pending.accepted,
                    if silent { 4 } else { pending.bytes.len() }
                );
                eprintln!(
                    "reader599={} {} {waits}",
                    pending.accepted,
                    pending.bytes.len()
                );
                drop(pending);
                return f.finish();
            }
            Response::Control(reply) => {
                if reply.text.len() > 32768 {
                    return Err("oversize control".into());
                }
                assert_eq!(tls.ssl_write(reply.text.as_bytes())?, reply.text.len());
                if reply.close {
                    assert!(access == Access::Pending && reply.text.starts_with("481 "));
                    tls.shutdown()?;
                    drop(tls);
                    return f.finish();
                }
            }
        }
    }
    Err("command bound".into())
}
