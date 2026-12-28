use super::*;
use std::os::unix::fs::DirBuilderExt;

struct Owned(std::path::PathBuf);
impl Owned {
    fn new() -> Self {
        let root = std::env::var_os("MEMBER_NEWS_TEST_ROOT").expect("owned test root");
        let path = std::path::PathBuf::from(root).join(request_id().unwrap());
        std::fs::DirBuilder::new()
            .mode(0o700)
            .create(&path)
            .unwrap();
        Self(path)
    }
    fn fixture(&self, mode: Mode) -> Fixture {
        Fixture::new(&self.0.join("session"), mode, "a".repeat(32)).unwrap()
    }
}
impl Drop for Owned {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).unwrap();
    }
}
fn login(f: &mut Fixture) {
    assert!(
        f.command("AUTHINFO USER member570")
            .unwrap()
            .text
            .starts_with("381 ")
    );
    assert!(
        f.command(&format!("AUTHINFO PASS {}", "a".repeat(32)))
            .unwrap()
            .text
            .starts_with("281 ")
    );
}
#[test]
fn authentication_and_current_local_approval_gate_every_data_command() {
    let owned = Owned::new();
    for mode in [Mode::Pending, Mode::Revoked] {
        let mut f = owned.fixture(mode);
        assert!(f.command("LIST ACTIVE").unwrap().text.starts_with("480 "));
        f.command("AUTHINFO USER member570").unwrap();
        let denied = f
            .command(&format!("AUTHINFO PASS {}", "a".repeat(32)))
            .unwrap();
        assert!(denied.text.starts_with("481 "));
        assert!(denied.close);
        f.finish().unwrap();
    }
}
#[test]
fn exact_projection_dot_stuffing_and_nonzero_cursor_are_preserved() {
    let owned = Owned::new();
    let mut f = owned.fixture(Mode::Approved);
    login(&mut f);
    assert!(
        f.command("GROUP faction.local.r1")
            .unwrap()
            .text
            .starts_with("211 1 1 1 ")
    );
    let expected = f.project().unwrap().to_wire().unwrap();
    let article = f.command("ARTICLE 1").unwrap().text;
    assert!(article.starts_with("220 1 <"));
    assert!(article.contains("\r\n..Dot570Line\r\n"));
    let data = article
        .split_once("\r\n")
        .unwrap()
        .1
        .strip_suffix(".\r\n")
        .unwrap();
    let decoded = data
        .lines()
        .map(|line| {
            if line.starts_with("..") {
                &line[1..]
            } else {
                line
            }
        })
        .collect::<Vec<_>>()
        .join("\r\n");
    assert_eq!(decoded + "\r\n", expected);
    let projected = Article::parse(expected.as_bytes()).unwrap();
    assert_eq!(projected.body(), BODY);
    assert_eq!(projected.headers().subject, SUBJECT);
    assert!(projected.headers().from.starts_with("author-"));
    assert!(!article.contains("sysop570"));
    f.finish().unwrap();
}
#[test]
fn group_allowlist_and_read_only_commands_do_not_disclose_other_rooms() {
    let owned = Owned::new();
    let mut f = owned.fixture(Mode::Approved);
    login(&mut f);
    let listing = f.command("LIST ACTIVE").unwrap().text;
    assert!(listing.contains("faction.local.r1 1 1 n"));
    assert!(!listing.contains("hidden570"));
    assert!(
        f.command("GROUP faction.local.r2")
            .unwrap()
            .text
            .starts_with("411 ")
    );
    assert!(f.command("ARTICLE 1").unwrap().text.starts_with("412 "));
    assert!(f.command("POST").unwrap().text.starts_with("440 "));
    assert!(
        f.command("IHAVE <x@y.invalid>")
            .unwrap()
            .text
            .starts_with("435 ")
    );
    f.command("GROUP faction.local.r1").unwrap();
    assert!(f.command("ARTICLE 2").unwrap().text.starts_with("423 "));
    assert!(
        f.command("ARTICLE <not@local.invalid>")
            .unwrap()
            .text
            .starts_with("430 ")
    );
    f.finish().unwrap();
}
#[test]
fn revocation_after_group_selection_stops_overview_and_retrieval() {
    for command in ["OVER 1-1", "HEAD 1", "BODY 1", "ARTICLE 1", "LIST ACTIVE"] {
        let owned = Owned::new();
        let mut f = owned.fixture(Mode::AfterGroup);
        login(&mut f);
        assert!(
            f.command("GROUP faction.local.r1")
                .unwrap()
                .text
                .starts_with("211 ")
        );
        let response = f.command(command).unwrap();
        assert_eq!(response.text, "502 local access denied\r\n");
        assert!(response.close);
        assert!(!response.text.contains(SUBJECT));
        f.finish().unwrap();
    }
}
#[test]
fn overview_head_and_body_are_the_same_authorized_article() {
    let owned = Owned::new();
    let mut f = owned.fixture(Mode::Approved);
    login(&mut f);
    f.command("GROUP faction.local.r1").unwrap();
    let expected = f.project().unwrap();
    let overview = f.command("XOVER 1-1").unwrap().text;
    assert!(overview.contains(SUBJECT));
    assert!(overview.contains(&expected.headers().from));
    let head = f.command("HEAD 1").unwrap().text;
    assert!(head.contains(SUBJECT));
    assert!(!head.contains("First570Line"));
    let body = f.command("BODY 1").unwrap().text;
    assert!(body.contains("First570Line\r\n..Dot570Line\r\nLast570Line"));
    assert!(!body.contains("Subject:"));
    f.finish().unwrap();
}
#[test]
fn wrong_credentials_and_invalid_command_bounds_fail_without_content() {
    let owned = Owned::new();
    let mut f = owned.fixture(Mode::Approved);
    f.command("AUTHINFO USER wrong570").unwrap();
    assert!(
        f.command(&format!("AUTHINFO PASS {}", "a".repeat(32)))
            .unwrap()
            .close
    );
    f.finish().unwrap();
    let mut f = owned.fixture(Mode::Approved);
    assert!(f.command(&"x".repeat(511)).unwrap().close);
    assert!(f.command("LIST\0ACTIVE").unwrap().close);
    assert!(!f.command("CAPABILITIES").unwrap().text.contains(SUBJECT));
    f.finish().unwrap();
}

