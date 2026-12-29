//! #601 synthetic followup observation. Nothing submitted can be stored or shared.
use super::*;

const SAMPLE: &[u8] = b"Newsgroups: faction.local.r1\r\nReferences: <receipt577@member.faction.invalid>\r\nSubject: Re: Invited577Subject\r\n\r\nSynthetic601Reply\r\n.\r\n";

#[test]
fn distinguish_empty_probe_and_bounded_followup() {
    assert_eq!(inspect(b".\r\n"), Some(Kind::Probe));
    assert_eq!(inspect(SAMPLE), Some(Kind::Reply));
    for bad in [
        &SAMPLE[..SAMPLE.len() - 1],
        &[b'x'; 4097][..],
        &[SAMPLE, SAMPLE].concat(),
        &[b"References: <other@invalid>\r\n", SAMPLE].concat(),
        &SAMPLE[0..0],
    ] {
        assert_eq!(inspect(bad), None);
    }
    for value in [
        "Newsgroups:",
        "faction.local.r1",
        "References:",
        "receipt577",
        "Synthetic601Reply",
    ] {
        assert_eq!(
            inspect(
                std::str::from_utf8(SAMPLE)
                    .unwrap()
                    .replace(value, "other")
                    .as_bytes()
            ),
            None
        );
    }
}

#[test]
fn same_reader_reference_does_not_identify_the_session() {
    let one = Owned::new();
    let two = Owned::new();
    let mut a = one.fixture(Mode::Invited(Access::Visible));
    let mut b = two.fixture(Mode::Invited(Access::Visible));
    ready(&mut a);
    ready(&mut b);
    assert_eq!(
        a.project().unwrap().headers().message_id,
        b.project().unwrap().headers().message_id
    );
    assert_ne!(source_id(&a), source_id(&b));
    assert!(current(&mut a, 0));
    assert!(current(&mut b, 0));
    a.source.status(Status::Revoked).unwrap();
    assert!(!current(&mut a, 0));
    let Source::Invited(r) = &mut b.source else {
        unreachable!()
    };
    r.hide();
    assert!(!current(&mut b, 0));
    a.finish().unwrap();
    b.finish().unwrap();
}

#[test]
fn expiry_stops_a_pending_submission() {
    let owned = Owned::new();
    let mut f = owned.fixture(Mode::Invited(Access::Visible));
    ready(&mut f);
    assert!(current(&mut f, 0));
    assert!(!current(&mut f, 15000));
    f.finish().unwrap();
}

#[test]
#[ignore = "requires approved disposable loopback and slrn"]
fn serve_followup() {
    observe().unwrap();
}

#[derive(Debug, PartialEq)]
enum Kind {
    Probe,
    Reply,
}

// Recognize only this controlled submission. Never treat a match as consent.
fn inspect(bytes: &[u8]) -> Option<Kind> {
    if bytes == b".\r\n" {
        return Some(Kind::Probe);
    }
    if bytes.len() > 4096 {
        return None;
    }
    let text = std::str::from_utf8(bytes).ok()?;
    let (headers, body) = text.split_once("\r\n\r\n")?;
    if body != "Synthetic601Reply\r\n.\r\n" {
        return None;
    }
    let mut group = None;
    let mut reference = None;
    let mut subject = None;
    for line in headers.split("\r\n") {
        if line.len() > 510 || !line.bytes().all(|b| (32..=126).contains(&b)) {
            return None;
        }
        let (name, value) = line.split_once(": ")?;
        let field = match name.to_ascii_lowercase().as_str() {
            "newsgroups" => &mut group,
            "references" => &mut reference,
            "subject" => &mut subject,
            _ => continue,
        };
        if field.replace(value).is_some() {
            return None;
        }
    }
    (group == Some(GROUP)
        && reference == Some("<receipt577@member.faction.invalid>")
        && subject == Some("Re: Invited577Subject"))
    .then_some(Kind::Reply)
}

fn source_id(f: &Fixture) -> &str {
    let Source::Invited(r) = &f.source else {
        unreachable!()
    };
    r.followup_source()
}

fn service(f: &mut Fixture, now: u64) -> bool {
    let Source::Invited(r) = &mut f.source else {
        return false;
    };
    r.service(now, now != 0, &mut [false; 2]);
    r.sharing()
}

