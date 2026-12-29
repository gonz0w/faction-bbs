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
    (submitted(bytes)? == "<receipt577@member.faction.invalid>").then_some(Kind::Reply)
}

fn submitted(bytes: &[u8]) -> Option<&str> {
    Some(parse_reply(bytes)?.reference)
}

struct ReplyFields<'a> {
    reference: &'a str,
    subject: &'a str,
    body: &'a str,
}

fn parse_reply(bytes: &[u8]) -> Option<ReplyFields<'_>> {
    if bytes.len() > 4096 {
        return None;
    }
    let text = std::str::from_utf8(bytes).ok()?;
    let (headers, body) = text.split_once("\r\n\r\n")?;
    let body = body.strip_suffix("\r\n.\r\n")?;
    let mut group = None;
    let mut reference = None;
    let mut subject = None;
    for line in headers.split("\r\n") {
        if line.len() > 510 || !line.bytes().all(|b| (32..=126).contains(&b)) {
            return None;
        }
        let (name, value) = line.split_once(": ")?;
        if name.is_empty() || name.bytes().any(|b| b <= b' ' || b == b':') {
            return None;
        }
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
    let fields = ReplyFields {
        reference: reference?,
        subject: subject?,
        body,
    };
    (group == Some(GROUP)
        && fields.subject == "Re: Invited577Subject"
        && fields.body == "Synthetic601Reply")
        .then_some(fields)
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
        && f.project().is_ok_and(|a| {
            let id = &a.headers().message_id;
            #[cfg(bound_reader)]
            if let Source::Invited(r) = &f.source
                && let Some(alias) = r.reader_alias()
            {
                return id == alias;
            }
            id == "<receipt577@member.faction.invalid>"
        })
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
    #[cfg(bound_reader)]
    let case = std::env::var("BOUND_CASE")?;
    #[cfg(local_followup)]
    if std::env::var("LOCAL_FOLLOWUP").as_deref() != Ok("1")
        || !matches!(case.as_str(), "current" | "stale" | "revoked")
    {
        return Err("explicit local trial required".into());
    }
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
                let prompt: &[u8] = if cfg!(local_followup) && sent {
                    b"340 local board only\r\n"
                } else {
                    b"340 submit for rejection\r\n"
                };
                send(&mut tls, prompt)?;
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
                #[cfg(bound_reader)]
                if sent {
                    #[cfg(not(local_followup))]
                    let reference = submitted(&data).ok_or("invalid reply")?;
                    if source_id(&f) != original || !f.approved() {
                        return Err("source or member changed".into());
                    }
                    if case == "revoked" {
                        f.source.status(Status::Revoked)?;
                    }
                    #[cfg(local_followup)]
                    let matched = local_followup::accept_local(&mut f, &data)?;
                    #[cfg(not(local_followup))]
                    let matched = resolve(&mut f, reference);
                    if !matches!(case.as_str(), "current" | "stale" | "revoked")
                        || matched != (case == "current")
                    {
                        return Err("unexpected reference resolution".into());
                    }
                    data.fill(0);
                    let accepted = cfg!(local_followup) && matched;
                    if cfg!(local_followup) {
                        let outcome = if accepted { "accepted" } else { "rejected" };
                        eprintln!("followup607={case} {outcome} zero-exports");
                    } else {
                        eprintln!("followup605={case} rejected zero-exports");
                    }
                    if accepted {
                        send(&mut tls, b"240 saved locally only\r\n")?;
                        #[cfg(reply_consent)]
                        local_followup::author_exchange(&mut tls, &mut f, until)?;
                    } else {
                        send(&mut tls, b"441 rejected by private trial\r\n")?;
                    }
                    tls.shutdown()?;
                    drop(tls);
                    return f.finish();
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
                #[cfg(bound_reader)]
                bind(&mut f)?;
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

#[cfg(bound_reader)]
#[test]
fn one_display_survives_retrieval_but_not_relogin_or_revocation() {
    for case in ["current", "stale", "revoked", "relogin"] {
        let owned = Owned::new();
        let mut f = owned.fixture(Mode::Invited(Access::Visible));
        ready(&mut f);
        bind(&mut f).unwrap();
        let head = f.command("HEAD 1").unwrap().text;
        let alias = head.lines().next().unwrap().strip_prefix("221 1 ").unwrap();
        assert_ne!(alias, "<receipt577@member.faction.invalid>");
        let article = f.command("ARTICLE 1").unwrap().text;
        assert!(article.starts_with(&format!("220 1 {alias}\r\n")));
        for text in [&head, &article] {
            assert!(text.contains(&format!("\r\nMessage-ID: {alias}\r\n")));
        }
        let reference = if case == "stale" {
            "<0123456789abcdef0123456789abcdef@member.faction.invalid>"
        } else {
            alias
        };
        let data = std::str::from_utf8(SAMPLE)
            .unwrap()
            .replace("<receipt577@member.faction.invalid>", reference);
        assert_eq!(submitted(data.as_bytes()), Some(reference));
        assert_eq!(
            submitted(format!("References: {alias}\r\n{data}").as_bytes()),
            None
        );
        if case == "relogin" {
            login(&mut f);
        } else if case == "revoked" {
            f.source.status(Status::Revoked).unwrap();
        }
        assert_eq!(resolve(&mut f, reference), case == "current");
        assert!(!resolve(&mut f, alias));
        f.finish().unwrap();
    }
}

#[cfg(bound_reader)]
fn bind(f: &mut Fixture) -> Result<()> {
    let Source::Invited(r) = &mut f.source else {
        return Err("missing receipt".into());
    };
    r.bind_reader(f.author.as_ref().ok_or("missing member")?)
        .ok_or_else(|| "display refused".into())
}

#[cfg(bound_reader)]
fn resolve(f: &mut Fixture, reference: &str) -> bool {
    let Source::Invited(r) = &mut f.source else {
        return false;
    };
    f.author
        .as_ref()
        .is_some_and(|member| r.resolve_reader(member, reference))
}
