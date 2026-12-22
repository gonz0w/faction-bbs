//! Disposable #501 terminal adapter. Run through tools/smoke_article_consent.py.
#![forbid(unsafe_code)]
use faction_core::{Board, PostDraft, Status, request_id};
use faction_pages::article_consent::{Action, Prompt};
use std::{fs, os::unix::fs::DirBuilderExt};

#[test]
fn sharing_requires_completed_display_and_preserves_local_reading() {
    let directory =
        std::env::temp_dir().join(format!("faction501-unit-OWNED-{}", request_id().unwrap()));
    fs::DirBuilder::new()
        .mode(0o700)
        .create(&directory)
        .unwrap();
    struct Owned(std::path::PathBuf);
    impl Drop for Owned {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).unwrap();
            assert!(!self.0.exists());
        }
    }
    let owned = Owned(directory);
    let mut board = Board::open(&owned.0.join("board")).unwrap();
    let secret = request_id().unwrap();
    board.bootstrap("sysop", &secret).unwrap();
    let root = board.authenticate("sysop", &secret).unwrap();
    board.register("raven", &secret).unwrap();
    board.set_status(&root, "raven", Status::Approved).unwrap();
    let author = board.authenticate("raven", &secret).unwrap();
    let invitation = board.invite_room(&root, 1, "harbor", [0xab; 16]).unwrap();
    let post = board
        .post_article(
            &author,
            1,
            &request_id().unwrap(),
            PostDraft {
                subject: "Night café",
                body: "exact  text \n",
                reply_to: None,
            },
        )
        .unwrap();
    let before = board.rooms(&author).unwrap();
    let mut prompt = Prompt::new(
        board
            .preview_article(&author, &invitation, post.id)
            .unwrap(),
    );
    assert!(matches!(prompt.answer("SHARE"), Action::Declined));
    assert_eq!(board.rooms(&author).unwrap(), before);
    assert_eq!(board.posts(&author, 1, 0).unwrap()[0], post);
    drop(board);
    drop(owned);
}

#[test]
#[ignore = "requires the disposable PTY runner tools/smoke_article_consent.py"]
fn article_terminal() -> Result<(), Box<dyn std::error::Error>> {
    terminal_journey()
}

use faction_core::Session;
use faction_terminal::{LineEditor, LineEvent};
use rustix::{
    event::{PollFd, PollFlags, Timespec, poll},
    termios::{QueueSelector, tcdrain, tcflush, tcgetwinsize},
};
use std::{
    env,
    fs::File,
    io::{IsTerminal, Read, Write},
    time::{Duration, Instant},
};

type TestResult<T> = Result<T, Box<dyn std::error::Error>>;
const BODY: &str = "one  two \nback\\slash café\n";

fn input(tty: &mut File, timeout: Duration) -> TestResult<Option<String>> {
    let started = Instant::now();
    let mut editor = LineEditor::default();
    while started.elapsed() < timeout {
        let mut fds = [PollFd::new(&*tty, PollFlags::IN)];
        poll(
            &mut fds,
            Some(&Timespec {
                tv_sec: 0,
                tv_nsec: 100_000_000,
            }),
        )?;
        if fds[0].revents().is_empty() {
            continue;
        }
        let mut byte = [0];
        match tty.read(&mut byte) {
            Ok(0) => return Ok(None),
            Err(e) if e.raw_os_error() == Some(5) => return Ok(None),
            Err(e) => return Err(e.into()),
            Ok(_) => {}
        }
        match editor.feed(byte[0], Instant::now()) {
            Some(LineEvent::Submit(line)) => return Ok(Some(line)),
            Some(LineEvent::Cancel | LineEvent::Discarded) => return Ok(None),
            None => {}
        }
    }
    Ok(None)
}

fn geometry(tty: &File) -> TestResult<bool> {
    let size = tcgetwinsize(tty)?;
    Ok(size.ws_col >= 40 && size.ws_row >= 18)
}

// On the fixture's third (final) page, hold back the body until the PTY
// driver has queued SHARE. Never read that answer on the writer's behalf.
struct SlowPage<'a> {
    tty: &'a mut File,
    hold: bool,
}

impl Write for SlowPage<'_> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        let n = self.tty.write(bytes)?;
        if self.hold && bytes[..n].contains(&b'\n') {
            self.hold = false;
            let mut fds = [PollFd::new(&*self.tty, PollFlags::IN)];
            let wait = Timespec {
                tv_sec: 3,
                tv_nsec: 0,
            };
            poll(&mut fds, Some(&wait))?;
            assert!(fds[0].revents().contains(PollFlags::IN));
        }
        Ok(n)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.tty.flush()
    }
}

fn check_local(
    board: &mut Board,
    root: &Session,
    original: &faction_core::Post,
    before: &[faction_core::Room],
) -> TestResult<()> {
    assert_eq!(board.rooms(root)?, before);
    assert_eq!(&board.posts(root, 1, 0)?[0], original);
    board.post(root, 1, &request_id()?, "ordinary local follow-up", None)?;
    assert_eq!(board.posts(root, 1, 0)?.len(), 2);
    Ok(())
}

