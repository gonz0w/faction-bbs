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