#[test]
fn a_cached_header_does_not_grant_access_to_the_body() {
    let owned = Owned::new();
    let mut f = owned.fixture(Mode::parse("after-head").unwrap());
    login(&mut f);
    f.command("GROUP faction.local.r1").unwrap();
    let head = f.command("HEAD 1").unwrap();
    assert!(head.text.contains(SUBJECT));
    assert!(!head.text.contains("First570Line"));
    let reply = f.command("ARTICLE 1").unwrap();
    assert!(reply.close);
    assert_eq!(reply.text, "502 local access denied\r\n");
    f.finish().unwrap();
}

#[test]
fn listgroup_cannot_select_another_room_or_reuse_the_previous_selection() {
    let owned = Owned::new();
    let mut f = owned.fixture(Mode::Approved);
    login(&mut f);
    f.command("GROUP faction.local.r1").unwrap();
    assert!(
        f.command("LISTGROUP faction.local.r2")
            .unwrap()
            .text
            .starts_with("411 ")
    );
    assert!(f.command("ARTICLE 1").unwrap().text.starts_with("412 "));
    f.finish().unwrap();
}

#[test]
fn discovery_lists_only_the_authorized_group_and_description() {
    let owned = Owned::new();
    let mut f = owned.fixture(Mode::Approved);
    login(&mut f);
    for command in [
        "LIST",
        "LIST ACTIVE",
        "LIST ACTIVE *",
        "LIST ACTIVE faction.local.r1",
    ] {
        let reply = f.command(command).unwrap();
        assert_eq!(
            reply.text,
            "215 active groups\r\nfaction.local.r1 1 1 n\r\n.\r\n"
        );
        assert!(!reply.close);
    }
    for command in ["LIST NEWSGROUPS", "LIST NEWSGROUPS *"] {
        assert_eq!(
            f.command(command).unwrap().text,
            "215 descriptions\r\nfaction.local.r1 Fixture570Room\r\n.\r\n"
        );
    }
    assert_eq!(
        f.command("LIST ACTIVE faction.local.r2").unwrap().text,
        "215 empty\r\n.\r\n"
    );
    assert_eq!(
        f.command("ARTICLE 1").unwrap().text,
        "412 select a group\r\n"
    );
    f.finish().unwrap();
}