fn current(f: &mut Fixture, now: u64) -> bool {
    service(f, now)
        && f.approved()
        && f.project()
            .is_ok_and(|a| a.headers().message_id == "<receipt577@member.faction.invalid>")
}

fn read_line(tls: &mut SslStream<Gate>, f: &mut Fixture, until: Instant) -> Result<Vec<u8>> {
    let line = member_command(tls, |_| {
        if Instant::now() >= until || !service(f, 0) {
            return Err("lost session or time limit".into());
        }
        Ok(())
    })?
    .ok_or("unexpected EOF")?;
    if line.len() > 512 || !line.ends_with(b"\r\n") {
        return Err("bad line".into());
    }
    Ok(line)
}

fn send(tls: &mut SslStream<Gate>, data: &[u8]) -> Result<()> {
    if data.len() > 32768 || tls.ssl_write(data)? != data.len() {
        return Err("unfinished control reply".into());
    }
    Ok(())
}

fn observe() -> Result<()> {
    let root = PathBuf::from(std::env::var("MEMBER_TLS_FIXTURES")?);
    let mut tls = accept(&root, false)?.ok_or("missing TLS connection")?;
    tls.get_ref().socket.set_nonblocking(false)?;
    tls.get_ref()
        .socket
        .set_read_timeout(Some(Duration::from_millis(20)))?;
    tls.get_ref()
        .socket
        .set_write_timeout(Some(Duration::from_millis(20)))?;
    let owned = Owned::new();
    let mut f = Fixture::start(
        &owned.0.join("session"),
        Mode::Invited(Access::Visible),
        std::env::var("MEMBER_NEWS_TOKEN")?,
        Some(&std::env::var("TRANSFER_MARKER")?),
    )?;
    let original = source_id(&f).to_owned();
    let until = Instant::now() + Duration::from_secs(25);
    send(&mut tls, b"201 private followup trial\r\n")?;
    let mut probed = false;
    let mut sent = false;
    for _ in 0..48 {
        let line = read_line(&mut tls, &mut f, until)?;
        match dispatch(&mut f, &line)? {
            Response::Control(reply) if line == b"POST\r\n" && reply.text.starts_with("440 ") => {
                if !current(&mut f, 0) || probed != sent {
                    return Err("unexpected POST".into());
                }
                send(&mut tls, b"340 submit for rejection\r\n")?;
                let mut data = Vec::new();
                loop {
                    let part = read_line(&mut tls, &mut f, until)?;
                    if !current(&mut f, 0) || data.len() + part.len() > 4096 {
                        return Err("lost authority or oversized submission".into());
                    }
                    data.extend_from_slice(&part);
                    if part == b".\r\n" {
                        break;
                    }
                }
                let expected = if sent { Kind::Reply } else { Kind::Probe };
                if inspect(&data) != Some(expected)
                    || !current(&mut f, 0)
                    || source_id(&f) != original
                {
                    return Err("unexpected submission".into());
                }
                data.fill(0);
                send(&mut tls, b"441 rejected by private trial\r\n")?;
                if sent {
                    tls.shutdown()?;
                    drop(tls);
                    eprintln!("followup601=matched rejected zero-exports");
                    return f.finish();
                }
                eprintln!("followup601=empty rejected");
                probed = true;
            }
            Response::Control(reply) => {
                send(&mut tls, reply.text.as_bytes())?;
                if reply.close {
                    return Err("unexpected control close".into());
                }
            }
            Response::Article(mut pending) => {
                if !probed || sent {
                    return Err("unexpected article".into());
                }
                for _ in 0..2048 {
                    if Instant::now() >= until {
                        return Err("article deadline".into());
                    }
                    match pending.step(&mut f, 0, false, &mut [false; 2], &mut |bytes| {
                        send(&mut tls, bytes)?;
                        Ok(bytes.len())
                    })? {
                        Progress::Done => {
                            sent = true;
                            break;
                        }
                        Progress::More => (),
                        _ => return Err("article stopped".into()),
                    }
                }
                if !sent {
                    return Err("article attempt bound".into());
                }
            }
        }
    }
    Err("command bound".into())
}
