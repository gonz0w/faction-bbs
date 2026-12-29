//! #607. A deliberate local publication carries no sharing authority.
use super::*;

#[test]
fn save_only_one_current_local_followup() {
    for case in [
        "current", "stale", "revoked", "hidden", "relogin", "expired",
    ] {
        let owned = Owned::new();
        let mut f = owned.fixture(Mode::Invited(Access::Visible));
        ready(&mut f);
        bind(&mut f).unwrap();
        let alias = f.project().unwrap().headers().message_id.clone();
        let data = std::str::from_utf8(SAMPLE)
            .unwrap()
            .replace("<receipt577@member.faction.invalid>", &alias);
        let original = f.baseline.clone();
        let request = match case {
            "stale" => data.replace(&alias, "<prior@member.faction.invalid>"),
            "revoked" => {
                f.source.status(Status::Revoked).unwrap();
                data.clone()
            }
            "relogin" => {
                login(&mut f);
                data.clone()
            }
            "hidden" | "expired" => {
                let Source::Invited(r) = &mut f.source else {
                    unreachable!()
                };
                if case == "hidden" {
                    r.hide();
                } else {
                    r.expire();
                }
                data.clone()
            }
            _ => data.clone(),
        };
        assert_eq!(
            accept_local(&mut f, request.as_bytes()).unwrap(),
            case == "current"
        );
        assert!(!accept_local(&mut f, data.as_bytes()).unwrap());
        if case == "current" {
            let member = f.author.as_ref().unwrap();
            let board = f.source.board();
            let posts = board.posts(member, 1, 0).unwrap();
            assert_eq!(posts.len(), original.len() + 1);
            assert_eq!(&posts[..original.len()], original);
            let post = posts.last().unwrap();
            assert_eq!(
                (
                    post.author.as_str(),
                    post.body.as_str(),
                    post.room_id,
                    post.reply_to
                ),
                (MEMBER, "Synthetic601Reply", 1, None)
            );
            let article = board.room_article(member, post.id).unwrap();
            assert_eq!(article.headers().subject, "Re: Invited577Subject");
            assert!(article.headers().references.is_empty());
            assert_ne!(article.headers().message_id, alias);
            assert_ne!(article.headers().message_id, source_id(&f));
        }
        f.finish().unwrap();
    }
}

#[test]
fn probe_and_invalid_submissions_never_write() {
    let owned = Owned::new();
    let mut f = owned.fixture(Mode::Invited(Access::Visible));
    ready(&mut f);
    bind(&mut f).unwrap();
    let alias = f.project().unwrap().headers().message_id.clone();
    let data = std::str::from_utf8(SAMPLE)
        .unwrap()
        .replace("<receipt577@member.faction.invalid>", &alias);
    for bad in [
        ".\r\n".into(),
        format!("References: {alias}\r\n{data}"),
        format!("References : {alias}\r\n{data}"),
        data.replace("r1", "r2"),
        data.replace("Synthetic601Reply", "> First577Line"),
        data.replace("Re: ", "Other "),
        data.replace(&alias, &format!("{alias} {alias}")),
    ] {
        assert!(!accept_local(&mut f, bad.as_bytes()).unwrap());
    }
    f.finish().unwrap();
}

// The envelope is synthetic. Only the validated subject and body are local
// content. Neither reader headers nor the remote receipt select an author.
pub(super) fn accept_local(f: &mut Fixture, bytes: &[u8]) -> Result<bool> {
    let Some(fields) = parse_reply(bytes) else {
        return Ok(false);
    };
    let (Source::Invited(r), Some(member)) = (&mut f.source, &f.author) else {
        return Ok(false);
    };
    if r.saved.is_some() || !r.resolve_reader(member, fields.reference) {
        return Ok(false);
    }
    let post = r.receiver().post_article(
        member,
        1,
        &request_id()?,
        PostDraft {
            subject: fields.subject,
            body: fields.body,
            reply_to: None,
        },
    )?;
    let expected = faction_core::Post {
        id: post.id,
        room_id: 1,
        author: MEMBER.into(),
        body: fields.body.into(),
        reply_to: None,
    };
    r.saved = Some(expected.clone());
    assert_eq!(post, expected);
    let article = r.receiver().room_article(member, post.id)?;
    assert_eq!(article.headers().subject, fields.subject);
    assert!(article.headers().references.is_empty());
    assert_ne!(article.headers().message_id, fields.reference);
    assert_ne!(article.headers().message_id, r.followup_source());
    assert_eq!(r.receiver().posts(member, 1, f.post)?, [expected]);
    assert_eq!(r.receiver().unread_cursor(member, 1)?, f.read);
    r.check_local_only();
    #[cfg(reply_consent)]
    r.remember_author(member);
    Ok(true)
}