#[test]
fn pending_and_revoked_members_cannot_discover_group_metadata() {
    for mode in [Mode::Pending, Mode::Revoked] {
        let owned = Owned::new();
        let mut f = owned.fixture(mode);
        for command in ["LIST", "LIST ACTIVE", "LIST NEWSGROUPS"] {
            assert_eq!(
                f.command(command).unwrap().text,
                "480 authentication required\r\n"
            );
        }
        f.command("AUTHINFO USER member570").unwrap();
        let reply = f
            .command(&format!("AUTHINFO PASS {}", "a".repeat(32)))
            .unwrap();
        assert_eq!(reply.text, "481 authentication denied\r\n");
        assert!(reply.close);
        for command in ["LIST ACTIVE", "LIST NEWSGROUPS"] {
            assert_eq!(
                f.command(command).unwrap().text,
                "480 authentication required\r\n"
            );
        }
        f.finish().unwrap();
    }
}

#[test]
fn discovery_revocation_follows_an_actual_active_group_list() {
    for listing in [
        "LIST",
        "LIST ACTIVE",
        "LIST ACTIVE *",
        "LIST ACTIVE faction.local.r1",
    ] {
        for next in [
            "GROUP faction.local.r1",
            "LIST ACTIVE",
            "LIST NEWSGROUPS",
            "ARTICLE 1",
        ] {
            let owned = Owned::new();
            let mut f = owned.fixture(Mode::parse("after-list").unwrap());
            login(&mut f);
            for command in [
                "LIST OVERVIEW.FMT",
                "LIST NEWSGROUPS",
                "LIST ACTIVE faction.local.r2",
            ] {
                assert!(f.command(command).unwrap().text.starts_with("215 "));
                assert!(f.approved());
            }
            assert_eq!(
                f.command(listing).unwrap().text,
                "215 active groups\r\nfaction.local.r1 1 1 n\r\n.\r\n"
            );
            assert!(!f.approved());
            let reply = f.command(next).unwrap();
            assert_eq!(reply.text, "502 local access denied\r\n");
            assert!(reply.close);
            f.finish().unwrap();
        }
    }
}

#[cfg(invited)]
#[test]
fn invited_member_projection_never_serves_the_local_fixture_or_peer_proof() {
    let owned = Owned::new();
    let mut f = owned.fixture(Mode::parse("invited").unwrap());
    login(&mut f);
    assert!(f.command("X555 PULL").unwrap().text.starts_with("500 "));
    assert!(f.command("POST").unwrap().text.starts_with("440 "));
    assert!(
        f.command("GROUP faction.local.r1")
            .unwrap()
            .text
            .starts_with("211 ")
    );
    for cmd in ["OVER 1", "HEAD 1", "ARTICLE 1", "BODY 1"] {
        let data = f.command(cmd).unwrap().text;
        for private in [
            "First570Line",
            "author-",
            "X555",
            "P541",
            "raven",
            "member570",
        ] {
            assert!(!data.contains(private));
        }
        if cmd != "BODY 1" {
            assert!(data.contains("anonymous@blackout.invalid"));
            assert!(data.contains("Invited577Subject"));
        }
        if matches!(cmd, "ARTICLE 1" | "BODY 1") {
            let expected = f.project().unwrap().to_wire().unwrap();
            let (headers, body) = expected.split_once("\r\n\r\n").unwrap();
            let payload = data
                .split_once("\r\n")
                .unwrap()
                .1
                .strip_suffix(".\r\n")
                .unwrap();
            let stuffed = if cmd == "ARTICLE 1" {
                let (received, text) = payload.split_once("\r\n\r\n").unwrap();
                assert_eq!(received, headers);
                text
            } else {
                payload
            };
            assert_eq!(stuffed, body.replace("\r\n.", "\r\n.."));
            assert!(stuffed.contains("\r\nFirst577Line\r\n..Dot577Line\r\nLast577Line"));
            let wire = format!("{headers}\r\n\r\n{}", stuffed.replace("\r\n..", "\r\n."));
            assert_eq!(
                Article::parse(wire.as_bytes()).unwrap().body(),
                "Either operator can read this. Blackout may misstate authorship or consent.\nSession only. Shared text can disappear. Anyone can keep a copy.\nFirst577Line\n.Dot577Line\nLast577Line"
            );
        }
    }
    f.finish().unwrap();
}

