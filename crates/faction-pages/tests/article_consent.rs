use faction_core::{Board, PostDraft, article_consent::Preview, request_id};
use faction_pages::article_consent::{Action, Prompt};
use std::{
    fs,
    io::{self, Write},
    os::unix::fs::DirBuilderExt,
    path::PathBuf,
};

struct Temp(PathBuf);
impl Drop for Temp {
    fn drop(&mut self) {
        assert_eq!(fs::read(self.0.join("OWNED")).unwrap(), b"501");
        fs::remove_dir_all(&self.0).unwrap();
        assert!(!self.0.exists());
    }
}

fn preview(body: &str) -> Preview {
    let dir = std::env::temp_dir().join(format!("faction501-OWNED-{}", request_id().unwrap()));
    fs::DirBuilder::new().mode(0o700).create(&dir).unwrap();
    fs::write(dir.join("OWNED"), b"501").unwrap();
    let temp = Temp(dir);
    let mut b = Board::open(&temp.0.join("board")).unwrap();
    let secret = request_id().unwrap();
    b.bootstrap("local-only", &secret).unwrap();
    let session = b.authenticate("local-only", &secret).unwrap();
    let invitation = b.invite_room(&session, 1, "harbor", [0xab; 16]).unwrap();
    let post = b
        .post_article(
            &session,
            1,
            &request_id().unwrap(),
            PostDraft {
                subject: "Night café",
                body,
                reply_to: None,
            },
        )
        .unwrap();
    b.preview_article(&session, &invitation, post.id).unwrap()
}

const MORE: &str = "Type NEXT or Enter to cancel> ";
const FINAL: &str = "Type SHARE or Enter to cancel> ";

#[test]
fn exact_disclosures_are_paged_and_only_the_last_complete_screen_can_confirm() {
    for ansi in [false, true] {
        let body = format!(" a  b\n\\s \u{202e} \n{} end \n", "本".repeat(320));
        let original = preview(&body);
        let headers = original.headers().clone();
        let mut p = Prompt::new(original);
        let mut rows = Vec::new();
        for page in 1..=32 {
            let mut bytes = Vec::new();
            p.show(&mut bytes, ansi, |bytes| {
                assert!(bytes.ends_with(b"\r\n"));
                Ok(())
            })
            .unwrap();
            assert!(bytes.is_ascii() && bytes.len() <= 800);
            let raw = String::from_utf8(bytes).unwrap();
            let visible = if ansi {
                raw.strip_prefix("\x1b[2J\x1b[H").unwrap()
            } else {
                &raw
            };
            assert!(!visible.contains('\x1b'));
            let lines: Vec<_> = visible.split("\r\n").collect();
            assert!(lines.len() <= 18 && lines.iter().all(|s| s.len() < 40));
            assert!(lines[0].starts_with(&format!("Article preview {page}/")));
            rows.extend(lines[1..lines.len() - 1].iter().map(|s| s.to_string()));
            if visible.ends_with(MORE) {
                assert!(page < 32, "expected a final confirmation page");
                assert!(!visible.contains(FINAL));
                assert!(matches!(p.answer("NEXT"), Action::Next));
            } else {
                assert!(page > 1 && visible.ends_with(FINAL));
                let Action::Confirm(exact) = p.answer("SHARE") else {
                    panic!("grant expected")
                };
                assert_eq!(exact.headers(), &headers);
                assert_eq!(exact.body(), body);
                assert!(matches!(p.answer("SHARE"), Action::Declined));
                break;
            }
        }
        let text = rows.join(" ");
        assert!(text.contains("Peer: harbor") && text.contains(&"ab".repeat(16)));
        assert!(text.contains("Both operators") && text.contains("retain copies"));
        let value = |name: &str| -> String {
            let index = rows.iter().position(|v| v == name).unwrap();
            rows[index + 1..]
                .iter()
                .map_while(|s| s.strip_prefix("| "))
                .collect()
        };
        assert_eq!(value("From"), headers.from);
        assert_eq!(value("Message-ID"), headers.message_id);
        assert_eq!(value("Date"), headers.date);
        assert_eq!(value("Path"), headers.path);
        assert_eq!(value("Newsgroups"), "faction.invited");
        assert_eq!(value("References"), "(none)");
        assert_eq!(value("Subject"), r"Night\scaf\u{e9}");
        assert_eq!(
            value("Body"),
            format!(
                r"\sa\s\sb\n\\s\s\u{{202e}}\s\n{}\send\s\n",
                r"\u{672c}".repeat(320)
            )
        );
        assert!(!text.contains("local-only"));
    }
}

struct Broken;
impl Write for Broken {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Err(io::ErrorKind::BrokenPipe.into())
    }
}
#[test]
fn interrupted_output_and_premature_or_inexact_answers_consume_the_preview() {
    let mut p = Prompt::new(preview("no output"));
    assert!(matches!(p.answer("SHARE"), Action::Declined));
    assert!(p.show(&mut Vec::new(), false, |_| Ok(())).is_err());
    let mut p = Prompt::new(preview("early"));
    p.show(&mut Vec::new(), false, |_| Ok(())).unwrap();
    assert!(matches!(p.answer("SHARE"), Action::Declined));
    for answer in ["", "SHARE ", "share", "NEXT", "\x1bSHARE", "SHARE\n"] {
        let mut p = Prompt::new(preview("content"));
        loop {
            let mut bytes = Vec::new();
            p.show(&mut bytes, false, |_| Ok(())).unwrap();
            if bytes.ends_with(FINAL.as_bytes()) {
                break;
            }
            assert!(matches!(p.answer("NEXT"), Action::Next));
        }
        assert!(matches!(p.answer(answer), Action::Declined));
        assert!(matches!(p.answer("SHARE"), Action::Declined));
    }
    let mut p = Prompt::new(preview("broken output"));
    assert!(p.show(&mut Broken, true, |_| Ok(())).is_err());
    assert!(matches!(p.answer("SHARE"), Action::Declined));
    let mut p = Prompt::new(preview("cannot discard input"));
    assert!(
        p.show(&mut Vec::new(), false, |_| Err(
            io::ErrorKind::Interrupted.into()
        ))
        .is_err()
    );
    assert!(matches!(p.answer("SHARE"), Action::Declined));
}