#[cfg(reply_consent)]
#[test]
fn consent_requires_the_whole_current_offer_after_local_acceptance() {
    let mut prior = String::new();
    for case in [
        "approve",
        "cancel",
        "destination",
        "post",
        "room",
        "previous",
        "relogin",
        "revoked",
        "hidden",
        "expired",
        "hold",
        "removed",
    ] {
        let owned = Owned::new();
        let mut f = owned.fixture(Mode::Invited(Access::Visible));
        ready(&mut f);
        bind(&mut f).unwrap();
        let alias = f.project().unwrap().headers().message_id.clone();
        let data = std::str::from_utf8(SAMPLE)
            .unwrap()
            .replace("<receipt577@member.faction.invalid>", &alias);
        let member = f.author.as_ref().unwrap().clone();
        let Source::Invited(r) = &mut f.source else {
            unreachable!()
        };
        assert!(r.offer_reply(&member).is_none());
        assert!(accept_local(&mut f, data.as_bytes()).unwrap());
        let Source::Invited(r) = &mut f.source else {
            unreachable!()
        };
        assert!(!r.decide_reply(&member, b"SHARE\r\n"));
        for invalid in [b"POST\r\n".as_slice(), b"XPREVIEW 3\r\n", b"XPREVIEW\n"] {
            assert!(preview_request(&mut f, invalid).is_err());
        }
        let preview = preview_request(&mut f, b"XPREVIEW\r\n").unwrap();
        let Source::Invited(r) = &mut f.source else {
            unreachable!()
        };
        assert!(
            preview.contains("Destination: harbor abababababababababababababababab\r\nRoom: 1\r\n")
        );
        assert!(preview.contains("Both operators can read"));
        assert!(preview.contains("retain copies after withdrawal."));
        assert!(preview.contains("Session only."));
        let wire = preview
            .split_once("\r\n\r\n")
            .unwrap()
            .1
            .strip_suffix(".\r\n")
            .unwrap();
        let article = Article::parse(wire.as_bytes()).unwrap();
        assert_eq!(article.headers().subject, "Re: Invited577Subject");
        assert_eq!(article.body(), "Synthetic601Reply");
        assert!(article.headers().references.is_empty());
        assert!(!preview.contains(&alias) && !preview.contains(r.followup_source()));
        let post = r.saved.as_ref().unwrap().id;
        let answer = format!(
            "SHARE {} {post} 1 {}\r\n",
            article.headers().message_id,
            "ab".repeat(16)
        );
        assert_ne!(answer, prior);
        let mut actor = member.clone();
        let choice = match case {
            "cancel" => "CANCEL\r\n".into(),
            "destination" => answer.replace(&"ab".repeat(16), &"cd".repeat(16)),
            "post" => answer.replace(&format!(" {post} "), " 99 "),
            "room" => answer.replace(" 1 ", " 2 "),
            "previous" => prior.clone(),
            _ => {
                match case {
                    "relogin" => {
                        actor =
                            std::rc::Rc::new(r.receiver().authenticate(MEMBER, &f.token).unwrap())
                    }
                    "revoked" => r.set_member_status(MEMBER, Status::Revoked),
                    "hidden" => r.hide(),
                    "expired" => r.expire(),
                    "hold" | "removed" => r.change_invitation(case == "hold"),
                    _ => (),
                }
                answer.clone()
            }
        };
        assert_eq!(
            r.decide_reply(&actor, choice.as_bytes()),
            case == "approve",
            "{case}"
        );
        assert!(!r.decide_reply(&member, answer.as_bytes()));
        assert!(r.offer_reply(&member).is_none());
        prior = answer;
        f.finish().unwrap();
    }
}

#[cfg(reply_consent)]
fn preview_request(f: &mut Fixture, request: &[u8]) -> Result<String> {
    if request != b"XPREVIEW\r\n" {
        return Err("expected separate author request".into());
    }
    let (Source::Invited(r), Some(member)) = (&mut f.source, &f.author) else {
        return Err("missing authenticated receipt".into());
    };
    r.offer_reply(member)
        .ok_or_else(|| "preview unavailable".into())
}