#[cfg(invited)]
#[test]
fn invited_receipt_and_membership_are_required_for_each_request() {
    let owned = Owned::new();
    let mut pending = owned.fixture(Mode::parse("invited-pending").unwrap());
    pending.command("AUTHINFO USER member570").unwrap();
    assert!(
        pending
            .command(&format!("AUTHINFO PASS {}", "a".repeat(32)))
            .unwrap()
            .text
            .starts_with("481 ")
    );
    pending.finish().unwrap();
    for mode in ["invited-hidden", "invited-expired", "invited-revoked"] {
        let mut f = owned.fixture(Mode::parse(mode).unwrap());
        login(&mut f);
        if mode != "invited-hidden" {
            assert!(
                f.command("GROUP faction.local.r1")
                    .unwrap()
                    .text
                    .starts_with("211 ")
            );
            assert!(f.command("HEAD 1").unwrap().text.starts_with("221 "));
        }
        for cmd in [
            "ARTICLE 1",
            "BODY 1",
            "HEAD 1",
            "OVER 1",
            "LIST",
            "GROUP faction.local.r1",
        ] {
            let denied = f.command(cmd).unwrap();
            assert!(denied.text.starts_with("502 ") || denied.text.starts_with("480 "));
            assert!(!denied.text.contains("577"));
        }
        f.finish().unwrap();
    }
}

#[cfg(invited)]
#[test]
fn invited_login_uses_the_receiving_board_and_its_nonzero_cursor() {
    let owned = Owned::new();
    let mut fixture = owned.fixture(Mode::parse("invited").unwrap());
    login(&mut fixture);
    assert!(
        !owned.0.join("session/board").exists(),
        "separate adapter board"
    );
    assert_eq!(fixture.baseline.len(), 2);
    assert_eq!(fixture.baseline[0].body, "local read577");
    assert_eq!(fixture.baseline[1].body, "local unread577");
    assert_eq!(fixture.read, fixture.baseline[0].id);
    assert!(fixture.read > 0);
    assert!(fixture.project().unwrap().body().contains("First577Line"));
    fixture.finish().unwrap();
}

#[cfg(peer_tls)]
#[test]
fn live_transfer_marker_has_a_fixed_shape_and_is_not_a_credential() {
    assert!(transfer_marker("Transfer581-0123456789abcdef").is_ok());
    for invalid in [
        "",
        "Transfer581-abc",
        "Transfer581-0123456789abcde\n",
        "0123456789abcdef0123456789abcdef",
    ] {
        assert!(transfer_marker(invalid).is_err());
    }
}

#[cfg(peer_tls)]
#[test]
fn idle_only_after_successful_live_header() {
    assert_eq!(
        idle_trial("invited-live-idle", "221 header\r\n"),
        Some(false)
    );
    assert_eq!(
        idle_trial("invited-live-silent", "221 header\r\n"),
        Some(true)
    );
    assert_eq!(idle_trial("invited-live-silent", "502 denied\r\n"), None);
    assert_eq!(idle_trial("invited-live", "221 header\r\n"), None);
    assert_eq!(idle_trial("invited-live-idle", "220 article\r\n"), None);
}

#[cfg(peer_tls)]
struct ScriptInput {
    now: std::rc::Rc<std::cell::Cell<u64>>,
    events: std::collections::VecDeque<(u64, Option<u8>)>,
}
#[cfg(peer_tls)]
impl Read for ScriptInput {
    fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
        match self.events.pop_front() {
            Some((now, value)) => {
                self.now.set(now);
                if let Some(value) = value {
                    bytes[0] = value;
                    Ok(1)
                } else {
                    Err(io::ErrorKind::TimedOut.into())
                }
            }
            None => Ok(0),
        }
    }
}
#[cfg(peer_tls)]
fn script(events: impl IntoIterator<Item = (u64, Option<u8>)>) -> ScriptInput {
    ScriptInput {
        now: std::rc::Rc::new(std::cell::Cell::new(0)),
        events: events.into_iter().collect(),
    }
}

#[cfg(peer_tls)]
#[test]
fn timed_input_accepts_early_command_and_evaluates_every_byte() {
    let mut input = script(b"ARTICLE 1\r\n".iter().map(|&byte| (0, Some(byte))));
    let mut checks = 0;
    let command = member_command(&mut input, |_| {
        checks += 1;
        Ok(())
    })
    .unwrap();
    assert_eq!(command.as_deref(), Some(b"ARTICLE 1\r\n".as_slice()));
    assert!(checks >= 11);
    assert_eq!(input.now.get(), 0);
}

