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
    Ok(true)
}
