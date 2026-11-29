//! Real PTY acceptance for revising the same foreground mail intent.
use super::super::{
    LocalTerminal, Screen,
    inbox::{Entry, Status},
    now,
};
use faction_client::{
    mail_checkpoint::{CheckpointVault, Wire},
    mail_data::{Data, hex},
    mail_vault::Store,
};
use faction_omemo::{Device, sce};
use std::{
    fs,
    io::Write,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

const QUEUE: &str = "Type queue to persist encrypted ciphertext: ";
const CANCEL: &str = "Writing cancelled; no ciphertext queued.";

fn subprocess(behavior: &str) {
    let child = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "checkpoint_ui::writing_tests::review::review_helper",
            "--ignored",
            "--nocapture",
        ])
        .env("FACTION_REVIEW_BEHAVIOR", behavior)
        .output()
        .unwrap();
    print!("{}", String::from_utf8_lossy(&child.stdout));
    assert!(
        child.status.success(),
        "{}{}",
        String::from_utf8_lossy(&child.stdout),
        String::from_utf8_lossy(&child.stderr)
    );
}

#[test]
fn body_revision_real_pty() {
    subprocess("edit");
}

#[test]
fn subject_revision_real_pty() {
    subprocess("subject");
}

// Wait for a NEW occurrence. Old code explicitly cancels on edit/subject; report
// that result immediately instead of waiting for a prompt it cannot produce.
fn wait(
    capture: &Path,
    input: &mut fs::File,
    start: usize,
    needle: &str,
) -> Result<String, String> {
    let until = Instant::now() + Duration::from_secs(10);
    loop {
        let text = fs::read_to_string(capture).unwrap();
        let new = &text[start..];
        if new.contains(needle) {
            return Ok(text);
        }
        if new.contains(CANCEL) {
            return Err(format!(
                "old cancellation observed while expecting {needle}"
            ));
        }
        if Instant::now() >= until {
            input.write_all(b"\x03").unwrap();
            return Err(format!("PTY deadline awaiting {needle}"));
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

struct Fixture {
    root: PathBuf,
    vault: Option<CheckpointVault>,
}
impl Drop for Fixture {
    fn drop(&mut self) {
        drop(self.vault.take());
        assert!(self.root.join("OWNED").is_file());
        fs::remove_dir_all(&self.root).unwrap();
        assert!(!self.root.exists());
        println!("owned fixture removed; PTY drivers joined and TTY restored");
    }
}

#[test]
#[ignore = "owned child exercised by the two review acceptance tests"]
fn review_helper() {
    let behavior = std::env::var("FACTION_REVIEW_BEHAVIOR").unwrap();
    let mut random = [0; 16];
    getrandom::fill(&mut random).unwrap();
    let root = std::env::temp_dir()
        .canonicalize()
        .unwrap()
        .join(format!("faction393-review-OWNED-{}", hex(&random)));
    fs::create_dir(&root).unwrap();
    fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).unwrap();
    fs::write(root.join("OWNED"), b"synthetic issue 393/394 PTY fixture\n").unwrap();
    let time = now().unwrap();
    let (mut vault, _) = CheckpointVault::create(
        Store::at(&root.join("vault"), true).unwrap(),
        Data::new("alice@home.test".into()).unwrap(),
        b"synthetic review test password",
        101,
        time,
    )
    .unwrap();
    let mut peer = Device::fresh().unwrap();
    let local = vault.bundle().unwrap();
    let remote = peer.bundle().unwrap();
    vault
        .enroll(
            "bob@away.test",
            202,
            &format!("ed25519:{}", hex(&remote.identity)),
            time,
        )
        .unwrap();
    peer.trust(&format!("ed25519:{}", hex(&local.identity)))
        .unwrap();
    peer.start(&local).unwrap();
    let plain = sce::encode(
        "bob@away.test",
        "alice@home.test",
        time,
        "selected λ",
        "received source body",
    )
    .unwrap();
    let incoming = peer.seal(&plain).unwrap();
    vault
        .receive(
            &Wire {
                namespace: "urn:xmpp:omemo:2".into(),
                from: "bob@away.test".into(),
                to: "alice@home.test".into(),
                device: 202,
                to_device: 101,
                identity: remote.identity,
                sent_at: time,
                key: incoming.key,
                prekey: incoming.prekey,
                payload: incoming.payload,
            },
            time,
        )
        .unwrap();
    vault.enable_read_tracking().unwrap();
    let mut fixture = Fixture {
        root,
        vault: Some(vault),
    };
    let mut failures = Vec::new();
    for unicode in [false, true] {
        for case in ["queue", "cancel", "clear-or-keep", "reply"] {
            let v = fixture.vault.as_mut().unwrap();
            let original = fs::read(fixture.root.join("vault/mail.fkv")).unwrap();
            let history = v.history().unwrap().len();
            let pending = v.inspect_outbox().unwrap().len();
            let capture = fixture
                .root
                .join(format!("{behavior}-{unicode}-{case}.txt"));
            let (master, slave) = faction_client_pty::open(24, 40).unwrap();
            let mut input = fs::File::from(master);
            let observer = fs::File::from(slave.try_clone().unwrap());
            let saved = rustix::termios::tcgetattr(&slave).unwrap();
            let mut raw = saved.clone();
            raw.make_raw();
            rustix::termios::tcsetattr(&slave, rustix::termios::OptionalActions::Now, &raw)
                .unwrap();
            let mut term = LocalTerminal {
                input: slave.into(),
                output: fs::File::create(&capture).unwrap(),
                saved: saved.clone(),
            };
            let reply = case == "reply";
            let expected_subject = if behavior == "subject" && case != "clear-or-keep" {
                "revised 界"
            } else if reply {
                "Re: selected λ"
            } else {
                "original λ"
            };
            let expected_body = if behavior == "edit" {
                if case == "clear-or-keep" {
                    "cleared λ"
                } else {
                    "first λ\n\n.done\nreplacement 界"
                }
            } else {
                "first λ\n\n.done\nlast 界"
            };
            let (screen_result, driver_result) = std::thread::scope(|scope| {
                let driver = scope.spawn(|| {
                    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(
                        || -> Result<(), String> {
                            if reply {
                                wait(&capture, &mut input, 0, "Type read to acknowledge locally")?;
                                input.write_all(b"\r").unwrap();
                                wait(&capture, &mut input, 0, "[W] Write multiline reply")?;
                                input.write_all(b"w").unwrap();
                            }
                            wait(
                                &capture,
                                &mut input,
                                0,
                                if reply {
                                    "Subject (Enter keeps suggestion;"
                                } else {
                                    "Subject (128 UTF-8 bytes): "
                                },
                            )?;
                            input
                                .write_all(if reply {
                                    b"\r"
                                } else {
                                    "original λ\r".as_bytes()
                                })
                                .unwrap();
                            wait(&capture, &mut input, 0, "write> ")?;
                            input
                                .write_all("first λ\r\r..done\rlast 界\r.done\rqueue\r".as_bytes())
                                .unwrap();
                            let first = wait(&capture, &mut input, 0, QUEUE)?;
                            assert_eq!(
                                fs::read(fixture.root.join("vault/mail.fkv")).unwrap(),
                                original
                            );
                            let offset = first.len();
                            input.write_all(format!("{behavior}\r").as_bytes()).unwrap();
                            if behavior == "edit" {
                                wait(&capture, &mut input, offset, "write> ")?;
                                if case == "cancel" {
                                    input.write_all(b".cancel\r").unwrap();
                                    return Ok(());
                                }
                                if case == "clear-or-keep" {
                                    input.write_all(b".clear\r").unwrap();
                                    // Existing body limits still apply after resumption.
                                    input
                                        .write_all(format!("{}\r", "x".repeat(1025)).as_bytes())
                                        .unwrap();
                                    input
                                        .write_all("cleared λ\r.done\rqueue\r".as_bytes())
                                        .unwrap();
                                } else {
                                    input
                                        .write_all(
                                            ".undo\rreplacement 界\r.done\rqueue\r".as_bytes(),
                                        )
                                        .unwrap();
                                }
                            } else {
                                wait(
                                    &capture,
                                    &mut input,
                                    offset,
                                    "Subject (Enter keeps current;",
                                )?;
                                input
                                    .write_all(if case == "clear-or-keep" {
                                        b"\rqueue\r"
                                    } else {
                                        "revised 界\rqueue\r".as_bytes()
                                    })
                                    .unwrap();
                            }
                            let second = wait(&capture, &mut input, offset, QUEUE)?;
                            let review = second[offset..]
                                .split("Review local multiline intent:")
                                .last()
                                .unwrap();

                            assert!(review.contains("CURRENT recipient: bob@away.test\r\n"));
                            assert!(review.contains(&format!(
                                "CURRENT device: 202 / ed25519:{}",
                                hex(&remote.identity)
                            )));
                            assert!(review.contains(&format!(
                                "Subject: {}\r\n",
                                super::super::inert(expected_subject, unicode).as_str()
                            )));
                            let rows: Vec<_> = review
                                .split("\r\n")
                                .filter_map(|line| {
                                    line.strip_prefix("| ").or_else(|| {
                                        line.strip_prefix("Body: ").filter(|body| !body.is_empty())
                                    })
                                })
                                .collect();
                            let expected: Vec<_> = expected_body
                                .split('\n')
                                .map(|line| super::super::inert(line, unicode).to_string())
                                .collect();
                            assert_eq!(rows, expected, "complete reviewed body differs");
                            assert_eq!(
                                fs::read(fixture.root.join("vault/mail.fkv")).unwrap(),
                                original,
                                "edit, review or queued typeahead mutated checkpoint"
                            );
                            input
                                .write_all(if case == "cancel" { b"\r" } else { b"queue\r" })
                                .unwrap();
                            Ok(())
                        },
                    ));
                    let result =
                        outcome.unwrap_or_else(|_| Err("PTY driver assertion failed".into()));
                    if result.is_err() {
                        let _ = input.write_all(b"\x03");
                    }
                    result
                });
                let mut screen = Screen {
                    term: &mut term,
                    activity: Instant::now(),
                    unicode,
                };
                let result = if reply {
                    screen.inbox_record_mode(
                        v,
                        Entry {
                            index: 0,
                            status: Status::Unread,
                        },
                        true,
                    )
                } else {
                    screen.write_message(v, None)
                };
                (result, driver.join().unwrap())
            });
            drop(term);
            super::assert_configured_terminal(&observer, &saved);
            if let Some(dir) = std::env::var_os("FACTION_REVIEW_EVIDENCE") {
                fs::copy(&capture, Path::new(&dir).join(capture.file_name().unwrap())).unwrap();
            }
            if let Err(error) = driver_result {
                failures.push(format!("{behavior}/{unicode}/{case}: {error}"));
            } else {
                assert!(screen_result.is_ok(), "{screen_result:?}");
                let queue = case != "cancel";
                assert_eq!(v.history().unwrap().len(), history + usize::from(queue));
                assert_eq!(
                    v.inspect_outbox().unwrap().len(),
                    pending + usize::from(queue)
                );
                if queue {
                    let row = v.history().unwrap().last().unwrap();
                    assert_eq!(row.subject.as_str(), expected_subject);
                    assert_eq!(row.body.as_str(), expected_body);
                    assert_eq!(row.address, "bob@away.test");
                    assert_eq!(row.device, 202);
                } else {
                    assert_eq!(
                        fs::read(fixture.root.join("vault/mail.fkv")).unwrap(),
                        original
                    );
                }
                assert_eq!(
                    v.received_read(0, v.history().unwrap()[0].received_id().unwrap())
                        .unwrap(),
                    Some(false)
                );
            }
            println!(
                "{behavior}/{unicode}/{case}: {}",
                if failures
                    .last()
                    .is_some_and(|s| s.starts_with(&format!("{behavior}/{unicode}/{case}:")))
                {
                    "FAIL"
                } else {
                    "pass"
                }
            );
        }
    }
    drop(fixture);
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