#[cfg(peer_tls)]
#[test]
fn timed_input_keeps_healthy_session_across_incomplete_command() {
    let mut receipt = crate::model::Receipt::new();
    let events = b"ART"
        .iter()
        .map(|&b| (0, Some(b)))
        .chain([5000, 10000, 15000].map(|now| (now, None)))
        .chain(b"ICLE 1\r\n".iter().map(|&b| (16000, Some(b))));
    let mut input = script(events);
    let now = input.now.clone();
    let mut discarded = [false; 2];
    let command = member_command(&mut input, |_| {
        assert!(!receipt.service(now.get(), false, &mut discarded));
        Ok(())
    })
    .unwrap();
    assert_eq!(command.as_deref(), Some(b"ARTICLE 1\r\n".as_slice()));
    assert_eq!(discarded, [false; 2]);
    assert!(receipt.article_at(now.get()).is_some());
}

#[cfg(peer_tls)]
#[test]
fn timed_input_discards_before_split_command_remainder_arrives() {
    let mut receipt = crate::model::Receipt::new();
    let events = b"ART"
        .iter()
        .map(|&b| (0, Some(b)))
        .chain([5000, 10000, 14999, 15000].map(|now| (now, None)))
        .chain(b"ICLE 1\r\n".iter().map(|&b| (16000, Some(b))));
    let mut input = script(events);
    let now = input.now.clone();
    let mut discarded = [false; 2];
    let mut before_remainder = false;
    let command = member_command(&mut input, |pending| {
        let stopped = receipt.service(now.get(), true, &mut discarded);
        if now.get() == 15000 {
            assert_eq!(pending, b"ART");
            assert!(stopped);
            assert_eq!(discarded, [true; 2]);
            assert!(receipt.article_at(now.get()).is_none());
            before_remainder = true;
        }
        if now.get() >= 16000 {
            assert!(before_remainder);
        }
        Ok(())
    })
    .unwrap();
    assert_eq!(command.as_deref(), Some(b"ARTICLE 1\r\n".as_slice()));
    assert!(before_remainder);
}

#[cfg(peer_tls)]
#[test]
fn timed_input_bounds_command_and_finishes_clean_or_partial_eof() {
    let mut empty = script([]);
    assert!(member_command(&mut empty, |_| Ok(())).unwrap().is_none());
    let mut partial = script(b"ART".iter().map(|&b| (0, Some(b))));
    assert_eq!(
        member_command(&mut partial, |_| Ok(())).unwrap().unwrap(),
        b"ART"
    );
    let mut oversized = script((0..600).map(|_| (0, Some(b'A'))));
    assert_eq!(
        member_command(&mut oversized, |_| Ok(()))
            .unwrap()
            .unwrap()
            .len(),
        513
    );
    assert_eq!(oversized.events.len(), 87);
}