fn terminal_journey() -> TestResult<()> {
    let directory = env::temp_dir();
    assert_eq!(fs::read(directory.join("OWNED"))?, b"501\n");
    let ansi = env::var("ARTICLE_MODE")? == "ansi";
    let scenario = env::var("ARTICLE_SCENARIO")?;
    assert!(
        [
            "success",
            "early",
            "decline",
            "interrupt",
            "eof",
            "timeout",
            "replace",
            "hold",
            "revoke",
            "geometry",
            "prequeue",
            "midpage"
        ]
        .contains(&scenario.as_str())
    );
    let mut tty = File::options()
        .read(true)
        .write(true)
        .open(env::var("ARTICLE_PTY")?)?;
    assert!(tty.is_terminal());
    assert!(!directory.join("board").exists());
    let mut board = Board::open(&directory.join("board"))?;
    let secret = request_id()?;
    board.bootstrap("sysop", &secret)?;
    let root = board.authenticate("sysop", &secret)?;
    board.register("raven", &secret)?;
    board.set_status(&root, "raven", Status::Approved)?;
    let author = board.authenticate("raven", &secret)?;
    let invitation = board.invite_room(&root, 1, "harbor", [0xab; 16])?;
    let original = board.post_article(
        &author,
        1,
        &request_id()?,
        PostDraft {
            subject: "Night sample",
            body: BODY,
            reply_to: None,
        },
    )?;
    let before = board.rooms(&root)?;
    let preview = board.preview_article(&author, &invitation, original.id)?;
    let h = preview.headers();
    let expected = format!(
        "Date: {}\r\nFrom: {}\r\nMessage-ID: {}\r\nNewsgroups: faction.invited\r\nPath: origin.invalid!not-for-mail\r\nSubject: Night sample\r\nMIME-Version: 1.0\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Transfer-Encoding: quoted-printable\r\n\r\none=20=20two=20\r\nback\\slash=20caf=C3=A9\r\n",
        h.date, h.from, h.message_id
    );
    let mut prompt = Prompt::new(preview);
    let timeout = Duration::from_secs(if scenario == "timeout" { 1 } else { 8 });
    let mut granted = false;
    let mut page = 0;
    loop {
        if !geometry(&tty)? {
            write!(tty, "Unavailable\r\n")?;
            break;
        }
        page += 1;
        prompt.show(
            &mut SlowPage {
                tty: &mut tty,
                hold: scenario == "midpage" && page == 3,
            },
            ansi,
            |page| {
                tcdrain(&*page.tty)?;
                tcflush(&*page.tty, QueueSelector::IFlush)?;
                Ok(())
            },
        )?;
        let response = input(&mut tty, timeout)?;
        write!(tty, "\r\n")?;
        let Some(answer) = response else {
            write!(tty, "Declined\r\n")?;
            break;
        };
        if !geometry(&tty)? {
            break;
        }
        match prompt.answer(&answer) {
            Action::Next => continue,
            Action::Declined => {
                write!(tty, "Declined\r\n")?;
                break;
            }
            Action::Confirm(preview) => {
                match scenario.as_str() {
                    "hold" => board.hold_article(&root, &invitation, original.id)?,
                    "revoke" => board.set_status(&root, "raven", Status::Revoked)?,
                    "replace" => {
                        board.remove_invitation(&root, &invitation)?;
                        let _new = board.invite_room(&root, 1, "harbor", [0xcd; 16])?;
                    }
                    _ => {}
                }
                match board.consent_article(&author, &invitation, *preview) {
                    Err(_) => {
                        assert!(["hold", "revoke", "replace"].contains(&scenario.as_str()));
                        write!(tty, "Unavailable\r\n")?;
                    }
                    Ok(consent) => {
                        assert_eq!(scenario, "success");
                        let bytes = board.invited_article(&author, &invitation, &consent)?;
                        assert_eq!(bytes, expected);
                        assert_eq!(
                            board.invited_article(&author, &invitation, &consent)?,
                            expected
                        );
                        granted = true;
                        write!(
                            tty,
                            "Authorized locally. No delivery.\r\nType WITHDRAW to remove consent> "
                        )?;
                        tty.flush()?;
                        let withdrawal = input(&mut tty, timeout)?;
                        write!(tty, "\r\n")?;
                        assert_eq!(withdrawal.as_deref(), Some("WITHDRAW"));
                        board.withdraw_article(&author, &invitation, original.id)?;
                        assert!(
                            board
                                .invited_article(&author, &invitation, &consent)
                                .is_err()
                        );
                        write!(tty, "Withdrawn\r\n")?;
                    }
                }
                break;
            }
        }
    }
    assert_eq!(granted, scenario == "success");
    check_local(&mut board, &root, &original, &before)?;
    tty.flush()?;
    drop(board);
    assert!(directory.join("board").is_dir());
    Ok(())
}