// A private fixture exchange with the member-side controller. The reader's
// POST is already complete. None of these records are forwarded to slrn.
#[cfg(reply_consent)]
pub(super) fn author_exchange(
    tls: &mut SslStream<Gate>,
    f: &mut Fixture,
    until: Instant,
) -> Result<()> {
    let case = std::env::var("CONSENT_CASE")?;
    let delivery = cfg!(deliver_reply) && std::env::var("DELIVER_REPLY").as_deref() == Ok("1");
    if !(matches!(case.as_str(), "approve" | "cancel" | "mismatch" | "revoked")
        || delivery && matches!(case.as_str(), "withdrawn" | "hidden"))
    {
        return Err("unknown consent case".into());
    }
    let request = read_line(tls, f, until)?;
    let view = preview_request(f, &request)?;
    send(tls, view.as_bytes())?;
    let answer = read_line(tls, f, until)?;
    if case == "revoked" {
        f.source.status(Status::Revoked)?;
    }
    let (Source::Invited(r), Some(member)) = (&mut f.source, &f.author) else {
        return Err("missing authenticated receipt".into());
    };
    #[cfg(deliver_reply)]
    if delivery {
        let outcome = r.deliver_reply(f.author.take().unwrap(), &answer, &case);
        match outcome {
            "delivered exports=1 visible=1" => send(tls, b"250 delivered to invited peer\r\n")?,
            "stopped reserved=1 visible=0" => send(tls, b"450 transfer stopped\r\n")?,
            "denied exports=0 visible=0" => send(tls, b"450 local only\r\n")?,
            _ => unreachable!(),
        }
        eprintln!("delivery611={case} {outcome}");
        return Ok(());
    }
    let allowed = r.decide_reply(member, &answer);
    if allowed != (case == "approve") || r.decide_reply(member, &answer) {
        return Err("unexpected consent outcome".into());
    }
    r.check_local_only();
    let outcome = if allowed {
        send(tls, b"250 verified and withdrawn\r\n")?;
        "verified-withdrawn"
    } else {
        send(tls, b"450 local only\r\n")?;
        "denied"
    };
    eprintln!("consent609={case} {outcome} zero-exports");
    Ok(())
}

#[cfg(deliver_reply)]
#[test]
fn only_the_approved_reply_reaches_the_invited_peer() {
    for case in [
        "approve",
        "cancel",
        "mismatch",
        "revoked",
        "withdrawn",
        "hidden",
    ] {
        let owned = Owned::new();
        let mut f = owned.fixture(Mode::Invited(Access::Visible));
        ready(&mut f);
        bind(&mut f).unwrap();
        let alias = f.project().unwrap().headers().message_id.clone();
        let data = std::str::from_utf8(SAMPLE)
            .unwrap()
            .replace("<receipt577@member.faction.invalid>", &alias);
        assert!(accept_local(&mut f, data.as_bytes()).unwrap());
        let preview = preview_request(&mut f, b"XPREVIEW\r\n").unwrap();
        let wire = preview
            .split_once("\r\n\r\n")
            .unwrap()
            .1
            .strip_suffix(".\r\n")
            .unwrap();
        let article = Article::parse(wire.as_bytes()).unwrap();
        assert!(article.headers().references.is_empty());
        assert_eq!(article.body(), "Synthetic601Reply");
        let Source::Invited(r) = &mut f.source else {
            unreachable!()
        };
        let post = r.saved.as_ref().unwrap().id;
        let peer = if case == "mismatch" { "cd" } else { "ab" };
        let mut answer = format!(
            "SHARE {} {post} 1 {}\r\n",
            article.headers().message_id,
            peer.repeat(16)
        );
        if case == "cancel" {
            answer = "CANCEL\r\n".into();
        }
        if case == "revoked" {
            r.set_member_status(MEMBER, Status::Revoked);
        }
        let result = r.deliver_reply(f.author.take().unwrap(), answer.as_bytes(), case);
        match case {
            "approve" => {
                assert_eq!(result, "delivered exports=1 visible=1");
                assert_eq!(r.received_reply(), vec![wire]);
            }
            "withdrawn" | "hidden" => assert_eq!(result, "stopped reserved=1 visible=0"),
            _ => {
                assert_eq!(result, "denied exports=0 visible=0");
                r.check_local_only();
            }
        }
        f.finish().unwrap();
    }
}