#[cfg(peer_tls)]
struct ScriptOutput {
    now: std::rc::Rc<std::cell::Cell<u64>>,
    events: std::collections::VecDeque<(u64, io::Result<usize>)>,
    bytes: Vec<u8>,
}
#[cfg(peer_tls)]
impl Write for ScriptOutput {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let (now, result) = self.events.pop_front().expect("unexpected output attempt");
        self.now.set(now);
        let count = result?;
        assert!(count <= bytes.len());
        self.bytes.extend_from_slice(&bytes[..count]);
        Ok(count)
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
#[cfg(peer_tls)]
fn output_script(events: impl IntoIterator<Item = (u64, io::Result<usize>)>) -> ScriptOutput {
    ScriptOutput {
        now: std::rc::Rc::new(std::cell::Cell::new(0)),
        events: events.into_iter().collect(),
        bytes: Vec::new(),
    }
}

#[cfg(peer_tls)]
#[test]
fn stalled_output_keeps_healthy_receipt_and_finishes_original_bytes_once() {
    let mut receipt = crate::model::Receipt::new();
    let text = b"220 First577Line\r\n";
    let mut out = output_script([
        (0, Ok(4)),
        (5000, Err(io::ErrorKind::WouldBlock.into())),
        (10000, Err(io::ErrorKind::TimedOut.into())),
        (15000, Err(io::ErrorKind::Interrupted.into())),
        (16000, Ok(text.len() - 4)),
    ]);
    let now = out.now.clone();
    let mut discarded = [false; 2];
    assert_eq!(
        member_output(&mut out, text, || {
            Ok(!receipt.service(now.get(), false, &mut discarded))
        })
        .unwrap(),
        text.len()
    );
    assert_eq!(out.bytes, text);
    assert!(receipt.article_at(now.get()).is_some());
    assert_eq!(discarded, [false; 2]);
}

#[cfg(peer_tls)]
#[test]
fn stalled_output_discards_before_another_article_byte_after_deadline() {
    let mut receipt = crate::model::Receipt::new();
    let text = b"220 First577Line\r\n";
    let mut out = output_script([
        (0, Ok(4)),
        (5000, Err(io::ErrorKind::WouldBlock.into())),
        (10000, Err(io::ErrorKind::TimedOut.into())),
        (15000, Err(io::ErrorKind::WouldBlock.into())),
        (16000, Ok(text.len() - 4)),
    ]);
    let now = out.now.clone();
    let mut discarded = [false; 2];
    assert_eq!(
        member_output(&mut out, text, || {
            Ok(!receipt.service(now.get(), true, &mut discarded))
        })
        .unwrap(),
        4
    );
    assert_eq!(out.bytes, b"220 ");
    assert_eq!(out.events.len(), 1);
    assert_eq!(discarded, [true; 2]);
    assert!(receipt.article_at(now.get()).is_none());
}

#[cfg(peer_tls)]
#[test]
fn pending_output_rechecks_member_approval_before_resuming() {
    let owned = Owned::new();
    let mut fixture = owned.fixture(Mode::Approved);
    login(&mut fixture);
    let mut out = output_script([
        (0, Ok(4)),
        (1, Err(io::ErrorKind::WouldBlock.into())),
        (2, Ok(4)),
    ]);
    let now = out.now.clone();
    assert_eq!(
        member_output(&mut out, b"220 body", || {
            if now.get() == 1 {
                fixture.source.status(Status::Revoked)?;
            }
            Ok(fixture.approved())
        })
        .unwrap(),
        4
    );
    assert_eq!(out.bytes, b"220 ");
    assert_eq!(out.events.len(), 1);
}

#[cfg(peer_tls)]
#[test]
fn output_closure_bounds_and_time_budget_do_not_retry_forever() {
    for error in [io::ErrorKind::BrokenPipe, io::ErrorKind::ConnectionReset] {
        let mut closed = output_script([(0, Err(error.into()))]);
        assert!(member_output(&mut closed, b"220 body", || Ok(true)).is_err());
    }
    let mut zero = output_script([(0, Ok(0))]);
    assert!(member_output(&mut zero, b"220 body", || Ok(true)).is_err());
    let mut oversized = output_script([]);
    assert!(member_output(&mut oversized, &vec![b'x'; 32769], || Ok(true)).is_err());
    let mut timed = output_script([
        (40000, Err(io::ErrorKind::WouldBlock.into())),
        (40001, Ok(1)),
    ]);
    let now = timed.now.clone();
    assert!(
        member_output(&mut timed, b"x", || {
            if now.get() >= 40000 {
                Err("trial time exceeded".into())
            } else {
                Ok(true)
            }
        })
        .is_err()
    );
    assert_eq!(timed.events.len(), 1);
    let mut attempts =
        output_script((0..5000).map(|_| (0, Err(io::ErrorKind::Interrupted.into()))));
    assert!(member_output(&mut attempts, b"x", || Ok(true)).is_err());
    assert!(!attempts.events.is_empty());
}

#[cfg(peer_tls)]
#[test]
fn closed_member_output_ends_the_trial_without_hiding_other_failures() {
    for end in [
        Ok(0),
        Err(io::ErrorKind::BrokenPipe.into()),
        Err(io::ErrorKind::ConnectionReset.into()),
    ] {
        let mut writer = output_script([(0, Ok(4)), (1, end)]);
        let result = member_output(&mut writer, b"220 body", || Ok(true));
        assert_eq!(output_progress(result).unwrap(), None);
        assert_eq!(writer.bytes, b"220 ");
    }
    assert!(output_progress(Err("trial time exceeded".into())).is_err());
    assert_eq!(output_progress(Ok(4)).unwrap(), Some(4));
}
