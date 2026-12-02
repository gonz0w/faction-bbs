use super::{
    conversation::{Conversation, Preview, render},
    inbox::{Entry, Filter, Inbox, Status, within_group},
};
fn entries(n: usize) -> Vec<Entry> {
    (0..n)
        .map(|index| Entry {
            index,
            status: Status::Unread,
        })
        .collect()
}
fn indices(model: &Conversation) -> Vec<usize> {
    model.visible().iter().map(|e| e.index).collect()
}

#[test]
fn retained_reader_reports_exact_local_pin_without_writing() {
    correspondent_control_child("retained_reader_pin_helper");
}

#[test]
fn local_pin_clock_bounds_and_recovery_are_presentation_only() {
    correspondent_control_child("local_pin_clock_helper");
}

#[test]
#[ignore = "owned deterministic subprocess for local pin clock boundaries"]
fn local_pin_clock_helper() {
    use faction_client::{
        mail_checkpoint::CheckpointVault,
        mail_data::{Data, hex},
        mail_vault::Store,
    };
    use faction_omemo::Device;
    use std::os::unix::fs::PermissionsExt;
    struct Owned(std::path::PathBuf);
    impl Drop for Owned {
        fn drop(&mut self) {
            std::fs::remove_dir_all(&self.0).unwrap();
        }
    }
    let mut random = [0; 16];
    getrandom::fill(&mut random).unwrap();
    let root = Owned(
        std::env::temp_dir()
            .canonicalize()
            .unwrap()
            .join(format!("faction427-clock-OWNED-{}", hex(&random))),
    );
    std::fs::create_dir(&root.0).unwrap();
    std::fs::set_permissions(&root.0, std::fs::Permissions::from_mode(0o700)).unwrap();
    std::fs::write(root.0.join("OWNED"), b"synthetic pin clock controls\n").unwrap();
    let (mut vault, _) = CheckpointVault::create(
        Store::at(&root.0.join("vault"), true).unwrap(),
        Data::new("alice@home.test".into()).unwrap(),
        b"synthetic clock password",
        101,
        100,
    )
    .unwrap();
    let remote = Device::fresh().unwrap().bundle().unwrap();
    vault
        .enroll(
            "bob@away.test",
            202,
            &format!("ed25519:{}", hex(&remote.identity)),
            100,
        )
        .unwrap();
    vault.start(&remote, 100).unwrap();
    vault.queue([1; 16], "clock", "body", 100, 100).unwrap();
    let before = std::fs::read(root.0.join("vault/mail.fkv")).unwrap();
    let record = &vault.history().unwrap()[0];
    let mut state = vault.inspection().unwrap();
    state.expires = 200;
    for (clock, expected) in [
        (None, "Pin: unavailable"),
        (Some(99), "Pin: unavailable"),
        (Some(100), "Pin: matching"),
        (Some(150), "Pin: matching"),
        (Some(200), "Pin: matching"),
        (Some(201), "Pin: unavailable"),
    ] {
        assert_eq!(super::local_peer_pin(&state, record, clock), expected);
    }
    state.started = false;
    assert_eq!(
        super::local_peer_pin(&state, record, Some(150)),
        "Pin: matching"
    );
    let other_key = [0; 32];
    state.peer.as_mut().unwrap().identity = &other_key;
    assert_eq!(
        super::local_peer_pin(&state, record, Some(150)),
        "Pin: different"
    );
    for clock in [None, Some(99), Some(201)] {
        assert_eq!(
            super::local_peer_pin(&state, record, clock),
            "Pin: unavailable"
        );
    }
    state.peer.as_mut().unwrap().revoked = true;
    assert_eq!(
        super::local_peer_pin(&state, record, Some(150)),
        "Pin: unavailable"
    );
    state.peer.as_mut().unwrap().identity = &remote.identity;
    assert_eq!(
        super::local_peer_pin(&state, record, Some(150)),
        "Pin: revoked"
    );
    for clock in [None, Some(99), Some(201)] {
        assert_eq!(
            super::local_peer_pin(&state, record, clock),
            "Pin: unavailable"
        );
    }
    state.history_only = true;
    assert_eq!(
        super::local_peer_pin(&state, record, Some(150)),
        "Pin: unavailable"
    );
    state.peer.as_mut().unwrap().revoked = false;
    assert_eq!(
        super::local_peer_pin(&state, record, Some(150)),
        "Pin: unavailable"
    );
    state.history_only = false;
    state.peer.as_mut().unwrap().address = "other@away.test";
    assert_eq!(
        super::local_peer_pin(&state, record, Some(150)),
        "Pin: unavailable"
    );
    state.peer.as_mut().unwrap().address = "bob@away.test";
    state.peer.as_mut().unwrap().device = 203;
    assert_eq!(
        super::local_peer_pin(&state, record, Some(150)),
        "Pin: unavailable"
    );
    state.peer = None;
    assert_eq!(
        super::local_peer_pin(&state, record, Some(150)),
        "Pin: unavailable"
    );
    assert_eq!(
        std::fs::read(root.0.join("vault/mail.fkv")).unwrap(),
        before
    );
    drop(vault);
    let path = root.0.clone();
    drop(root);
    assert!(!path.exists(), "owned clock fixture teardown");
    println!("owned deterministic pin clock fixture removed");
}

#[test]
fn conversation_pin_follows_selected_identity_and_reader() {
    correspondent_control_child("conversation_selected_pin_helper");
}

#[test]
#[ignore = "owned bounded PTY subprocess for retained reader pin context"]
fn retained_reader_pin_helper() {
    retained_pin_controls(false);
}

#[test]
#[ignore = "owned bounded PTY subprocess for selected conversation pin context"]
fn conversation_selected_pin_helper() {
    retained_pin_controls(true);
}

fn retained_pin_controls(conversation: bool) {
    use super::{LocalTerminal, Screen, inbox::Search, now};
    use faction_client::{
        mail_checkpoint::{CheckpointVault, Wire},
        mail_data::{Data, hex},
        mail_vault::Store,
    };
    use faction_omemo::{Device, sce};
    use std::{
        io::Write,
        os::unix::fs::PermissionsExt,
        time::{Duration, Instant},
    };
    struct Owned(std::path::PathBuf);
    impl Drop for Owned {
        fn drop(&mut self) {
            assert!(self.0.join("OWNED").is_file());
            std::fs::remove_dir_all(&self.0).unwrap();
        }
    }
    let mut random = [0; 16];
    getrandom::fill(&mut random).unwrap();
    let root = Owned(
        std::env::temp_dir()
            .canonicalize()
            .unwrap()
            .join(format!("faction427-428-OWNED-{}", hex(&random))),
    );
    std::fs::create_dir(&root.0).unwrap();
    std::fs::set_permissions(&root.0, std::fs::Permissions::from_mode(0o700)).unwrap();
    std::fs::write(root.0.join("OWNED"), b"synthetic local pin PTY controls\n").unwrap();
    let path = root.0.join("vault");
    let time = now().unwrap();
    let (mut vault, _) = CheckpointVault::create(
        Store::at(&path, true).unwrap(),
        Data::new("alice@home.test".into()).unwrap(),
        b"synthetic pin password",
        101,
        time,
    )
    .unwrap();
    let mut identities = Vec::new();
    let mut failures = Vec::new();
    for generation in 0..2 {
        if generation == 1 {
            vault.discard_pending().unwrap();
            vault.fresh_device(102, time).unwrap();
            if !conversation {
                reader_labels(
                    &mut vault,
                    &root.0,
                    &["Pin: unavailable"; 2],
                    &identities,
                    &mut failures,
                );
            }
        }
        let mut peer = Device::fresh().unwrap();
        let local = vault.bundle().unwrap();
        let remote = peer.bundle().unwrap();
        identities.push(hex(&remote.identity));
        identities.push(hex(&local.identity));
        vault
            .enroll(
                "bob@away.test",
                202,
                &format!("ed25519:{}", hex(&remote.identity)),
                time,
            )
            .unwrap();
        // A cold but in-date current pin is still comparable; no send target is needed.
        if generation == 1 && !conversation {
            assert!(!vault.inspection().unwrap().started);
            reader_labels(
                &mut vault,
                &root.0,
                &["Pin: different"; 2],
                &identities,
                &mut failures,
            );
        }
        peer.trust(&format!("ed25519:{}", hex(&local.identity)))
            .unwrap();
        peer.start(&local).unwrap();
        let plain = sce::encode(
            "bob@away.test",
            "alice@home.test",
            time,
            "received selected",
            "private body λ界",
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
                    to_device: 101 + generation,
                    identity: remote.identity,
                    sent_at: time,
                    key: incoming.key,
                    prekey: incoming.prekey,
                    payload: incoming.payload,
                },
                time,
            )
            .unwrap();
        vault
            .queue(
                [1 + generation as u8; 16],
                "sent selected",
                "sent bounded body",
                time,
                time,
            )
            .unwrap();
        if generation == 0 {
            vault.enable_read_tracking().unwrap();
            if !conversation {
                reader_labels(
                    &mut vault,
                    &root.0,
                    &["Pin: matching"; 2],
                    &identities,
                    &mut failures,
                );
            }
        }
    }
    if conversation {
        for unicode in [false, true] {
            let before = std::fs::read(path.join("mail.fkv")).unwrap();
            let mut list = Inbox::new(Screen::inbox_group_entries(&vault, Some(0)).unwrap());
            list.select_index(3);
            let mut query = Search::default();
            let output = pin_pty(
                &root.0,
                unicode,
                b"fo",
                &[
                    ("Type read to acknowledge locally", 1, b"\r"),
                    ("Enter to return: ", 1, b"\r"),
                    ("[LOCAL CONVERSATION]", 3, b"zo"),
                    ("Enter to return: ", 2, b"\rb"),
                ],
                |screen| screen.conversation(&mut vault, false, None, 0, &mut list, &mut query),
            );
            assert_eq!(
                list.selected().unwrap().index,
                3,
                "canonical Back selection"
            );
            assert_eq!(list.mode(), Filter::All);
            assert!(!query.active());
            assert_eq!(std::fs::read(path.join("mail.fkv")).unwrap(), before);
            let frames = output
                .split("---------------------------------------\r\n")
                .filter(|f| f.starts_with("[LOCAL CONVERSATION]"))
                .collect::<Vec<_>>();
            assert_eq!(frames.len(), 5);
            for (frame, (label, selected)) in frames.iter().zip([
                ("Pin: matching", 4),
                ("Pin: different", 1),
                ("Pin: different", 1),
                ("Pin: matching", 4),
                ("Pin: matching", 4),
            ]) {
                let draw = frame.split("\r\n\r\n").next().unwrap();
                if !draw.lines().next().unwrap().ends_with(label) {
                    failures.push(format!("conversation unicode={unicode} selection={selected}: expected title {label}, got {:?}", draw.lines().next()));
                }
                assert!(draw.lines().count() <= 23);
                assert!(
                    draw.lines()
                        .all(|row| faction_terminal::text::width(row) <= 39)
                );
                assert!(draw.contains("Peer: bob@away.test\r\nD202 / All\r\n"));
                assert!(draw.contains(&format!("selection {selected}/4 [G] Go\r\n")));
                assert!(draw.contains(&format!("> {selected:02} ")));
                assert!(draw.contains("[Up/Down J/K] [N/P] [F/Z] [D/H] Unread\r\n"));
                assert!(draw.contains("[Enter/O] Open  [S] Search\r\n[B] Back"));
            }
            let records = output
                .split("[LOCAL INBOX RECORD]\r\n")
                .skip(1)
                .collect::<Vec<_>>();
            assert_eq!(records.len(), 2);
            for (record, label) in records.iter().zip(["Pin: different", "Pin: matching"]) {
                check_reader_label(record, label, unicode, &mut failures);
            }
            check_private(&output, &identities);
            // A successful filter with zero results has no selected-record label.
            query = Search::parse(b"no matching retained text").unwrap();
            list.search(Screen::inbox_matches(&vault, &query).unwrap());
            let empty = pin_pty(&root.0, unicode, b"b", &[], |screen| {
                screen.conversation(&mut vault, false, None, 0, &mut list, &mut query)
            });
            assert!(empty.contains("[LOCAL CONVERSATION]\r\n"));
            assert!(!empty.contains("Pin:"));
            assert!(empty.contains("No eligible retained records."));
            assert!(empty.contains("D202 / All / Search\r\n"));
            assert!(empty.contains("[O] Open [S] Search [L] Clear search\r\n[B] Back"));
            assert_eq!(list.selected(), None);
            assert_eq!(std::fs::read(path.join("mail.fkv")).unwrap(), before);
        }
    } else {
        reader_labels(
            &mut vault,
            &root.0,
            &[
                "Pin: different",
                "Pin: different",
                "Pin: matching",
                "Pin: matching",
            ],
            &identities,
            &mut failures,
        );
        let backup_path = root.0.join("history-only");
        vault.backup(&backup_path).unwrap();
        let mut backup = CheckpointVault::unlock(
            Store::at(&backup_path, false).unwrap(),
            b"synthetic pin password",
            false,
        )
        .unwrap();
        assert!(backup.inspection().unwrap().history_only);
        reader_labels(
            &mut backup,
            &root.0,
            &["Pin: unavailable"; 4],
            &identities,
            &mut failures,
        );
        vault.revoke().unwrap();
        reader_labels(
            &mut vault,
            &root.0,
            &[
                "Pin: unavailable",
                "Pin: unavailable",
                "Pin: revoked",
                "Pin: revoked",
            ],
            &identities,
            &mut failures,
        );
        vault.discard_pending().unwrap();
        for (local_device, account, device) in
            [(103, "bob@away.test", 203), (104, "other@away.test", 202)]
        {
            vault.fresh_device(local_device, time).unwrap();
            let remote = Device::fresh().unwrap().bundle().unwrap();
            vault
                .enroll(
                    account,
                    device,
                    &format!("ed25519:{}", hex(&remote.identity)),
                    time,
                )
                .unwrap();
            identities.push(hex(&remote.identity));
            reader_labels(
                &mut vault,
                &root.0,
                &["Pin: unavailable"; 4],
                &identities,
                &mut failures,
            );
        }
    }
    drop(vault);
    let owned = root.0.clone();
    drop(root);
    assert!(!owned.exists(), "owned local pin fixture teardown");
    println!("owned local pin fixture removed; classic/Unicode controls completed");
    assert!(failures.is_empty(), "{}", failures.join("\n"));

    fn reader_labels(
        vault: &mut CheckpointVault,
        root: &std::path::Path,
        labels: &[&str],
        identities: &[String],
        failures: &mut Vec<String>,
    ) {
        let before = vault.read_summary().unwrap();
        assert_eq!(vault.history().unwrap().len(), labels.len());
        for unicode in [false, true] {
            for (index, label) in labels.iter().enumerate() {
                let entry = Screen::inbox_entries(vault)
                    .unwrap()
                    .into_iter()
                    .find(|e| e.index == index)
                    .unwrap();
                let files = [
                    root.join("vault/mail.fkv"),
                    root.join("history-only/mail.fkv"),
                ];
                let bytes = files.iter().map(std::fs::read).collect::<Vec<_>>();
                let received = vault.history().unwrap()[index].received_id().is_some();
                let mut script: Vec<(&str, usize, &[u8])> = vec![];
                if received {
                    script.push(("Type read to acknowledge locally", 1, b"\r"));
                }
                script.push(("Enter to return: ", 1, b"\r"));
                let output = pin_pty(root, unicode, b"", &script, |screen| {
                    screen.inbox_record(vault, entry)
                });
                for (file, expected) in files.iter().zip(bytes) {
                    if let Ok(expected) = expected {
                        assert_eq!(std::fs::read(file).unwrap(), expected);
                    }
                }
                check_reader_label(&output, label, unicode, failures);
                assert_eq!(
                    output.contains("Type read to acknowledge locally"),
                    received
                );
                assert!(output.contains(&format!("local retained record {}\r\n", index + 1)));
                assert!(!output.contains("Reply locally"));
                assert!(!output.contains("Acknowledged on this device"));
                check_private(&output, identities);
            }
        }
        assert_eq!(vault.read_summary().unwrap(), before);
    }
    fn check_reader_label(output: &str, label: &str, unicode: bool, failures: &mut Vec<String>) {
        let body = output.find("Body: ").unwrap();
        if !output[..body].contains(&format!("{label}\r\n"))
            || output[..body].matches("Pin:").count() != 1
        {
            failures.push(format!(
                "reader unicode={unicode}: expected {label} once before body, got {:?}",
                &output[..body]
            ));
        }
        // The original interactive prompt is wider; the record header and body fit classic width.
        assert!(
            output[..body]
                .lines()
                .all(|row| faction_terminal::text::width(row) <= 39)
        );
    }
    fn check_private(output: &str, identities: &[String]) {
        assert!(!output.contains("ed25519:"));
        assert!(!output.contains("synthetic pin password"));
        for identity in identities {
            assert!(!output.contains(identity));
        }
    }
    fn pin_pty(
        root: &std::path::Path,
        unicode: bool,
        initial: &[u8],
        script: &[(&str, usize, &[u8])],
        action: impl FnOnce(&mut Screen<'_>) -> std::io::Result<()>,
    ) -> String {
        let (master, slave) = faction_client_pty::open(24, 40).unwrap();
        let mut input = std::fs::File::from(master);
        let saved = rustix::termios::tcgetattr(&slave).unwrap();
        let mut raw = saved.clone();
        raw.make_raw();
        rustix::termios::tcsetattr(&slave, rustix::termios::OptionalActions::Now, &raw).unwrap();
        let capture = root.join("pin-output");
        let mut term = LocalTerminal {
            input: slave.into(),
            output: std::fs::File::create(&capture).unwrap(),
            saved,
        };
        let result = std::thread::scope(|scope| {
            let driver = scope.spawn(|| {
                input.write_all(initial).unwrap();
                let deadline = Instant::now() + Duration::from_secs(10);
                for (needle, count, keys) in script {
                    while std::fs::read_to_string(&capture)
                        .unwrap()
                        .matches(needle)
                        .count()
                        < *count
                    {
                        if Instant::now() >= deadline {
                            input.write_all(&[3]).unwrap();
                            return false;
                        }
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    input.write_all(keys).unwrap();
                }
                true
            });
            let result = action(&mut Screen {
                term: &mut term,
                activity: Instant::now(),
                unicode,
            });
            let completed = driver.join().unwrap();
            assert!(completed, "bounded pin PTY driver cancelled with Ctrl-C");
            result
        });
        drop(term);
        result.unwrap();
        std::fs::read_to_string(capture).unwrap()
    }
}

#[test]
fn correspondent_counts_cover_exact_retained_devices_and_refresh_after_ack() {
    correspondent_control_child("correspondent_counts_control_helper");
}

#[test]
fn correspondent_unread_jumps_cross_pages_without_opening_or_writing() {
    correspondent_control_child("correspondent_jumps_control_helper");
}

fn correspondent_control_child(helper: &str) {
    use std::time::{Duration, Instant};
    let mut child = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--ignored",
            "--exact",
            &format!("checkpoint_ui::conversation_tests::{helper}"),
            "--nocapture",
        ])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        if child.try_wait().unwrap().is_some() {
            break;
        }
        if Instant::now() >= deadline {
            child.kill().unwrap();
            let output = child.wait_with_output().unwrap();
            panic!("bounded correspondent control timed out: {output:?}");
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "correspondent control: {} {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
#[ignore = "owned bounded PTY subprocess for correspondent counts"]
fn correspondent_counts_control_helper() {
    retained_correspondent_controls(CorrespondentControl::Counts);
}

#[test]
#[ignore = "owned bounded PTY subprocess for correspondent unread jumps"]
fn correspondent_jumps_control_helper() {
    retained_correspondent_controls(CorrespondentControl::Jumps);
}

#[test]
fn correspondent_unread_shortcut_opens_exact_group_and_restores_parent() {
    correspondent_control_child("correspondent_unread_shortcut_helper");
}

#[test]
fn correspondent_conversation_shortcut_returns_directly_to_exact_picker() {
    correspondent_control_child("correspondent_conversation_shortcut_helper");
}

#[test]
#[ignore = "owned bounded PTY subprocess for direct unread"]
fn correspondent_unread_shortcut_helper() {
    retained_correspondent_controls(CorrespondentControl::Unread);
}

#[test]
#[ignore = "owned bounded PTY subprocess for direct conversation"]
fn correspondent_conversation_shortcut_helper() {
    retained_correspondent_controls(CorrespondentControl::Conversation);
}

#[derive(Clone, Copy)]
enum CorrespondentControl {
    Counts,
    Jumps,
    Unread,
    Conversation,
}

fn retained_correspondent_controls(control: CorrespondentControl) {
    let jumps = matches!(control, CorrespondentControl::Jumps);
    let shortcut = matches!(
        control,
        CorrespondentControl::Unread | CorrespondentControl::Conversation
    );
    use super::{LocalTerminal, Screen, inbox::Search, now};
    use faction_client::{
        mail_checkpoint::{CheckpointVault, Wire},
        mail_data::{Data, hex},
        mail_vault::Store,
    };
    use faction_omemo::{Device, sce};
    use std::{io::Write, os::unix::fs::PermissionsExt, time::Instant};
    struct Owned(std::path::PathBuf);
    impl Drop for Owned {
        fn drop(&mut self) {
            assert!(self.0.join("OWNED").is_file());
            std::fs::remove_dir_all(&self.0).unwrap();
        }
    }
    let mut id = [0; 16];
    getrandom::fill(&mut id).unwrap();
    let root = Owned(
        std::env::temp_dir()
            .canonicalize()
            .unwrap()
            .join(format!("faction424-425-OWNED-{}", hex(&id))),
    );
    std::fs::create_dir(&root.0).unwrap();
    std::fs::set_permissions(&root.0, std::fs::Permissions::from_mode(0o700)).unwrap();
    std::fs::write(
        root.0.join("OWNED"),
        b"synthetic correspondent PTY controls\n",
    )
    .unwrap();
    let path = root.0.join("vault");
    let timestamp = now().unwrap();
    let (mut vault, _) = CheckpointVault::create(
        Store::at(&path, true).unwrap(),
        Data::new("alice@home.test".into()).unwrap(),
        b"synthetic correspondent password",
        101,
        timestamp,
    )
    .unwrap();
    let mut failures = Vec::new();
    // Empty and disabled pickers must leave D/H inert without opening anything.
    for unicode in [false, true] {
        let output = correspondent_pty(&mut vault, &root.0, unicode, b"cdhDHutUTbb", false, false);
        assert!(output.contains("No retained correspondents."));
        assert!(!output.contains("[LOCAL CORRESPONDENT INBOX]"));
        assert!(!output.contains("[LOCAL CONVERSATION]"));
        assert!(!output.contains("Unread unknown; tracking disabled."));
    }
    for ordinal in 0..9u32 {
        if ordinal != 0 {
            vault.fresh_device(101 + ordinal, timestamp).unwrap();
        }
        let mut peer = Device::fresh().unwrap();
        let local = vault.bundle().unwrap();
        let remote = peer.bundle().unwrap();
        vault
            .enroll(
                "same@away.test",
                2_147_483_600 + ordinal,
                &format!("ed25519:{}", hex(&remote.identity)),
                timestamp,
            )
            .unwrap();
        peer.trust(&format!("ed25519:{}", hex(&local.identity)))
            .unwrap();
        peer.start(&local).unwrap();
        if ordinal == 6 {
            vault.start(&remote, timestamp).unwrap();
        }
        if ordinal != 6 {
            // Group 8 has two unread received records, plus sent ciphertext.
            for n in 0..if ordinal == 8 { 2 } else { 1 } {
                let sent_at = timestamp + 20 - ordinal as u64;
                let plain = sce::encode(
                    "same@away.test",
                    "alice@home.test",
                    sent_at,
                    "fixture subject",
                    &format!("hidden body {ordinal}/{n}"),
                )
                .unwrap();
                let incoming = peer.seal(&plain).unwrap();
                vault
                    .receive(
                        &Wire {
                            namespace: "urn:xmpp:omemo:2".into(),
                            from: "same@away.test".into(),
                            to: "alice@home.test".into(),
                            device: 2_147_483_600 + ordinal,
                            to_device: 101 + ordinal,
                            identity: remote.identity,
                            sent_at,
                            key: incoming.key,
                            prekey: incoming.prekey,
                            payload: incoming.payload,
                        },
                        timestamp,
                    )
                    .unwrap();
            }
        }
        if ordinal == 6 || ordinal == 8 {
            vault
                .queue(
                    [ordinal as u8 + 1; 16],
                    "sent fixture",
                    "hidden sent body",
                    timestamp,
                    timestamp,
                )
                .unwrap();
            if ordinal == 6 {
                vault.discard_pending().unwrap();
            }
        }
    }
    for tracked in [false, true] {
        if tracked {
            vault.enable_read_tracking().unwrap();
            for index in 0..vault.history().unwrap().len() {
                let record = &vault.history().unwrap()[index];
                let ordinal = record.device - 2_147_483_600;
                if ![0, 2, 5, 8].contains(&ordinal)
                    && let Some(identity) = record.received_id()
                {
                    vault.mark_read(index, identity).unwrap();
                }
            }
        }
        for unicode in [false, true] {
            let canonical = std::fs::read(path.join("mail.fkv")).unwrap();
            if shortcut {
                let conversation = matches!(control, CorrespondentControl::Conversation);
                let cases: &[(&[u8], u32, &str)] = if conversation {
                    &[
                        (b"cntbbb", 2, "Page 2/2; selection 7/9"),
                        (b"ctfbbb", 8, "Page 1/2; selection 1/9"),
                    ]
                } else {
                    &[
                        (b"cnubbb", 2, "Page 2/2; selection 7/9"),
                        (b"cnjubbb", 1, "Page 2/2; selection 8/9"),
                    ]
                };
                for &(keys, ordinal, picker_page) in cases {
                    let output =
                        correspondent_pty(&mut vault, &root.0, unicode, keys, tracked, true);
                    assert_eq!(std::fs::read(path.join("mail.fkv")).unwrap(), canonical);
                    assert!(!output.contains("[LOCAL INBOX RECORD]"));
                    let title = if conversation {
                        "[LOCAL CONVERSATION]"
                    } else {
                        "[LOCAL CORRESPONDENT INBOX]"
                    };
                    if !conversation && !tracked {
                        if output.contains(title)
                            || !output.contains("Unread unknown; tracking disabled.")
                        {
                            failures.push(format!(
                                "U disabled must stay at picker unicode={unicode}: {output:?}"
                            ));
                        }
                    } else if let Some(child) = output.split(title).nth(1) {
                        let child = child
                            .split("---------------------------------------\r\n")
                            .next()
                            .unwrap();
                        let device = 2_147_483_600 + ordinal;
                        assert!(child.contains("same@away.test"));
                        assert!(
                            !child.contains("Local search active.") && !child.contains(" / Search"),
                            "fresh child query: {child:?}"
                        );
                        if conversation {
                            assert!(child.contains(&format!("D{device} / All")));
                            if ordinal == 2 {
                                assert!(child.contains("Page 1/1; selection 1/1"));
                                assert!(child.contains("hidden body 2/0"));
                                assert!(!child.contains("hidden body 8/"));
                            } else {
                                assert!(child.contains("Page 2/2; selection 3/3"));
                            }
                            assert!(child.starts_with(if ordinal == 8 {
                                " Pin: matching"
                            } else {
                                " Pin: unavailable"
                            }));
                            assert!(
                                !output.contains("[LOCAL CORRESPONDENT INBOX]"),
                                "T must return directly to picker"
                            );
                            if ordinal == 8 {
                                let first = output.find("hidden body 8/0").unwrap();
                                let second = output.find("hidden body 8/1").unwrap();
                                assert!(first < second, "local append preview order");
                            }
                        } else {
                            assert!(child.contains(&format!("Device: {device}")));
                            assert!(child.contains("Unread received; newest first"));
                            if ordinal == 1 {
                                assert!(child.contains("No unread received records."));
                                assert!(child.contains("Page 0/0; selection 0/0"));
                            } else {
                                assert!(child.contains("Page 1/1; selection 1/1"));
                                assert!(child.contains("UNREAD"));
                            }
                        }
                    } else {
                        failures.push(format!("shortcut missing {title} unicode={unicode} tracked={tracked} ordinal={ordinal}"));
                    }
                    let picker_frames = output
                        .split("[LOCAL CORRESPONDENTS]")
                        .skip(1)
                        .collect::<Vec<_>>();
                    let returned = picker_frames.last().unwrap();
                    assert!(
                        returned.contains(picker_page),
                        "picker return page: {returned:?}"
                    );
                    assert!(returned.lines().any(|line| line.starts_with("> ")
                        && line.contains(&format!("D{} ", 2_147_483_600 + ordinal))));
                    for frame in picker_frames {
                        let frame = frame
                            .split("---------------------------------------\r\n")
                            .next()
                            .unwrap();
                        assert!(frame.lines().count() <= 23);
                        assert!(
                            frame
                                .lines()
                                .all(|row| faction_terminal::text::width(row) <= 39)
                        );
                        assert!(frame.trim_end().ends_with("[B] Back"));
                        assert!(frame.contains("[U] Unread inbox  [T] Conversation"));
                    }
                }
                // Enter/O remains an ordinary fresh All grouped inbox.
                let output =
                    correspondent_pty(&mut vault, &root.0, unicode, b"cnobbb", tracked, true);
                let child = output.split("[LOCAL CORRESPONDENT INBOX]").nth(1).unwrap();
                assert!(child.contains("Device: 2147483602\r\nAll retained; newest first"));
                assert_eq!(std::fs::read(path.join("mail.fkv")).unwrap(), canonical);
                continue;
            }
            let keys: &[u8] = if jumps { b"cddddhhhhnpobb b" } else { b"cnpbb" };
            let output = correspondent_pty(&mut vault, &root.0, unicode, keys, tracked, false);
            assert_eq!(std::fs::read(path.join("mail.fkv")).unwrap(), canonical);
            assert!(!output.contains("[LOCAL INBOX RECORD]"));
            assert!(!output.contains("hidden body"));
            let frames = output
                .split("---------------------------------------\r\n")
                .filter(|f| f.starts_with("[LOCAL CORRESPONDENTS]"))
                .collect::<Vec<_>>();
            for frame in &frames {
                assert!(frame.lines().count() <= 23);
                assert!(
                    frame
                        .lines()
                        .all(|row| faction_terminal::text::width(row) <= 39)
                );
                assert!(frame.trim_end().ends_with("[B] Back"));
                assert!(
                    frame
                        .lines()
                        .filter(|line| line.contains(" D21474836"))
                        .count()
                        <= 6
                );
            }
            if jumps {
                let expected: &[usize] = if tracked {
                    &[1, 4, 7, 9, 9, 7, 4, 1, 1, 7, 1, 1]
                } else {
                    &[1, 1, 1, 1, 1, 1, 1, 1, 1, 7, 1, 1]
                };
                let selected = frames
                    .iter()
                    .map(|frame| {
                        frame.lines().find(|line| line.starts_with("> ")).unwrap()[2..4]
                            .parse::<usize>()
                            .unwrap()
                    })
                    .collect::<Vec<_>>();
                if selected != expected {
                    failures.push(format!("D/H unicode={unicode} tracked={tracked}: {selected:?}, expected {expected:?}"));
                }
                if !frames.iter().all(|f| f.contains("[D/H] Unread")) {
                    failures.push(format!(
                        "D/H caption absent unicode={unicode} tracked={tracked}"
                    ));
                }
                assert_eq!(output.matches("[LOCAL CORRESPONDENT INBOX]").count(), 1);
            } else {
                for frame in &frames {
                    for ordinal in 0..9u32 {
                        let prefix = format!("D{} ", 2_147_483_600 + ordinal);
                        if let Some(row) = frame.lines().find(|line| line.contains(&prefix)) {
                            let count = if !tracked {
                                "?"
                            } else if ordinal == 8 {
                                "2"
                            } else if [0, 2, 5].contains(&ordinal) {
                                "1"
                            } else {
                                "0"
                            };
                            if !row.contains(&format!("U:{count} ")) {
                                failures.push(format!("count unicode={unicode} tracked={tracked}: {row:?}, expected U:{count}"));
                            }
                        }
                    }
                    if !frame.contains("U: unread here; ?: tracking disabled") {
                        failures.push(format!(
                            "unread legend absent unicode={unicode} tracked={tracked}"
                        ));
                    }
                }
            }
        }
    }
    // A deliberate full-reader acknowledgement refreshes the exact group on return.
    // Each terminal mode acknowledges its own positive group.
    if !shortcut {
        for (unicode, steps, number, ordinal) in [(false, 3, 4, 5), (true, 6, 7, 2)] {
            let mut keys = vec![b'c'];
            keys.extend(std::iter::repeat_n(b'j', steps));
            keys.extend_from_slice(b"oo");
            let output = correspondent_pty(&mut vault, &root.0, unicode, &keys, true, false);
            let after = output
                .split("Acknowledged on this device only")
                .nth(1)
                .unwrap();
            let frame = after.split("[LOCAL CORRESPONDENTS]").nth(1).unwrap();
            let row = frame.lines().find(|line| line.starts_with("> ")).unwrap();
            let selected = after
                .split("[LOCAL CORRESPONDENTS]")
                .skip(1)
                .map(|frame| {
                    frame.lines().find(|line| line.starts_with("> ")).unwrap()[2..4]
                        .parse::<usize>()
                        .unwrap()
                })
                .collect::<Vec<_>>();
            let expected = if unicode {
                vec![7, 1, 9]
            } else {
                vec![4, 1, 7]
            };
            if selected != expected {
                failures.push(format!(
                    "refreshed D/H unicode={unicode}: {selected:?}, expected {expected:?}"
                ));
            }
            if !row.starts_with(&format!("> {number:02} D{} U:0 ", 2_147_483_600 + ordinal)) {
                failures.push(format!("Ack refresh lost exact group/count: {row:?}"));
            }
        }
    }
    drop(vault);
    let owned = root.0.clone();
    drop(root);
    assert!(!owned.exists(), "owned correspondent fixture teardown");
    println!("owned correspondent fixture removed; classic/Unicode controls completed");
    assert!(failures.is_empty(), "{}", failures.join("\n"));

    fn correspondent_pty(
        vault: &mut CheckpointVault,
        root: &std::path::Path,
        unicode: bool,
        keys: &[u8],
        tracked: bool,
        parent_matching: bool,
    ) -> String {
        use std::time::Duration;
        let mut list = Inbox::new(Screen::inbox_group_entries(vault, None).unwrap());
        if tracked {
            assert!(list.filter(Filter::Unread));
        }
        let query_text: &[u8] = if parent_matching {
            b"fixture subject"
        } else {
            b"parent query has no matching records"
        };
        let mut query = Search::parse(query_text).unwrap();
        list.search(Screen::inbox_matches(vault, &query).unwrap());
        if parent_matching {
            list.select_index(2);
        }
        let initial = list.selected();
        let (master, slave) = faction_client_pty::open(24, 40).unwrap();
        let mut input = std::fs::File::from(master);
        let saved = rustix::termios::tcgetattr(&slave).unwrap();
        let mut raw = saved.clone();
        raw.make_raw();
        rustix::termios::tcsetattr(&slave, rustix::termios::OptionalActions::Now, &raw).unwrap();
        let capture = root.join("correspondent-output");
        let mut term = LocalTerminal {
            input: slave.into(),
            output: std::fs::File::create(&capture).unwrap(),
            saved,
        };
        let ack = keys.ends_with(b"oo");
        std::thread::scope(|scope| {
            let driver = scope.spawn(|| {
                input.write_all(keys).unwrap();
                if ack {
                    let deadline = Instant::now() + Duration::from_secs(10);
                    while !std::fs::read_to_string(&capture)
                        .unwrap()
                        .contains("Type read to acknowledge locally")
                    {
                        if Instant::now() >= deadline {
                            input.write_all(&[3]).unwrap();
                            return;
                        }
                        std::thread::sleep(Duration::from_millis(10));
                    }
                    input.write_all(b"read\r\rbhdbb").unwrap();
                }
            });
            Screen {
                term: &mut term,
                activity: Instant::now(),
                unicode,
            }
            .inbox_view(vault, false, None, None, &mut list, &mut query)
            .unwrap();
            driver.join().unwrap();
        });
        drop(term);
        assert_eq!(list.selected(), initial, "canonical parent selection");
        assert_eq!(
            list.mode(),
            if tracked { Filter::Unread } else { Filter::All }
        );
        assert!(query.matches("", "", std::str::from_utf8(query_text).unwrap()));
        let output = std::fs::read_to_string(capture).unwrap();
        assert!(!output.contains("parent query has no matching records"));
        assert!(
            output
                .rsplit("[LOCAL INBOX]")
                .next()
                .unwrap()
                .contains("Local search active.")
        );
        if let Some(sink) = std::env::var_os("FACTION430_CAPTURE_DIR") {
            let sink = std::path::PathBuf::from(sink);
            std::fs::write(
                sink.join(format!(
                    "unicode-{unicode}-tracked-{tracked}-{}.txt",
                    hex(keys)
                )),
                &output,
            )
            .unwrap();
        }
        output
    }
}
#[test]
fn conversation_empty_one_and_full_retention_clamp_without_wrapping() {
    let mut empty = Conversation::new(&Inbox::new(vec![]));
    empty.up();
    empty.down();
    empty.next();
    empty.previous();
    assert_eq!(empty.selected(), None);
    assert_eq!(empty.page(), (0, 0));
    assert!(empty.visible().is_empty());
    let mut one = Conversation::new(&Inbox::new(entries(1)));
    one.up();
    one.down();
    one.next();
    one.previous();
    assert_eq!(one.selected().unwrap().index, 0);
    let mut full = Conversation::new(&Inbox::new(entries(64)));
    assert_eq!(full.selected().unwrap().index, 63);
    assert_eq!(full.page(), (32, 32));
    assert_eq!(indices(&full), [62, 63]);
    for _ in 0..80 {
        full.up();
        full.previous();
    }
    assert_eq!(full.selected().unwrap().index, 0);
    assert_eq!(full.page(), (1, 32));
    full.down();
    assert_eq!(full.selected().unwrap().index, 1);
    full.next();
    assert_eq!(indices(&full), [2, 3]);
    full.previous();
    assert_eq!(full.selected().unwrap().index, 0);
    for _ in 0..80 {
        full.next();
        full.down();
    }
    assert_eq!(full.selected().unwrap().index, 63);
    assert_eq!(full.position(), 63);
    assert_eq!(full.len(), 64);
}
#[test]
fn conversation_intersects_exact_group_filter_and_search_preserving_original_indices() {
    let peers = [("bob", 1), ("bob", 2), ("carol", 1), ("bob", 1), ("bob", 1)];
    let mut records = entries(5);
    records[4].status = Status::Pending;
    let mut inbox = Inbox::new(within_group(records.clone(), &peers, 0));
    inbox.search(Some(vec![1, 2, 3, 4]));
    let mut model = Conversation::new(&inbox);
    assert_eq!(indices(&model), [3, 4]);
    assert_eq!(model.selected().unwrap().index, 4);
    assert!(inbox.filter(Filter::Unread));
    model.refresh(&inbox);
    assert_eq!(indices(&model), [3]);
    records[3].status = Status::Read;
    inbox.refresh_matching(
        within_group(records.clone(), &peers, 0),
        Some(vec![1, 2, 3, 4]),
    );
    model.refresh(&inbox);
    assert_eq!(model.selected(), None);
    assert!(inbox.filter(Filter::All));
    model.refresh(&inbox);
    assert_eq!(indices(&model), [3, 4]);
    inbox.search(Some(vec![]));
    model.refresh(&inbox);
    assert_eq!(model.selected(), None);
    assert!(model.visible().is_empty());
    records[0].status = Status::Unknown;
    inbox.refresh_matching(within_group(records, &peers, 0), Some(vec![]));
    assert!(!inbox.filter(Filter::Unread));
}
#[test]
fn conversation_refresh_keeps_selection_then_clamps_with_no_timestamp_authority() {
    let mut inbox = Inbox::new(entries(5));
    let mut model = Conversation::new(&inbox);
    model.up();
    model.up();
    assert_eq!(model.selected().unwrap().index, 2);
    inbox.refresh(entries(6));
    model.refresh(&inbox);
    assert_eq!(model.selected().unwrap().index, 2);
    inbox.search(Some(vec![0, 1, 3, 5]));
    model.refresh(&inbox);
    assert_eq!(model.selected().unwrap().index, 3);
    model.previous();
    assert_eq!(indices(&model), [0, 1]);
}
fn preview(body: &str, unicode: bool) -> zeroize::Zeroizing<String> {
    render(
        Preview {
            entry: Entry {
                index: 63,
                status: Status::Unread,
            },
            received: true,
            sent_at: u64::MAX,
            subject: "synthetic subject",
            body,
            attachment: true,
            selected: true,
        },
        unicode,
    )
}
#[test]
fn conversation_renderer_discloses_original_index_direction_status_utc_and_attachment() {
    let output = preview("body", false);
    assert!(output.starts_with("> 64 RECEIVED UNREAD @\r\n"));
    assert!(output.contains("UTC 18446744073709551615\r\n"));
    assert!(output.contains("Subject: synthetic subject\r\n"));
    assert!(output.contains("[O] Full record\r\n"));
    let sent = render(
        Preview {
            entry: Entry {
                index: 0,
                status: Status::Pending,
            },
            received: false,
            sent_at: 0,
            subject: "sent",
            body: "outbound",
            attachment: false,
            selected: false,
        },
        false,
    );
    assert!(sent.starts_with("  01 SENT PENDING\r\n"));
    assert!(!sent.contains('@'));
}
#[test]
fn conversation_renderer_three_rows_exact_boundary_and_explicit_continuation() {
    for unicode in [false, true] {
        for len in [0, 1, 37, 38, 110, 111, 112, 4096] {
            let output = preview(&"x".repeat(len), unicode);
            let rows = output
                .lines()
                .filter(|s| s.starts_with("| "))
                .collect::<Vec<_>>();
            assert_eq!(rows.len(), 3);
            assert_eq!(
                rows.iter().map(|s| s[2..].len()).sum::<usize>(),
                len.min(111)
            );
            assert_eq!(
                output.contains("Body continues; O opens full record."),
                len > 111
            );
            assert_eq!(output.lines().count(), 7);
            assert!(output.len() <= 1024);
        }
    }
}
#[test]
fn conversation_renderer_inert_scalars_and_cell_bounds_in_both_modes() {
    let hostile = "λ界e\u{301}\n\r\x1b]52;c;x\x07\u{85}\u{202e}\u{2066}\u{200d}".repeat(30);
    for unicode in [false, true] {
        let output = render(
            Preview {
                entry: Entry {
                    index: 0,
                    status: Status::Unknown,
                },
                received: true,
                sent_at: 8,
                subject: &hostile,
                body: &hostile,
                attachment: false,
                selected: false,
            },
            unicode,
        );
        for row in output.lines() {
            assert!(
                faction_terminal::text::width(row) <= 39,
                "row too wide: {row:?}"
            );
            assert!(row.chars().all(|c| !c.is_control()));
            assert!(!row.contains(['\u{202e}', '\u{2066}', '\u{200d}', '\u{301}']));
            if !unicode {
                assert!(row.is_ascii());
            }
        }
        assert!(output.contains("Body continues; O opens full record."));
        assert!(output.len() <= 1024);
    }
}

#[test]
fn conversation_actual_entry_reader_refresh_and_lock_boundaries() {
    let child = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--ignored",
            "--exact",
            "checkpoint_ui::conversation_tests::conversation_actual_interface_helper",
            "--nocapture",
        ])
        .output()
        .unwrap();
    assert!(
        child.status.success(),
        "conversation interface: {} {}",
        String::from_utf8_lossy(&child.stdout),
        String::from_utf8_lossy(&child.stderr)
    );
}
#[test]
#[ignore = "owned subprocess helper for actual conversation controls"]
fn conversation_actual_interface_helper() {
    use super::{IDLE, LocalTerminal, Screen, now};
    use faction_client::{
        mail_checkpoint::{CheckpointVault, Wire},
        mail_data::{Data, hex},
        mail_vault::Store,
    };
    use faction_omemo::{Device, sce};
    use std::{
        io::{self, Write},
        os::unix::fs::PermissionsExt,
        time::{Duration, Instant},
    };
    struct Owned(std::path::PathBuf);
    impl Drop for Owned {
        fn drop(&mut self) {
            assert!(self.0.join("OWNED").is_file());
            std::fs::remove_dir_all(&self.0).unwrap();
        }
    }
    let mut random = [0; 16];
    getrandom::fill(&mut random).unwrap();
    let root = Owned(
        std::env::temp_dir()
            .canonicalize()
            .unwrap()
            .join(format!("faction339-ui-OWNED-{}", hex(&random))),
    );
    std::fs::create_dir(&root.0).unwrap();
    std::fs::set_permissions(&root.0, std::fs::Permissions::from_mode(0o700)).unwrap();
    std::fs::write(root.0.join("OWNED"), b"synthetic issue339 controls\n").unwrap();
    let path = root.0.join("vault");
    let timestamp = now().unwrap();
    let (mut vault, _) = CheckpointVault::create(
        Store::at(&path, true).unwrap(),
        Data::new("alice@home.test".into()).unwrap(),
        b"synthetic conversation password",
        101,
        timestamp,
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
            timestamp,
        )
        .unwrap();
    peer.trust(&format!("ed25519:{}", hex(&local.identity)))
        .unwrap();
    peer.start(&local).unwrap();
    // Hostile sender time is shown but never used to rearrange canonical records.
    let plain = sce::encode(
        "bob@away.test",
        "alice@home.test",
        timestamp + 3600,
        "received selected",
        "private body λ界\n\u{202e}",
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
                sent_at: timestamp + 3600,
                key: incoming.key,
                prekey: incoming.prekey,
                payload: incoming.payload,
            },
            timestamp,
        )
        .unwrap();
    vault
        .queue(
            [1; 16],
            "sent selected",
            "sent bounded body",
            timestamp,
            timestamp,
        )
        .unwrap();
    let before = std::fs::read(path.join("mail.fkv")).unwrap();
    for unicode in [false, true] {
        for online in [false, true] {
            let (master, slave) = faction_client_pty::open(24, 40).unwrap();
            let mut input = std::fs::File::from(master);
            let saved = rustix::termios::tcgetattr(&slave).unwrap();
            let mut raw = saved.clone();
            raw.make_raw();
            rustix::termios::tcsetattr(&slave, rustix::termios::OptionalActions::Now, &raw)
                .unwrap();
            let capture = root.0.join("output");
            let mut term = LocalTerminal {
                input: slave.into(),
                output: std::fs::File::create(&capture).unwrap(),
                saved,
            };
            // Global T is inert; C/O/T enters the exact group, then O opens sent index 1.
            input.write_all(b"tcoto\rbbbb").unwrap();
            Screen {
                term: &mut term,
                activity: Instant::now(),
                unicode,
            }
            .inbox_mode(&mut vault, online)
            .unwrap();
            drop(term);
            let output = std::fs::read_to_string(&capture).unwrap();
            assert_eq!(output.matches("[LOCAL CONVERSATION]").count(), 2);
            assert_eq!(output.matches("[LOCAL INBOX RECORD]").count(), 1);
            assert!(output.contains("PENDING / local retained record 2"));
            assert!(!output.contains("Reply locally"));
            assert!(!output.contains("Type read"));
            assert!(
                output.contains("UNKNOWN"),
                "disabled tracking remains unknown"
            );
            for frame in output
                .split("---------------------------------------\r\n")
                .filter(|frame| frame.starts_with("[LOCAL CONVERSATION]"))
            {
                assert!(frame.lines().count() <= 23);
                assert!(
                    frame
                        .lines()
                        .all(|row| faction_terminal::text::width(row) <= 39)
                );
                assert!(frame.contains(&format!("UTC {}\r\n", timestamp + 3600)));
                assert!(frame.find("01 RECEIVED").unwrap() < frame.find("02 SENT").unwrap());
            }
            assert_eq!(std::fs::read(path.join("mail.fkv")).unwrap(), before);
        }
    }
    // Populate a second preview page without changing the producer. Movement
    // controls must open the canonical record selected after page transitions.
    for operation in [2, 3] {
        vault
            .queue(
                [operation; 16],
                "movement selected",
                "movement body",
                timestamp,
                timestamp,
            )
            .unwrap();
    }
    let movement_before = std::fs::read(path.join("mail.fkv")).unwrap();
    for unicode in [false, true] {
        for online in [false, true] {
            let (master, slave) = faction_client_pty::open(24, 40).unwrap();
            let mut input = std::fs::File::from(master);
            let saved = rustix::termios::tcgetattr(&slave).unwrap();
            let mut raw = saved.clone();
            raw.make_raw();
            rustix::termios::tcsetattr(&slave, rustix::termios::OptionalActions::Now, &raw)
                .unwrap();
            let capture = root.0.join("movement-output");
            let mut term = LocalTerminal {
                input: slave.into(),
                output: std::fs::File::create(&capture).unwrap(),
                saved,
            };
            input.write_all(b"cotk\x1b[Aj\x1b[Bpno\rbbbb").unwrap();
            Screen {
                term: &mut term,
                activity: Instant::now(),
                unicode,
            }
            .inbox_mode(&mut vault, online)
            .unwrap();
            drop(term);
            let output = std::fs::read_to_string(&capture).unwrap();
            let frames = output
                .split("---------------------------------------\r\n")
                .filter(|frame| frame.starts_with("[LOCAL CONVERSATION]"))
                .collect::<Vec<_>>();
            assert_eq!(frames.len(), 8);
            for (frame, selected) in frames.iter().zip([4, 3, 2, 3, 4, 1, 3, 3]) {
                assert!(frame.contains(&format!("selection {selected}/4 [G] Go\r\n")));
                assert!(frame.contains(&format!("> {selected:02} ")));
                assert!(frame.lines().count() <= 23);
                assert!(
                    frame
                        .lines()
                        .all(|row| faction_terminal::text::width(row) <= 39)
                );
            }
            assert!(output.contains("PENDING / local retained record 3\r\n"));
            let restored_group = output.rsplit("[LOCAL CORRESPONDENT INBOX]").next().unwrap();
            assert!(
                restored_group.contains("> 03 PENDING"),
                "Back must restore the selected canonical record to its parent"
            );
            assert_eq!(
                std::fs::read(path.join("mail.fkv")).unwrap(),
                movement_before
            );
        }
    }
    vault.enable_read_tracking().unwrap();
    #[cfg(feature = "network-mail")]
    for unicode in [false, true] {
        for queue in [false, true] {
            let (master, slave) = faction_client_pty::open(24, 40).unwrap();
            let mut input = std::fs::File::from(master);
            let saved = rustix::termios::tcgetattr(&slave).unwrap();
            let mut raw = saved.clone();
            raw.make_raw();
            rustix::termios::tcsetattr(&slave, rustix::termios::OptionalActions::Now, &raw)
                .unwrap();
            let capture = root.0.join("online-reply-output");
            let mut term = LocalTerminal {
                input: slave.into(),
                output: std::fs::File::create(&capture).unwrap(),
                saved,
            };
            let mut query = super::inbox::Search::parse(b"received selected").unwrap();
            let mut list = Inbox::new(Screen::inbox_group_entries(&vault, Some(0)).unwrap());
            list.search(Screen::inbox_matches(&vault, &query).unwrap());
            list.select_index(0);
            let canonical = std::fs::read(path.join("mail.fkv")).unwrap();
            let history_len = vault.history().unwrap().len();
            let matching_len = list.len();
            let pending = vault
                .inspect_outbox()
                .unwrap()
                .iter()
                .map(|entry| entry.operation)
                .collect::<Vec<_>>();
            let received = vault.history().unwrap()[0].received_id().unwrap();
            let driver_capture = capture.clone();
            std::thread::scope(|scope| {
                let driver = scope.spawn(move || {
                    let wait = |needle: &str| {
                        let deadline = Instant::now() + Duration::from_secs(15);
                        loop {
                            let output = std::fs::read_to_string(&driver_capture).unwrap();
                            if output.contains(needle) {
                                break;
                            }
                            assert!(
                                Instant::now() < deadline,
                                "online reply route did not reach {needle}"
                            );
                            std::thread::sleep(Duration::from_millis(10));
                        }
                    };
                    input.write_all(b"o").unwrap();
                    wait("Type read to acknowledge locally");
                    input.write_all(b"\rr").unwrap();
                    wait("Subject (Enter keeps suggestion;");
                    input.write_all(b"received selected reply\r").unwrap();
                    wait("Body (1024 UTF-8 bytes, one line): ");
                    input.write_all(b"private queued reply\r").unwrap();
                    wait("Type queue to persist encrypted ciphertext: ");
                    input
                        .write_all(if queue { b"queue\r" } else { b"\r" })
                        .unwrap();
                    let deadline = Instant::now() + Duration::from_secs(15);
                    loop {
                        let output = std::fs::read_to_string(&driver_capture).unwrap();
                        let frame = output.rsplit("[LOCAL CONVERSATION]").next().unwrap();
                        if output.matches("[LOCAL CONVERSATION]").count() == 2
                            && frame.contains("[B] Back")
                        {
                            break;
                        }
                        assert!(
                            Instant::now() < deadline,
                            "reply did not refresh conversation"
                        );
                        std::thread::sleep(Duration::from_millis(10));
                    }
                    input.write_all(b"b").unwrap();
                    input
                });
                Screen {
                    term: &mut term,
                    activity: Instant::now(),
                    unicode,
                }
                .conversation(&mut vault, true, None, 0, &mut list, &mut query)
                .unwrap();
                let _input = driver.join().unwrap();
            });
            drop(term);
            let output = std::fs::read_to_string(&capture).unwrap();
            assert!(output.contains("UNREAD / local retained record 1"));
            assert!(output.contains("[R] Reply locally"));
            assert!(output.contains("CURRENT recipient: bob@away.test"));
            assert!(output.contains(&format!(
                "CURRENT device: 202 / ed25519:{}",
                hex(&remote.identity)
            )));
            assert_eq!(list.mode(), Filter::All);
            assert_eq!(list.selected().unwrap().index, 0);
            assert_eq!(list.len(), matching_len + usize::from(queue));
            assert_eq!(vault.received_read(0, received).unwrap(), Some(false));
            let after_pending = vault
                .inspect_outbox()
                .unwrap()
                .iter()
                .map(|entry| entry.operation)
                .collect::<Vec<_>>();
            assert_eq!(&after_pending[..pending.len()], pending.as_slice());
            assert_eq!(after_pending.len(), pending.len() + usize::from(queue));
            assert_eq!(
                vault.history().unwrap().len(),
                history_len + usize::from(queue)
            );
            if queue {
                assert!(output.contains("Queued durably; no delivery or read receipt."));
                let last = vault.history().unwrap().last().unwrap();
                assert_eq!(last.address, "bob@away.test");
                assert_eq!(last.device, 202);
                assert_eq!(last.subject.as_str(), "received selected reply");
                assert_eq!(last.body.as_str(), "private queued reply");
            } else {
                assert!(output.contains("Reply cancelled; no ciphertext queued."));
                assert_eq!(std::fs::read(path.join("mail.fkv")).unwrap(), canonical);
            }
        }
    }
    // Enter a filtered conversation and acknowledge only through its full reader.
    for online in [false, true] {
        let (master, slave) = faction_client_pty::open(24, 40).unwrap();
        let mut input = std::fs::File::from(master);
        let saved = rustix::termios::tcgetattr(&slave).unwrap();
        let mut raw = saved.clone();
        raw.make_raw();
        rustix::termios::tcsetattr(&slave, rustix::termios::OptionalActions::Now, &raw).unwrap();
        let capture = root.0.join("ack-output");
        let mut term = LocalTerminal {
            input: slave.into(),
            output: std::fs::File::create(&capture).unwrap(),
            saved,
        };
        let mut query = super::inbox::Search::parse(b"received selected").unwrap();
        let mut list = Inbox::new(Screen::inbox_group_entries(&vault, Some(0)).unwrap());
        assert!(list.filter(Filter::Unread));
        list.search(Screen::inbox_matches(&vault, &query).unwrap());
        let before_summary = vault.read_summary().unwrap();
        let before_pending = vault.inspect_outbox().unwrap().len();
        if online {
            // It is already read from the offline case, so this empty view cannot
            // escape its current Unread/query scope or offer online Reply.
            input.write_all(b"onpjkb").unwrap();
            Screen {
                term: &mut term,
                activity: Instant::now(),
                unicode: true,
            }
            .conversation(&mut vault, online, None, 0, &mut list, &mut query)
            .unwrap();
            drop(term);
            let output = std::fs::read_to_string(&capture).unwrap();
            assert!(output.contains("No eligible retained records."));
            assert!(!output.contains("Reply locally"));
        } else {
            let driver_capture = capture.clone();
            std::thread::scope(|scope| {
                let driver = scope.spawn(move || {
                    input.write_all(b"o").unwrap();
                    let deadline = Instant::now() + Duration::from_secs(15);
                    loop {
                        let output = std::fs::read_to_string(&driver_capture).unwrap();
                        if output.contains("Type read to acknowledge locally") {
                            break;
                        }
                        assert!(
                            Instant::now() < deadline,
                            "full reader did not reach explicit acknowledgement"
                        );
                        std::thread::sleep(Duration::from_millis(10));
                    }
                    input.write_all(b"read\r\rb").unwrap();
                    // Keep the master alive while Screen consumes queued input.
                    input
                });
                Screen {
                    term: &mut term,
                    activity: Instant::now(),
                    unicode: false,
                }
                .conversation(&mut vault, false, None, 0, &mut list, &mut query)
                .unwrap();
                let _input = driver.join().unwrap();
            });
            drop(term);
            let output = std::fs::read_to_string(&capture).unwrap();
            assert!(output.contains("UNREAD / local retained record 1"));
            let (before_ack, after_ack) = output
                .split_once("Acknowledged on this device only")
                .unwrap();
            assert!(before_ack.contains("[U/A/Y] Unread/All/Sent Unread: 1\r\n"));
            assert!(after_ack.contains("[U/A/Y] Unread/All/Sent Unread: 0\r\n"));
            assert!(output.contains("No eligible retained records."));
            assert_eq!(before_summary.unread, Some(1));
        }
        assert_eq!(vault.read_summary().unwrap().unread, Some(0));
        assert_eq!(vault.inspect_outbox().unwrap().len(), before_pending);
        assert!(list.selected().is_none());
    }
    let canonical = std::fs::read(path.join("mail.fkv")).unwrap();
    // Cancellation, timeout, output error and EOF propagate without any write.
    for (byte, expired, fail_output) in [
        (Some(3), false, false),
        (Some(4), false, false),
        (None, true, false),
        (None, false, true),
        (None, false, false),
    ] {
        let (master, slave) = faction_client_pty::open(24, 40).unwrap();
        let observer = slave.try_clone().unwrap();
        let saved = rustix::termios::tcgetattr(&slave).unwrap();
        let mut raw = saved.clone();
        raw.make_raw();
        rustix::termios::tcsetattr(&slave, rustix::termios::OptionalActions::Now, &raw).unwrap();
        let mut input = std::fs::File::from(master);
        if let Some(b) = byte {
            input.write_all(&[b]).unwrap();
        }
        let mut term = LocalTerminal {
            input: slave.into(),
            output: if fail_output {
                std::fs::File::open("/dev/null").unwrap()
            } else {
                std::fs::OpenOptions::new()
                    .write(true)
                    .open("/dev/null")
                    .unwrap()
            },
            saved: saved.clone(),
        };
        let old_input = if byte.is_none() && !expired && !fail_output {
            std::fs::write(root.0.join("eof"), []).unwrap();
            Some(std::mem::replace(
                &mut term.input,
                std::fs::File::open(root.0.join("eof")).unwrap(),
            ))
        } else {
            None
        };
        let mut list = Inbox::new(Screen::inbox_group_entries(&vault, Some(0)).unwrap());
        let error = Screen {
            term: &mut term,
            activity: if expired {
                Instant::now() - IDLE
            } else {
                Instant::now()
            },
            unicode: false,
        }
        .conversation(
            &mut vault,
            false,
            None,
            0,
            &mut list,
            &mut Default::default(),
        )
        .unwrap_err();
        if !fail_output {
            assert_eq!(
                error.kind(),
                if byte.is_some() {
                    io::ErrorKind::Interrupted
                } else if expired {
                    io::ErrorKind::TimedOut
                } else {
                    io::ErrorKind::UnexpectedEof
                }
            );
        }
        if let Some(old) = old_input {
            term.input = old;
        }
        drop(term);
        let restored = rustix::termios::tcgetattr(&observer).unwrap();
        #[cfg(any(target_os = "macos", target_os = "netbsd"))]
        let pendin = rustix::termios::LocalModes::PENDIN;
        #[cfg(not(any(target_os = "macos", target_os = "netbsd")))]
        let pendin = rustix::termios::LocalModes::empty();
        assert_eq!(restored.local_modes & !pendin, saved.local_modes & !pendin);
        assert_eq!(restored.input_modes, saved.input_modes);
        assert_eq!(restored.output_modes, saved.output_modes);
        assert_eq!(restored.control_modes, saved.control_modes);
        assert_eq!(std::fs::read(path.join("mail.fkv")).unwrap(), canonical);
    }
    drop(vault);
    let owned = root.0.clone();
    drop(root);
    assert!(!owned.exists());
}

#[test]
fn conversation_search_updates_parent_without_persisting_query() {
    search_control_child("conversation_search_control_helper");
}

#[test]
fn retained_search_clear_key_updates_both_views_and_is_inert_without_query() {
    search_control_child("retained_search_clear_control_helper");
}

fn search_control_child(helper: &str) {
    let before = rustix::process::getrlimit(rustix::process::Resource::Core);
    let child = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--ignored",
            "--exact",
            &format!("checkpoint_ui::conversation_tests::{helper}"),
            "--nocapture",
        ])
        .output()
        .unwrap();
    let after = rustix::process::getrlimit(rustix::process::Resource::Core);
    assert_eq!(
        (after.current, after.maximum),
        (before.current, before.maximum)
    );
    assert!(
        child.status.success()
            && String::from_utf8_lossy(&child.stdout).contains("1 passed; 0 failed"),
        "retained search control: {} {}",
        String::from_utf8_lossy(&child.stdout),
        String::from_utf8_lossy(&child.stderr)
    );
}

#[test]
#[ignore = "owned subprocess helper for conversation search"]
fn conversation_search_control_helper() {
    retained_search_controls(RetainedControls::Search(false));
}

#[test]
#[ignore = "owned subprocess helper for one-key search clear"]
fn retained_search_clear_control_helper() {
    retained_search_controls(RetainedControls::Search(true));
}

#[test]
fn inbox_endpoints_keep_filtered_scope_and_checkpoint() {
    search_control_child("inbox_endpoint_control_helper");
}

#[test]
fn conversation_endpoints_return_exact_filtered_parent_selection() {
    search_control_child("conversation_endpoint_control_helper");
}

#[test]
#[ignore = "owned subprocess helper for inbox endpoints"]
fn inbox_endpoint_control_helper() {
    retained_search_controls(RetainedControls::Endpoints(false));
}

#[test]
#[ignore = "owned subprocess helper for conversation endpoints"]
fn conversation_endpoint_control_helper() {
    retained_search_controls(RetainedControls::Endpoints(true));
}

#[test]
fn inbox_unread_jumps_keep_filtered_scope_and_checkpoint() {
    search_control_child("inbox_unread_control_helper");
}

#[test]
fn conversation_unread_jumps_return_exact_filtered_parent_selection() {
    search_control_child("conversation_unread_control_helper");
}

#[test]
#[ignore = "owned subprocess helper for inbox unread jumps"]
fn inbox_unread_control_helper() {
    retained_search_controls(RetainedControls::Unread(false));
}

#[test]
#[ignore = "owned subprocess helper for conversation unread jumps"]
fn conversation_unread_control_helper() {
    retained_search_controls(RetainedControls::Unread(true));
}

#[test]
fn conversation_filters_share_parent_selection_and_scope() {
    search_control_child("conversation_filter_control_helper");
}

#[test]
#[ignore = "owned subprocess helper for conversation filters"]
fn conversation_filter_control_helper() {
    retained_search_controls(RetainedControls::Filter);
}

#[test]
fn conversation_counts_all_eligible_unread_rows_and_unknown_empty() {
    search_control_child("conversation_count_control_helper");
}

#[test]
#[ignore = "owned subprocess helper for conversation counts"]
fn conversation_count_control_helper() {
    retained_search_controls(RetainedControls::Count);
}

#[test]
fn inbox_search_cancel_preserves_view_and_discards_queued_enter() {
    search_control_child("inbox_search_cancel_control_helper");
}

#[test]
fn conversation_search_cancel_preserves_view_and_canonical_back() {
    search_control_child("conversation_search_cancel_control_helper");
}

#[test]
#[ignore = "owned subprocess helper for inbox search cancellation"]
fn inbox_search_cancel_control_helper() {
    retained_search_controls(RetainedControls::Cancel(false));
}

#[test]
#[ignore = "owned subprocess helper for conversation search cancellation"]
fn conversation_search_cancel_control_helper() {
    retained_search_controls(RetainedControls::Cancel(true));
}

#[test]
fn inbox_sent_filter_keeps_search_scope_and_checkpoint() {
    search_control_child("inbox_sent_filter_control_helper");
}

#[test]
fn conversation_sent_filter_returns_canonical_parent_without_writing() {
    search_control_child("conversation_sent_filter_control_helper");
}

#[test]
#[ignore = "owned subprocess helper for inbox sent filter"]
fn inbox_sent_filter_control_helper() {
    retained_search_controls(RetainedControls::Sent(false));
}

#[test]
#[ignore = "owned subprocess helper for conversation sent filter"]
fn conversation_sent_filter_control_helper() {
    retained_search_controls(RetainedControls::Sent(true));
}

#[derive(Clone, Copy)]
enum RetainedControls {
    Search(bool),
    Endpoints(bool),
    Unread(bool),
    Filter,
    Count,
    Cancel(bool),
    Go(bool),
    Sent(bool),
}

fn retained_search_controls(controls: RetainedControls) {
    let (clear, endpoints, unread) = match controls {
        RetainedControls::Search(clear) => (clear, None, None),
        RetainedControls::Endpoints(conversation) => (true, Some(conversation), None),
        RetainedControls::Unread(conversation) => (true, None, Some(conversation)),
        RetainedControls::Filter
        | RetainedControls::Count
        | RetainedControls::Cancel(_)
        | RetainedControls::Go(_)
        | RetainedControls::Sent(_) => (false, None, None),
    };
    use super::{LocalTerminal, Screen, inbox::Search, now};
    use faction_client::{
        mail_checkpoint::{CheckpointVault, Wire},
        mail_data::{Data, hex},
        mail_vault::Store,
    };
    use faction_omemo::{Device, sce};
    use std::{
        io::Write,
        os::unix::fs::PermissionsExt,
        time::{Duration, Instant},
    };
    const QUERY: &str = "needleλ.*";
    const PROMPT: &str = "Search (64 bytes; blank clears): ";
    struct Owned(std::path::PathBuf);
    impl Drop for Owned {
        fn drop(&mut self) {
            assert!(self.0.join("OWNED").is_file());
            std::fs::remove_dir_all(&self.0).unwrap();
        }
    }
    let mut id = [0; 16];
    getrandom::fill(&mut id).unwrap();
    let root = Owned(
        std::env::temp_dir()
            .canonicalize()
            .unwrap()
            .join(format!("faction406-407-search-OWNED-{}", hex(&id))),
    );
    std::fs::create_dir(&root.0).unwrap();
    std::fs::set_permissions(&root.0, std::fs::Permissions::from_mode(0o700)).unwrap();
    std::fs::write(
        root.0.join("OWNED"),
        b"synthetic retained search controls\n",
    )
    .unwrap();
    let path = root.0.join("vault");
    let timestamp = now().unwrap();
    let (mut vault, _) = CheckpointVault::create(
        Store::at(&path, true).unwrap(),
        Data::new("alice@home.test".into()).unwrap(),
        b"synthetic retained search password",
        101,
        timestamp,
    )
    .unwrap();
    // Preserve real canonical history across fresh devices: both other-device
    // and other-account records match the query but must stay outside the group.
    for (ordinal, (address, device, count)) in [
        ("bob@away.test", 203, 1),
        ("carol@away.test", 202, 1),
        (
            "bob@away.test",
            202,
            if endpoints.is_some()
                || unread.is_some()
                || matches!(
                    controls,
                    RetainedControls::Cancel(_) | RetainedControls::Go(_)
                )
            {
                13
            } else {
                5
            },
        ),
    ]
    .into_iter()
    .enumerate()
    {
        if ordinal != 0 {
            vault.fresh_device(101 + ordinal as u32, timestamp).unwrap();
        }
        let mut peer = Device::fresh().unwrap();
        let local = vault.bundle().unwrap();
        let remote = peer.bundle().unwrap();
        vault
            .enroll(
                address,
                device,
                &format!("ed25519:{}", hex(&remote.identity)),
                timestamp,
            )
            .unwrap();
        peer.trust(&format!("ed25519:{}", hex(&local.identity)))
            .unwrap();
        peer.start(&local).unwrap();
        for n in 0..count {
            let body = format!(
                "{}{}",
                "x".repeat(120),
                if n == 2 || n == 4 { "miss" } else { QUERY }
            );
            let subject = format!("synthetic record {}", vault.history().unwrap().len() + 1);
            // Decreasing sender time must not replace local append order.
            let sent_at = timestamp + 10 - n;
            let plain = sce::encode(address, "alice@home.test", sent_at, &subject, &body).unwrap();
            let incoming = peer.seal(&plain).unwrap();
            vault
                .receive(
                    &Wire {
                        namespace: "urn:xmpp:omemo:2".into(),
                        from: address.into(),
                        to: "alice@home.test".into(),
                        device,
                        to_device: 101 + ordinal as u32,
                        identity: remote.identity,
                        sent_at,
                        key: incoming.key,
                        prekey: incoming.prekey,
                        payload: incoming.payload,
                    },
                    timestamp,
                )
                .unwrap();
        }
        if matches!(controls, RetainedControls::Sent(_)) && ordinal < 2 {
            vault
                .queue(
                    [20 + ordinal as u8; 16],
                    "other peer sent",
                    QUERY,
                    timestamp,
                    timestamp,
                )
                .unwrap();
            vault.acknowledge([20 + ordinal as u8; 16]).unwrap();
        }
    }
    vault
        .queue(
            [9; 16],
            "synthetic sent",
            &format!("{}{QUERY}", "x".repeat(120)),
            timestamp,
            timestamp,
        )
        .unwrap();
    if let RetainedControls::Sent(conversation) = controls {
        vault.acknowledge([9; 16]).unwrap();
        vault
            .queue(
                [10; 16],
                "synthetic sent second",
                QUERY,
                timestamp,
                timestamp,
            )
            .unwrap();
        vault
            .queue([11; 16], "sent outside query", "miss", timestamp, timestamp)
            .unwrap();
        let mut failures = retained_sent_controls(&mut vault, &path, &root.0, conversation, false);
        vault.enable_read_tracking().unwrap();
        vault
            .mark_read(5, vault.history().unwrap()[5].received_id().unwrap())
            .unwrap();
        failures.extend(retained_sent_controls(
            &mut vault,
            &path,
            &root.0,
            conversation,
            true,
        ));
        drop(vault);
        let owned = root.0.clone();
        drop(root);
        assert!(!owned.exists(), "owned sent-filter fixture teardown");
        assert!(failures.is_empty(), "{}", failures.join("\n"));
        return;
    }
    if let Some(conversation) = unread {
        retained_unread_controls(&mut vault, &path, &root.0, conversation, false);
    }
    let browsing = matches!(controls, RetainedControls::Filter | RetainedControls::Count);
    let mut browsing_failures = Vec::new();
    if browsing {
        browsing_failures.extend(retained_conversation_browsing_controls(
            &mut vault, &path, &root.0, controls, false,
        ));
    }
    vault.enable_read_tracking().unwrap();
    vault
        .mark_read(3, vault.history().unwrap()[3].received_id().unwrap())
        .unwrap();
    let canonical = std::fs::read(path.join("mail.fkv")).unwrap();
    if let RetainedControls::Go(conversation) = controls {
        let failures = retained_go_controls(&mut vault, &path, &root.0, conversation);
        drop(vault);
        let owned = root.0.clone();
        drop(root);
        assert!(!owned.exists(), "owned record jump fixture teardown");
        assert!(failures.is_empty(), "{}", failures.join("\n"));
        return;
    }
    if let RetainedControls::Cancel(conversation) = controls {
        let failures = retained_search_cancel_controls(&mut vault, &path, &root.0, conversation);
        drop(vault);
        let owned = root.0.clone();
        drop(root);
        assert!(!owned.exists(), "owned cancellation fixture teardown");
        assert!(failures.is_empty(), "{}", failures.join("\n"));
        return;
    }
    if browsing {
        browsing_failures.extend(retained_conversation_browsing_controls(
            &mut vault, &path, &root.0, controls, true,
        ));
        drop(vault);
        let owned = root.0.clone();
        drop(root);
        assert!(
            !owned.exists(),
            "owned conversation browsing fixture teardown"
        );
        assert!(
            browsing_failures.is_empty(),
            "{}",
            browsing_failures.join("\n")
        );
        return;
    }
    if let Some(conversation) = unread {
        retained_unread_controls(&mut vault, &path, &root.0, conversation, true);
        drop(vault);
        let owned = root.0.clone();
        drop(root);
        assert!(!owned.exists(), "owned unread fixture teardown");
        return;
    }
    if let Some(conversation) = endpoints {
        retained_endpoint_controls(&mut vault, &path, &root.0, conversation);
        drop(vault);
        let owned = root.0.clone();
        drop(root);
        assert!(!owned.exists(), "owned endpoint fixture teardown");
        return;
    }
    for unicode in [false, true] {
        for filter in [Filter::All, Filter::Unread] {
            let newest = if filter == Filter::All { 7 } else { 6 };
            let matched = if filter == Filter::All { 7 } else { 5 };
            let older_match = if filter == Filter::All { 5 } else { 2 };
            // Exercise clear from conversation and inbox independently. A global
            // inbox uses the same input path, with no correspondent boundary.
            let routes: &[u8] = if clear { b"tig" } else { b"t" };
            for &route in routes {
                let group = (route != b'g').then_some(2);
                let mut list = Inbox::new(Screen::inbox_group_entries(&vault, group).unwrap());
                assert!(list.filter(filter));
                let mut query = if clear {
                    Search::parse(QUERY.as_bytes()).unwrap()
                } else {
                    Search::default()
                };
                list.search(Screen::inbox_matches(&vault, &query).unwrap());
                if !clear {
                    list.select_index(2);
                }
                let (master, slave) = faction_client_pty::open(24, 40).unwrap();
                let mut input = std::fs::File::from(master);
                let saved = rustix::termios::tcgetattr(&slave).unwrap();
                let mut raw = saved.clone();
                raw.make_raw();
                rustix::termios::tcsetattr(&slave, rustix::termios::OptionalActions::Now, &raw)
                    .unwrap();
                let capture = root.0.join("output");
                let mut term = LocalTerminal {
                    input: slave.into(),
                    output: std::fs::File::create(&capture).unwrap(),
                    saved,
                };
                let driver_capture = capture.clone();
                let reached = std::thread::scope(|scope| {
                    let driver = scope.spawn(move || {
                        if clear {
                            input
                                .write_all(if route == b't' { b"tklbjlb" } else { b"jljlb" })
                                .unwrap();
                            return (true, input);
                        }
                        input.write_all(b"ts").unwrap();
                        let deadline = Instant::now() + Duration::from_secs(3);
                        while !std::fs::read_to_string(&driver_capture)
                            .unwrap()
                            .contains(PROMPT)
                        {
                            if Instant::now() >= deadline {
                                // Missing S is an assertion RED, with a clean UI exit.
                                input.write_all(b"bb").unwrap();
                                return (false, input);
                            }
                            std::thread::sleep(Duration::from_millis(10));
                        }
                        let mut keys = format!("{QUERY}\rks").into_bytes();
                        keys.extend_from_slice(b"\xff\rs");
                        keys.extend_from_slice(&[b'q'; 65]);
                        keys.extend_from_slice(b"\rbtsabsent\xce\xbb\rbts\rbb");
                        input.write_all(&keys).unwrap();
                        (true, input)
                    });
                    Screen {
                        term: &mut term,
                        activity: Instant::now(),
                        unicode,
                    }
                    .inbox_view(&mut vault, false, None, group, &mut list, &mut query)
                    .unwrap();
                    driver.join().unwrap().0
                });
                drop(term);
                let output = std::fs::read_to_string(&capture).unwrap();
                assert_eq!(std::fs::read(path.join("mail.fkv")).unwrap(), canonical);
                assert!(!output.contains(QUERY), "hidden query must not echo");
                for row in output.lines().filter(|row| row.starts_with("[S] Search")) {
                    assert!(
                        row.ends_with("[B] Back"),
                        "inbox return must finish the menu: {row}"
                    );
                }
                let frames = output
                    .split("---------------------------------------\r\n")
                    .filter(|frame| frame.starts_with("[LOCAL CONVERSATION]"))
                    .collect::<Vec<_>>();
                if clear {
                    assert!(
                        output.contains("[L] Clear search"),
                        "active query needs a visible clear action"
                    );
                    assert!(!query.active(), "L clears the shared view query");
                    assert_eq!(list.mode(), filter);
                    assert_eq!(
                        list.selected().unwrap().index,
                        newest - 1,
                        "inert L must preserve the moved selection"
                    );
                    let parent = output
                        .rsplit(if group.is_some() {
                            "[LOCAL CORRESPONDENT INBOX]"
                        } else {
                            "[LOCAL INBOX]"
                        })
                        .next()
                        .unwrap();
                    assert!(!parent.contains("Local search active."));
                    assert!(!parent.contains("[L] Clear search"));
                    if route == b't' {
                        assert_eq!(frames.len(), 3, "inactive L must not redraw");
                        assert!(frames[2].contains(&format!("> {:02} ", newest + 1)));
                        assert!(!frames[2].contains(" / Search"));
                        assert!(!frames[2].contains("[L] Clear search"));
                    }
                } else {
                    assert!(
                        reached,
                        "S in a conversation must open the existing hidden search prompt"
                    );
                    assert_eq!(frames.len(), 9);
                    assert!(
                        frames[1].contains(&format!("> {:02} ", matched + 1)),
                        "new query selects newest eligible"
                    );
                    for frame in &frames[2..=4] {
                        assert!(
                            frame.contains(&format!("> {:02} ", older_match + 1)),
                            "rejected query keeps the prior selection"
                        );
                        assert!(frame.contains(" / Search"));
                    }
                    assert_eq!(
                        output
                            .matches("Search rejected; previous query kept.")
                            .count(),
                        2
                    );
                    if filter == Filter::Unread {
                        assert!(
                            frames[1].find("03 RECEIVED").unwrap()
                                < frames[1].find("06 RECEIVED").unwrap()
                        );
                        assert!(!frames[1].contains("04 RECEIVED"));
                        assert!(!frames[1].contains("08 SENT"));
                    } else {
                        assert!(
                            frames[1].find("06 RECEIVED").unwrap()
                                < frames[1].find("08 SENT").unwrap()
                        );
                    }
                    assert!(frames[6].contains("No eligible retained records."));
                    assert!(frames[7].contains("No eligible retained records."));
                    assert!(
                        frames[8].contains(&format!("> {:02} ", newest + 1)),
                        "blank search resets to newest"
                    );
                    assert!(!query.active());
                    assert_eq!(list.mode(), filter);
                    assert_eq!(list.selected().unwrap().index, newest);
                    let parents = output
                        .split("[LOCAL CORRESPONDENT INBOX]")
                        .skip(1)
                        .collect::<Vec<_>>();
                    assert!(parents[1].contains("Local search active."));
                    assert!(
                        parents[1].contains(&format!("> {:02} ", older_match + 1)),
                        "Back shares the exact selected record and query"
                    );
                    assert!(!parents[1].contains("synthetic record 1\r\n"));
                    assert!(!parents[1].contains("synthetic record 2\r\n"));
                    assert!(parents[2].contains("No matching retained records."));
                    assert!(!parents[3].contains("Local search active."));
                }
                for frame in frames {
                    let draw = frame.split(PROMPT).next().unwrap();
                    assert!(draw.lines().count() <= 23);
                    assert!(
                        draw.lines()
                            .all(|row| faction_terminal::text::width(row) <= 39)
                    );
                    if filter == Filter::Unread {
                        assert!(draw.contains(" / Unread"));
                    }
                }
            }
        }
    }
    drop(vault);
    let owned = root.0.clone();
    drop(root);
    assert!(!owned.exists(), "owned fixture teardown");
}

// Observe the real prompt and a complete redraw before sending fresh navigation.
// On the old reader Ctrl-G is rejected by Enter, so the driver also exits RED cleanly.
fn retained_search_cancel_controls(
    vault: &mut faction_client::mail_checkpoint::CheckpointVault,
    path: &std::path::Path,
    root: &std::path::Path,
    conversation: bool,
) -> Vec<String> {
    use super::{LocalTerminal, Screen, inbox::Search};
    use std::{
        io::Write,
        time::{Duration, Instant},
    };
    const QUERY: &str = "needleλ.*";
    const PROMPT: &str = "Search (64 bytes; blank clears): ";
    const REPLACEMENT: &str = "abandonedλreplacement";
    const SEPARATOR: &str = "\r\n---------------------------------------\r\n";
    let canonical = std::fs::read(path.join("mail.fkv")).unwrap();
    let mut failures = Vec::new();
    for unicode in [false, true] {
        for filter in [Filter::All, Filter::Unread] {
            // Cover both global and exact-correspondent inbox cancellation.
            let groups: &[Option<usize>] = if conversation {
                &[Some(2)]
            } else {
                &[None, Some(2)]
            };
            for &group in groups {
                let mut list = Inbox::new(Screen::inbox_group_entries(vault, group).unwrap());
                assert!(list.filter(filter));
                let mut query = Search::parse(QUERY.as_bytes()).unwrap();
                list.search(Screen::inbox_matches(vault, &query).unwrap());
                list.select_index(8);
                let (master, slave) = faction_client_pty::open(24, 40).unwrap();
                let mut input = std::fs::File::from(master);
                let saved = rustix::termios::tcgetattr(&slave).unwrap();
                let mut raw = saved.clone();
                raw.make_raw();
                rustix::termios::tcsetattr(&slave, rustix::termios::OptionalActions::Now, &raw)
                    .unwrap();
                let capture = root.join("cancel-output");
                let mut term = LocalTerminal {
                    input: slave.into(),
                    output: std::fs::File::create(&capture).unwrap(),
                    saved,
                };
                let driver_capture = capture.clone();
                let reached = std::thread::scope(|scope| {
                    let driver = scope.spawn(move || {
                        let wait = |redraw: bool| {
                            let deadline = Instant::now() + Duration::from_secs(3);
                            loop {
                                let output = std::fs::read_to_string(&driver_capture).unwrap();
                                let ready = if redraw {
                                    output.split_once(PROMPT).is_some_and(|(_, rest)| {
                                        rest.contains(SEPARATOR) && rest.contains("[B] Back\r\n")
                                    })
                                } else {
                                    output.contains(PROMPT)
                                };
                                if ready {
                                    return true;
                                }
                                if Instant::now() >= deadline {
                                    return false;
                                }
                                std::thread::sleep(Duration::from_millis(10));
                            }
                        };
                        input
                            .write_all(if conversation { b"tjs" } else { b"js" })
                            .unwrap();
                        let prompt = wait(false);
                        if !prompt {
                            input.write_all(&[3]).unwrap();
                            return (false, input);
                        }
                        // One kernel write queues Enter behind Ctrl-G, never a fresh decision.
                        input
                            .write_all(format!("{REPLACEMENT}\x07\r").as_bytes())
                            .unwrap();
                        let redraw = wait(true);
                        if !redraw {
                            input.write_all(&[3]).unwrap();
                            return (false, input);
                        }
                        input
                            .write_all(if conversation { b"bb" } else { b"b" })
                            .unwrap();
                        (prompt && redraw, input)
                    });
                    Screen {
                        term: &mut term,
                        activity: Instant::now(),
                        unicode,
                    }
                    .inbox_view(vault, false, None, group, &mut list, &mut query)
                    .unwrap();
                    driver.join().unwrap().0
                });
                drop(term);
                let output = std::fs::read_to_string(&capture).unwrap();
                let expected = if conversation { 9 } else { 7 };
                let heading = if conversation {
                    "[LOCAL CONVERSATION]"
                } else if group.is_some() {
                    "[LOCAL CORRESPONDENT INBOX]"
                } else {
                    "[LOCAL INBOX]"
                };
                let (prior, after) = output.split_once(PROMPT).unwrap();
                let before_frame = prior.rsplit(SEPARATOR).next().unwrap();
                let after_frame = after.split(SEPARATOR).nth(1).unwrap();
                let before_draw = before_frame.split("\r\n[Ctrl-G]").next().unwrap();
                // The added hint belongs immediately before the prompt, outside list rows.
                let after_draw = after_frame.split("\r\n[Ctrl-G]").next().unwrap();
                let frame_equal = before_draw.trim_end_matches(['\r', '\n'])
                    == after_draw.trim_end_matches(['\r', '\n']);
                let parent = output
                    .rsplit(if group.is_some() {
                        "[LOCAL CORRESPONDENT INBOX]"
                    } else {
                        "[LOCAL INBOX]"
                    })
                    .next()
                    .unwrap();
                let passed = reached
                    && output
                        .matches("Search cancelled; previous query kept.")
                        .count()
                        == 1
                    && output.contains("[Ctrl-G] Cancel search")
                    && !output.contains("Search rejected;")
                    && !output.contains(QUERY)
                    && !output.contains(REPLACEMENT)
                    && !output.contains("[LOCAL INBOX RECORD]")
                    && !output.contains("Type read to acknowledge locally")
                    && query.active()
                    && query.matches(QUERY, "", "")
                    && !query.matches(REPLACEMENT, "", "")
                    && list.mode() == filter
                    && list.selected().is_some_and(|entry| entry.index == expected)
                    && before_frame.starts_with(heading)
                    && frame_equal
                    && !before_frame.contains("Page 1/")
                    && parent.contains(&format!("> {:02} ", expected + 1))
                    && output
                        .lines()
                        .all(|row| faction_terminal::text::width(row) <= 39)
                    && std::fs::read(path.join("mail.fkv")).unwrap() == canonical;
                if !passed {
                    failures.push(format!("cancel conversation={conversation} unicode={unicode} filter={filter:?} group={group:?}: reached={reached}, same frame={frame_equal}, selected={:?}, output={output:?}", list.selected()));
                }
            }
        }
    }
    failures
}

// Reuse the real encrypted retained-search seed, terminal, and parent inbox path.
// Collect behavior failures so RED observes both terminal modes and tracker states.
fn retained_conversation_browsing_controls(
    vault: &mut faction_client::mail_checkpoint::CheckpointVault,
    path: &std::path::Path,
    root: &std::path::Path,
    controls: RetainedControls,
    tracked: bool,
) -> Vec<String> {
    use super::{LocalTerminal, Screen, inbox::Search};
    use std::{io::Write, time::Instant};
    const QUERY: &str = "needleλ.*";
    let canonical = std::fs::read(path.join("mail.fkv")).unwrap();
    // text, initial canonical index, conversation keys, final mode, selected index,
    // expected per-frame counts. Empty results still exercise U and A.
    type Scenario<'a> = (
        &'a str,
        usize,
        &'a [u8],
        Filter,
        Option<usize>,
        &'a [&'a str],
    );
    let scenarios: Vec<Scenario<'_>> = if matches!(controls, RetainedControls::Count) {
        vec![
            (
                "",
                7,
                b"fznp",
                Filter::All,
                Some(4),
                &["4", "4", "4", "4", "4"],
            ),
            (QUERY, 7, b"fl", Filter::All, Some(7), &["2", "2", "4"]),
            ("synthetic record 4", 3, b"", Filter::All, Some(3), &["0"]),
            ("synthetic sent", 7, b"", Filter::All, Some(7), &["0"]),
            ("absent", 7, b"", Filter::All, None, &["0"]),
        ]
    } else if tracked {
        vec![
            (QUERY, 7, b"u", Filter::Unread, Some(5), &["2", "2"]),
            (
                QUERY,
                7,
                b"fUa",
                Filter::All,
                Some(2),
                &["2", "2", "2", "2"],
            ),
            (
                QUERY,
                2,
                b"jjUA",
                Filter::All,
                Some(5),
                &["2", "2", "2", "2", "2"],
            ),
            (QUERY, 3, b"uA", Filter::All, Some(5), &["2", "2", "2"]),
            (
                "synthetic record 4",
                3,
                b"u",
                Filter::Unread,
                None,
                &["0", "0"],
            ),
            ("absent", 7, b"ua", Filter::All, None, &["0", "0", "0"]),
        ]
    } else {
        vec![
            (QUERY, 2, b"zuA", Filter::All, Some(7), &["unknown"; 4]),
            (
                "synthetic sent",
                7,
                b"uA",
                Filter::All,
                Some(7),
                &["unknown"; 3],
            ),
            ("absent", 7, b"ua", Filter::All, None, &["unknown"; 3]),
        ]
    };
    let mut failures = Vec::new();
    for unicode in [false, true] {
        for &(text, initial, actions, mode, selected, counts) in &scenarios {
            let mut list = Inbox::new(Screen::inbox_group_entries(vault, Some(2)).unwrap());
            let mut query = Search::parse(text.as_bytes()).unwrap();
            list.search(Screen::inbox_matches(vault, &query).unwrap());
            list.select_index(initial);
            let (master, slave) = faction_client_pty::open(24, 40).unwrap();
            let mut input = std::fs::File::from(master);
            let saved = rustix::termios::tcgetattr(&slave).unwrap();
            let mut raw = saved.clone();
            raw.make_raw();
            rustix::termios::tcsetattr(&slave, rustix::termios::OptionalActions::Now, &raw)
                .unwrap();
            let capture = root.join("browsing-output");
            let mut term = LocalTerminal {
                input: slave.into(),
                output: std::fs::File::create(&capture).unwrap(),
                saved,
            };
            let mut keys = vec![b't'];
            keys.extend_from_slice(actions);
            keys.extend_from_slice(b"bb");
            input.write_all(&keys).unwrap();
            Screen {
                term: &mut term,
                activity: Instant::now(),
                unicode,
            }
            .inbox_view(vault, false, None, Some(2), &mut list, &mut query)
            .unwrap();
            drop(term);
            let output = std::fs::read_to_string(&capture).unwrap();
            assert_eq!(std::fs::read(path.join("mail.fkv")).unwrap(), canonical);
            assert!(!output.contains("[LOCAL INBOX RECORD]"));
            assert!(
                !output.contains(QUERY),
                "literal query beyond preview stays hidden"
            );
            let frames = output
                .split("---------------------------------------\r\n")
                .filter(|frame| frame.starts_with("[LOCAL CONVERSATION]"))
                .collect::<Vec<_>>();
            let context =
                format!("unicode={unicode} tracked={tracked} query={text:?} keys={actions:?}");
            if list.mode() != mode || list.selected().map(|e| e.index) != selected {
                failures.push(format!(
                    "{context}: parent mode/selection {:?}/{:?}, expected {mode:?}/{selected:?}",
                    list.mode(),
                    list.selected().map(|e| e.index)
                ));
            }
            assert_eq!(query.active(), !text.is_empty() && !actions.contains(&b'l'));
            if query.active() {
                assert!(query.matches("", "", text));
                assert!(!query.matches("", "", "unrelated"));
            }
            if frames.len() != counts.len() {
                failures.push(format!(
                    "{context}: {} frames, expected {}",
                    frames.len(),
                    counts.len()
                ));
            }
            for (n, frame) in frames.iter().enumerate() {
                assert!(frame.contains("Peer: bob@away.test\r\nD202 / "));
                assert!(!frame.contains("01 RECEIVED") && !frame.contains("02 RECEIVED"));
                assert!(frame.lines().count() <= 23);
                assert!(
                    frame
                        .lines()
                        .all(|row| faction_terminal::text::width(row) <= 39)
                );
                assert_eq!(
                    frame.trim_end_matches(['\r', '\n']).lines().last(),
                    Some("[B] Back")
                );
                if matches!(controls, RetainedControls::Count) {
                    let count = if tracked { counts[n] } else { "unknown" };
                    let expected = format!("[U/A/Y] Unread/All/Sent Unread: {count}\r\n");
                    if !frame.contains(&expected) {
                        failures.push(format!("{context} frame {n}: missing {expected:?}"));
                    }
                }
            }
            let parent = output.rsplit("[LOCAL CORRESPONDENT INBOX]").next().unwrap();
            if let Some(index) = selected
                && !parent.contains(&format!("> {:02} ", index + 1))
            {
                failures.push(format!(
                    "{context}: Back did not show canonical index {index}"
                ));
            }
            if matches!(controls, RetainedControls::Filter) && tracked && mode == Filter::Unread {
                if !frames.last().unwrap().contains("D202 / Unread / Search") {
                    failures.push(format!("{context}: U did not change conversation filter"));
                }
                if frames.last().unwrap().contains("04 RECEIVED")
                    || frames.last().unwrap().contains("08 SENT")
                {
                    failures.push(format!("{context}: U retained read/sent preview"));
                }
            }
        }
    }
    failures
}

fn retained_unread_controls(
    vault: &mut faction_client::mail_checkpoint::CheckpointVault,
    path: &std::path::Path,
    root: &std::path::Path,
    conversation: bool,
    tracked: bool,
) {
    use super::{LocalTerminal, Screen, inbox::Search};
    use std::{io::Write, time::Instant};
    const QUERY: &str = "needleλ.*";
    let canonical = std::fs::read(path.join("mail.fkv")).unwrap();
    let mut jump_failures = Vec::new();
    for unicode in [false, true] {
        let filters: &[Filter] = if tracked {
            &[Filter::All, Filter::Unread]
        } else {
            &[Filter::All]
        };
        for &filter in filters {
            let groups: &[Option<usize>] = if conversation {
                &[Some(2)]
            } else {
                &[None, Some(2)]
            };
            for &group in groups {
                // Unknown tracking is exercised before upgrading the real vault.
                // Singleton read/sent queries and a missing query have no candidate.
                let queries: &[&str] = if tracked && filter == Filter::All {
                    &[QUERY, "synthetic record 4", "synthetic sent", "absent"]
                } else {
                    &[QUERY, "absent"]
                };
                for &text in queries {
                    let mut list = Inbox::new(Screen::inbox_group_entries(vault, group).unwrap());
                    assert!(list.filter(filter));
                    let mut query = Search::parse(text.as_bytes()).unwrap();
                    list.search(Screen::inbox_matches(vault, &query).unwrap());
                    list.select_index(7);
                    let initial = list.selected();
                    let mut expected = Vec::new();
                    let mut keys = Vec::new();
                    if tracked && text == QUERY {
                        assert_eq!(initial.unwrap().index, 7);
                        let newest = if filter == Filter::All { 15 } else { 14 };
                        let oldest = if group.is_some() { 2 } else { 0 };
                        let steps: Vec<(u8, usize)> = if conversation {
                            vec![
                                (b'h', 5),
                                (b'H', 2),
                                (b'h', 2),
                                (b'd', 5),
                                (b'D', 7),
                                (b'd', 8),
                                (b'z', newest),
                                (b'd', newest),
                                (b'h', if filter == Filter::All { 14 } else { 13 }),
                                (b'd', 14),
                            ]
                        } else {
                            vec![
                                (b'h', 8),
                                (b'D', 7),
                                (b'd', 5),
                                (b'd', 2),
                                (b'f', newest),
                                (b'h', newest),
                                (b'd', if filter == Filter::All { 14 } else { 13 }),
                                (b'h', 14),
                                (b'z', oldest),
                                (b'd', oldest),
                                (b'h', if group.is_some() { 5 } else { 1 }),
                            ]
                        };
                        expected.push(7);
                        for (key, index) in steps {
                            keys.push(key);
                            expected.push(index);
                        }
                    } else {
                        keys.extend_from_slice(b"dhDH");
                    }
                    if conversation {
                        keys.insert(0, b't');
                        keys.push(b'b');
                    }
                    keys.push(b'b');
                    let (master, slave) = faction_client_pty::open(24, 40).unwrap();
                    let mut input = std::fs::File::from(master);
                    let saved = rustix::termios::tcgetattr(&slave).unwrap();
                    let mut raw = saved.clone();
                    raw.make_raw();
                    rustix::termios::tcsetattr(&slave, rustix::termios::OptionalActions::Now, &raw)
                        .unwrap();
                    let capture = root.join("unread-output");
                    let mut term = LocalTerminal {
                        input: slave.into(),
                        output: std::fs::File::create(&capture).unwrap(),
                        saved,
                    };
                    input.write_all(&keys).unwrap();
                    Screen {
                        term: &mut term,
                        activity: Instant::now(),
                        unicode,
                    }
                    .inbox_view(vault, false, None, group, &mut list, &mut query)
                    .unwrap();
                    drop(term);
                    let output = std::fs::read_to_string(capture).unwrap();
                    assert!(
                        !output.contains("[LOCAL INBOX RECORD]"),
                        "jump must not open mail"
                    );
                    assert_eq!(std::fs::read(path.join("mail.fkv")).unwrap(), canonical);
                    assert_eq!(list.mode(), filter);
                    assert!(query.matches("", "", text));
                    assert!(!query.matches("", "", "unrelated"));
                    assert!(
                        !output.contains(QUERY),
                        "query beyond preview must not echo"
                    );
                    let frames = output
                        .split("---------------------------------------\r\n")
                        .filter(|frame| frame.starts_with("[LOCAL "))
                        .collect::<Vec<_>>();
                    if !expected.is_empty() {
                        let views = frames
                            .iter()
                            .copied()
                            .filter(|frame| {
                                frame.starts_with(if conversation {
                                    "[LOCAL CONVERSATION]"
                                } else if group.is_some() {
                                    "[LOCAL CORRESPONDENT INBOX]"
                                } else {
                                    "[LOCAL INBOX]"
                                })
                            })
                            .collect::<Vec<_>>();
                        // Inbox has an additional frame on Back from conversation.
                        if views.len() != expected.len() {
                            jump_failures.push(format!(
                                "unicode={unicode} filter={filter:?} group={group:?}: {} frames, expected {}; selected {:?}, expected {:?}",
                                views.len(), expected.len(), list.selected().map(|entry| entry.index), expected.last()
                            ));
                            continue;
                        }
                        let mut order = list
                            .eligible()
                            .iter()
                            .map(|entry| entry.index)
                            .collect::<Vec<_>>();
                        if conversation {
                            order.sort_unstable();
                        }
                        let rows = if conversation { 2 } else { 6 };
                        for (frame, &index) in views.iter().zip(&expected) {
                            assert!(
                                frame.contains(&format!("> {:02} ", index + 1)),
                                "unread jump selected wrong canonical record; expected {}",
                                index + 1
                            );
                            let position = order
                                .iter()
                                .position(|&candidate| candidate == index)
                                .unwrap()
                                + 1;
                            assert!(frame.contains(&format!(
                                "Page {}/{}; selection {position}/{}",
                                (position - 1) / rows + 1,
                                order.len().div_ceil(rows),
                                order.len()
                            )));
                        }
                        let final_index = *expected.last().unwrap();
                        assert_eq!(list.selected().unwrap().index, final_index);
                        if conversation {
                            assert!(
                                frames
                                    .last()
                                    .unwrap()
                                    .starts_with("[LOCAL CORRESPONDENT INBOX]")
                            );
                            assert!(
                                frames
                                    .last()
                                    .unwrap()
                                    .contains(&format!("> {:02} ", final_index + 1)),
                                "Back must restore the canonical unread selection"
                            );
                        }
                    } else {
                        assert_eq!(
                            list.selected(),
                            initial,
                            "unknown/read/sent/empty scope must stay selected"
                        );
                    }
                    for frame in frames {
                        assert!(frame.lines().count() <= 23);
                        assert!(
                            frame
                                .lines()
                                .all(|row| faction_terminal::text::width(row) <= 39)
                        );
                        // Check the caption only after tracked movement has proved the behavior.
                        if tracked && text == QUERY {
                            assert!(frame.contains("[Up/Down J/K] [N/P] [F/Z] [D/H] Unread"));
                        }
                        assert!(frame.trim_end().ends_with("[B] Back"));
                        if group.is_some() {
                            assert!(frame.contains("Peer: bob@away.test\r\n"));
                            assert!(!frame.contains("synthetic record 1\r\n"));
                            assert!(!frame.contains("synthetic record 2\r\n"));
                        }
                        if conversation && frame.starts_with("[LOCAL CONVERSATION]") {
                            assert!(frame.contains(if filter == Filter::Unread {
                                "D202 / Unread / Search"
                            } else {
                                "D202 / All / Search"
                            }));
                        } else {
                            assert!(frame.contains("Local search active."));
                            assert!(frame.contains(if filter == Filter::Unread {
                                "Unread received;"
                            } else {
                                "All retained;"
                            }));
                        }
                    }
                }
            }
        }
    }
    assert!(
        jump_failures.is_empty(),
        "D/H must redraw each unread selection: {jump_failures:?}"
    );
}

fn retained_endpoint_controls(
    vault: &mut faction_client::mail_checkpoint::CheckpointVault,
    path: &std::path::Path,
    root: &std::path::Path,
    conversation: bool,
) {
    use super::{LocalTerminal, Screen, inbox::Search};
    use std::{io::Write, time::Instant};
    const QUERY: &str = "needleλ.*";
    let canonical = std::fs::read(path.join("mail.fkv")).unwrap();
    for unicode in [false, true] {
        for filter in [Filter::All, Filter::Unread] {
            let groups: &[Option<usize>] = if conversation {
                &[Some(2)]
            } else {
                &[None, Some(2)]
            };
            for &group in groups {
                let mut list = Inbox::new(Screen::inbox_group_entries(vault, group).unwrap());
                assert!(list.filter(filter));
                let mut query = Search::parse(QUERY.as_bytes()).unwrap();
                list.search(Screen::inbox_matches(vault, &query).unwrap());
                list.select_index(7);
                let (master, slave) = faction_client_pty::open(24, 40).unwrap();
                let mut input = std::fs::File::from(master);
                let saved = rustix::termios::tcgetattr(&slave).unwrap();
                let mut raw = saved.clone();
                raw.make_raw();
                rustix::termios::tcsetattr(&slave, rustix::termios::OptionalActions::Now, &raw)
                    .unwrap();
                let capture = root.join("endpoints-output");
                let mut term = LocalTerminal {
                    input: slave.into(),
                    output: std::fs::File::create(&capture).unwrap(),
                    saved,
                };
                // Feed real decoded hotkeys. Back must synchronize canonical record
                // identity across the opposite display orders in both directions.
                input
                    .write_all(if conversation { b"tfbtzbb" } else { b"zfzfb" })
                    .unwrap();
                Screen {
                    term: &mut term,
                    activity: Instant::now(),
                    unicode,
                }
                .inbox_view(vault, false, None, group, &mut list, &mut query)
                .unwrap();
                drop(term);
                let output = std::fs::read_to_string(capture).unwrap();
                assert_eq!(std::fs::read(path.join("mail.fkv")).unwrap(), canonical);
                assert_eq!(list.mode(), filter);
                assert!(query.matches("", "", QUERY));
                assert!(
                    !query.matches("", "", "needleλxx"),
                    "literal query must survive"
                );
                assert!(!output.contains(QUERY), "hidden query must not echo");
                let newest = if filter == Filter::All { 15 } else { 14 };
                let oldest = if group.is_some() { 2 } else { 0 };
                let count: usize = match (group.is_some(), filter) {
                    (true, Filter::All) => 12,
                    (true, Filter::Unread) => 10,
                    (false, Filter::All) => 14,
                    (false, Filter::Unread) => 12,
                    _ => unreachable!("endpoint control covers All and Unread"),
                };
                let frames = output
                    .split("---------------------------------------\r\n")
                    .filter(|frame| frame.starts_with("[LOCAL "))
                    .collect::<Vec<_>>();
                if conversation {
                    assert_eq!(frames.len(), 7, "F/Z must redraw the conversation");
                    for (frame, index, position) in
                        [(frames[2], oldest, 1), (frames[5], newest, count)]
                    {
                        assert!(frame.starts_with("[LOCAL CONVERSATION]"));
                        assert!(frame.contains(&format!("> {:02} ", index + 1)));
                        assert!(frame.contains(&format!(
                            "Page {}/{}; selection {position}/{count}",
                            (position - 1) / 2 + 1,
                            count.div_ceil(2)
                        )));
                    }
                    for (frame, index) in [(frames[3], oldest), (frames[6], newest)] {
                        assert!(frame.starts_with("[LOCAL CORRESPONDENT INBOX]"));
                        assert!(
                            frame.contains(&format!("> {:02} ", index + 1)),
                            "Back must highlight exact canonical record"
                        );
                    }
                } else {
                    assert_eq!(frames.len(), 5, "F/Z must redraw the inbox");
                    for (frame, index, position) in [
                        (frames[1], oldest, count),
                        (frames[2], newest, 1),
                        (frames[3], oldest, count),
                        (frames[4], newest, 1),
                    ] {
                        assert!(frame.contains(&format!("> {:02} ", index + 1)));
                        assert!(frame.contains(&format!(
                            "Page {}/{}; selection {position}/{count}",
                            (position - 1) / 6 + 1,
                            count.div_ceil(6)
                        )));
                    }
                }
                assert_eq!(list.selected().unwrap().index, newest);
                for frame in frames {
                    assert!(frame.lines().count() <= 23);
                    assert!(
                        frame
                            .lines()
                            .all(|row| faction_terminal::text::width(row) <= 39)
                    );
                    assert!(frame.contains("[Up/Down J/K] [N/P] [F/Z] [D/H] Unread"));
                    assert!(frame.trim_end().ends_with("[B] Back"));
                    if group.is_some() {
                        assert!(frame.contains("Peer: bob@away.test\r\n"));
                        assert!(
                            frame.contains(if frame.starts_with("[LOCAL CONVERSATION]") {
                                "D202 / "
                            } else {
                                "Device: 202\r\n"
                            })
                        );
                        assert!(!frame.contains("synthetic record 1\r\n"));
                        assert!(!frame.contains("synthetic record 2\r\n"));
                    }
                    if frame.starts_with("[LOCAL CONVERSATION]") {
                        assert!(frame.contains(if filter == Filter::Unread {
                            "/ Unread / Search"
                        } else {
                            "/ All / Search"
                        }));
                    } else {
                        assert!(frame.contains("Local search active."));
                        assert!(frame.contains(if filter == Filter::Unread {
                            "Unread received;"
                        } else {
                            "All retained;"
                        }));
                    }
                }
            }
        }
    }
}

#[test]
fn endpoint_selection_is_safe_for_empty_and_singleton_scopes() {
    for size in [0, 1] {
        let mut inbox = Inbox::new(entries(size));
        let mut conversation = Conversation::new(&inbox);
        for _ in 0..2 {
            inbox.last();
            conversation.last();
            inbox.first();
            conversation.first();
            assert_eq!(
                inbox.selected().map(|entry| entry.index),
                (size == 1).then_some(0)
            );
            assert_eq!(conversation.selected(), inbox.selected());
            assert_eq!(inbox.page(), if size == 0 { (0, 0) } else { (1, 1) });
            assert_eq!(conversation.page(), inbox.page());
            assert_eq!(inbox.visible().len(), size);
            assert_eq!(conversation.visible().len(), size);
        }
    }
}

#[test]
fn unread_jumps_skip_read_sent_unknown_and_search_exclusions_in_display_order() {
    let records = [
        Status::Unread,
        Status::Read,
        Status::Unread,
        Status::Unknown,
        Status::Pending,
        Status::Retired,
        Status::Unread,
    ]
    .into_iter()
    .enumerate()
    .map(|(index, status)| Entry { index, status })
    .collect();
    let mut inbox = Inbox::new(records);
    let mut conversation = Conversation::new(&inbox);
    for expected in [2, 0, 0] {
        inbox.unread(true);
        conversation.unread(false);
        assert_eq!(inbox.selected().unwrap().index, expected);
        assert_eq!(conversation.selected().unwrap().index, expected);
    }
    for expected in [2, 6, 6] {
        inbox.unread(false);
        conversation.unread(true);
        assert_eq!(inbox.selected().unwrap().index, expected);
        assert_eq!(conversation.selected().unwrap().index, expected);
    }
    inbox.search(Some(vec![0, 1, 3, 4, 5, 6]));
    conversation = Conversation::new(&inbox);
    inbox.unread(true);
    conversation.unread(false);
    assert_eq!(inbox.selected().unwrap().index, 0);
    assert_eq!(conversation.selected().unwrap().index, 0);
    assert_eq!(
        super::inbox::unread_position(inbox.eligible(), usize::MAX, true),
        usize::MAX
    );
    assert_eq!(super::inbox::unread_position(&[], 0, false), 0);
    for size in [0, 1] {
        let mut inbox = Inbox::new(entries(size));
        let mut conversation = Conversation::new(&inbox);
        for forward in [true, false, true] {
            inbox.unread(forward);
            conversation.unread(forward);
            assert_eq!(
                inbox.selected().map(|entry| entry.index),
                (size == 1).then_some(0)
            );
            assert_eq!(conversation.selected(), inbox.selected());
        }
    }
}

#[test]
fn inbox_record_number_selects_only_eligible_results_without_opening() {
    search_control_child("inbox_record_number_control_helper");
}

#[test]
fn conversation_record_number_preserves_canonical_back_without_opening() {
    search_control_child("conversation_record_number_control_helper");
}

#[test]
#[ignore = "owned subprocess helper for inbox record numbers"]
fn inbox_record_number_control_helper() {
    retained_search_controls(RetainedControls::Go(false));
}

#[test]
#[ignore = "owned subprocess helper for conversation record numbers"]
fn conversation_record_number_control_helper() {
    retained_search_controls(RetainedControls::Go(true));
}

// Use the same real retained vault and Screen entry as search cancellation. Each
// fresh command follows the prompt or a complete redraw, with a bounded lock exit.
fn retained_go_controls(
    vault: &mut faction_client::mail_checkpoint::CheckpointVault,
    path: &std::path::Path,
    root: &std::path::Path,
    conversation: bool,
) -> Vec<String> {
    use super::{LocalTerminal, Screen, inbox::Search};
    use std::{
        io::Write,
        time::{Duration, Instant},
    };
    const QUERY: &str = "needleλ.*";
    const PROMPT: &str = "Record # (1-2 digits; blank cancels): ";
    const SEPARATOR: &str = "\r\n---------------------------------------\r\n";
    const NAVIGATION: &str = "[Up/Down J/K] [N/P] [F/Z] [D/H] Unread";
    assert!(faction_terminal::text::width(PROMPT) <= 39);
    let canonical = std::fs::read(path.join("mail.fkv")).unwrap();
    let mut failures = Vec::new();
    for unicode in [false, true] {
        // Empty results leave G inert on both real surfaces, with no prompt/hint.
        let group = if conversation { Some(2) } else { None };
        let mut empty = Inbox::new(Screen::inbox_group_entries(vault, group).unwrap());
        empty.search(Some(Vec::new()));
        let mut query = Search::parse(QUERY.as_bytes()).unwrap();
        let (master, slave) = faction_client_pty::open(24, 40).unwrap();
        let mut input = std::fs::File::from(master);
        let saved = rustix::termios::tcgetattr(&slave).unwrap();
        let mut raw = saved.clone();
        raw.make_raw();
        rustix::termios::tcsetattr(&slave, rustix::termios::OptionalActions::Now, &raw).unwrap();
        let capture = root.join("record-number-empty-output");
        let mut term = LocalTerminal {
            input: slave.into(),
            output: std::fs::File::create(&capture).unwrap(),
            saved,
        };
        input
            .write_all(if conversation { b"tgbb\x03" } else { b"gb\x03" })
            .unwrap();
        Screen {
            term: &mut term,
            activity: Instant::now(),
            unicode,
        }
        .inbox_view(vault, false, None, group, &mut empty, &mut query)
        .unwrap();
        drop(term);
        let output = std::fs::read_to_string(capture).unwrap();
        assert!(!output.contains(PROMPT));
        assert!(!output.contains("[G] Go"));
        assert!(!output.contains("[LOCAL INBOX RECORD]"));
        assert_eq!(empty.selected(), None);
        assert_eq!(std::fs::read(path.join("mail.fkv")).unwrap(), canonical);
    }
    for unicode in [false, true] {
        for filter in [Filter::All, Filter::Unread] {
            let groups: &[Option<usize>] = if conversation {
                &[Some(2)]
            } else {
                &[None, Some(2)]
            };
            for &group in groups {
                let mut list = Inbox::new(Screen::inbox_group_entries(vault, group).unwrap());
                assert!(list.filter(filter));
                let mut query = Search::parse(QUERY.as_bytes()).unwrap();
                list.search(Screen::inbox_matches(vault, &query).unwrap());
                list.select_index(14);
                // Canonical 03 is off-page, including after chronological sorting.
                // 05 is query-excluded, 64 is absent; 01/02 are other device/account.
                let mut cases = vec![
                    ("03", Some(2)),
                    ("3", Some(2)),
                    ("5", None),
                    ("64", None),
                    ("1x", None),
                    ("123", None),
                    ("+3", None),
                    ("-3", None),
                    ("٣", None),
                    ("00", None),
                    ("99", None),
                    ("", Some(2)),
                ];
                if group.is_some() {
                    cases.extend([("01", None), ("02", None)]);
                }
                if filter == Filter::Unread {
                    cases.push(("04", None));
                }
                if group.is_none() {
                    cases.push(("01", Some(0)));
                }
                let expected_final = if group.is_none() { 0 } else { 2 };
                let (master, slave) = faction_client_pty::open(24, 40).unwrap();
                let mut input = std::fs::File::from(master);
                let saved = rustix::termios::tcgetattr(&slave).unwrap();
                let mut raw = saved.clone();
                raw.make_raw();
                rustix::termios::tcsetattr(&slave, rustix::termios::OptionalActions::Now, &raw)
                    .unwrap();
                let capture = root.join("record-number-output");
                let mut term = LocalTerminal {
                    input: slave.into(),
                    output: std::fs::File::create(&capture).unwrap(),
                    saved,
                };
                let driver_capture = capture.clone();
                let (result, (reached, _input)) = std::thread::scope(|scope| {
                    let cases = &cases;
                    let driver = scope.spawn(move || {
                        let wait = |prompts: usize, redraw: bool| {
                            let deadline = Instant::now() + Duration::from_secs(1);
                            loop {
                                let output = std::fs::read_to_string(&driver_capture).unwrap();
                                let ready = if redraw {
                                    output.split(PROMPT).nth(prompts).is_some_and(|tail| {
                                        tail.split_once(SEPARATOR).is_some_and(|(_, frame)| {
                                            frame.contains("[B] Back\r\n")
                                        })
                                    })
                                } else {
                                    output.matches(PROMPT).count() >= prompts
                                };
                                if ready {
                                    return true;
                                }
                                if Instant::now() >= deadline {
                                    return false;
                                }
                                std::thread::sleep(Duration::from_millis(5));
                            }
                        };
                        if conversation {
                            input.write_all(b"t").unwrap();
                        }
                        for (n, (number, _)) in cases.iter().enumerate() {
                            input.write_all(b"g").unwrap();
                            if !wait(n + 1, false) {
                                input.write_all(&[3]).unwrap();
                                return (false, input);
                            }
                            // One write: number, submit and an already queued Open.
                            input.write_all(format!("{number}\r\r").as_bytes()).unwrap();
                            if !wait(n + 1, true) {
                                input.write_all(&[3]).unwrap();
                                return (false, input);
                            }
                        }
                        input
                            .write_all(if conversation { b"bb" } else { b"b" })
                            .unwrap();
                        (true, input)
                    });
                    let result = Screen {
                        term: &mut term,
                        activity: Instant::now(),
                        unicode,
                    }
                    .inbox_view(vault, false, None, group, &mut list, &mut query);
                    (result, driver.join().unwrap())
                });
                drop(term);
                let output = std::fs::read_to_string(&capture).unwrap();
                // Keep full synthetic terminal evidence in the caller's private log.
                println!(
                    "record-number conversation={conversation} unicode={unicode} filter={filter:?} group={group:?} reached={reached} output={output:?}"
                );
                if !reached {
                    assert_eq!(result.unwrap_err().kind(), std::io::ErrorKind::Interrupted);
                    failures.push(format!("missing G prompt/redraw: conversation={conversation} unicode={unicode} filter={filter:?} group={group:?}"));
                    continue;
                }
                result.unwrap();
                let mut order = list.eligible().iter().map(|e| e.index).collect::<Vec<_>>();
                if conversation {
                    order.sort_unstable();
                }
                let rows = if conversation { 2 } else { 6 };
                let mut selected = 14;
                let mut previous_draw = String::new();
                for (n, ((number, valid), segment)) in
                    cases.iter().zip(output.split(PROMPT).skip(1)).enumerate()
                {
                    let prefix = segment.split(SEPARATOR).next().unwrap();
                    assert_eq!(
                        prefix,
                        if valid.is_none() {
                            "\r\nRecord unavailable.\r\n"
                        } else {
                            "\r\n"
                        },
                        "prompt input must stay hidden"
                    );
                    let frame = segment.split(SEPARATOR).nth(1).unwrap();
                    // The next prompt follows the footer and is outside the view.
                    let draw = frame.split("Record # (").next().unwrap().trim_end();
                    if let Some(index) = valid {
                        selected = *index;
                    }
                    let position = order.iter().position(|&i| i == selected).unwrap() + 1;
                    let page = format!(
                        "Page {}/{}; selection {position}/{}",
                        (position - 1) / rows + 1,
                        order.len().div_ceil(rows),
                        order.len()
                    );
                    assert!(draw.contains(&page), "number {number:?}: {draw:?}");
                    assert!(draw.contains(&format!("> {:02} ", selected + 1)));
                    if valid.is_none() || number.is_empty() {
                        assert_eq!(
                            draw, previous_draw,
                            "unavailable/cancel must preserve exact frame"
                        );
                    }
                    assert_eq!(
                        segment.matches("Record unavailable.").count(),
                        usize::from(valid.is_none())
                    );
                    assert!(draw.contains("[G] Go"));
                    assert!(draw.contains(NAVIGATION));
                    assert!(draw.trim_end().ends_with("[B] Back"));
                    assert!(
                        draw.lines().count() <= 23,
                        "frame exceeds row budget: {draw:?}"
                    );
                    assert!(
                        draw.lines()
                            .all(|row| faction_terminal::text::width(row) <= 39)
                    );
                    if conversation {
                        assert!(draw.starts_with("[LOCAL CONVERSATION]"));
                        assert!(draw.contains(if filter == Filter::Unread {
                            "D202 / Unread / Search"
                        } else {
                            "D202 / All / Search"
                        }));
                        assert!(draw.contains(&format!(
                                "[U/A/Y] Unread/All/Sent Unread: {}",
                                list.eligible()
                                    .iter()
                                    .filter(|e| e.status == Status::Unread)
                                    .count()
                            )));
                    } else {
                        assert!(draw.contains("Local search active."));
                        assert!(draw.contains(if filter == Filter::Unread {
                            "Unread received; newest first"
                        } else {
                            "All retained; newest first"
                        }));
                        assert!(draw.contains("[S] Search  [L] Clear search  [B] Back"));
                    }
                    if group.is_some() {
                        assert!(draw.contains("Peer: bob@away.test\r\n"));
                        assert!(!draw.contains("synthetic record 1\r\n"));
                        assert!(!draw.contains("synthetic record 2\r\n"));
                    }
                    if n == 0 {
                        let initial = order.iter().position(|&i| i == 14).unwrap();
                        assert_ne!(
                            (position - 1) / rows,
                            initial / rows,
                            "canonical 03 must be off-page"
                        );
                    }
                    previous_draw = draw.to_owned();
                }
                assert_eq!(list.selected().unwrap().index, expected_final);
                let parent = output.rsplit(SEPARATOR).next().unwrap();
                assert!(parent.contains(&format!("> {:02} ", expected_final + 1)));
                assert_eq!(list.mode(), filter);
                assert!(query.matches(QUERY, "", ""));
                assert!(!output.contains("[LOCAL INBOX RECORD]"));
                assert!(!output.contains("Type read to acknowledge locally"));
                assert_eq!(std::fs::read(path.join("mail.fkv")).unwrap(), canonical);
            }
        }
    }
    failures
}

// Real PTYs, encrypted mixed history, exact account/device scope and literal search.
// Aggregate failures only after owned teardown, so RED covers both display modes.
fn retained_sent_controls(
    vault: &mut faction_client::mail_checkpoint::CheckpointVault,
    path: &std::path::Path,
    root: &std::path::Path,
    conversation: bool,
    tracked: bool,
) -> Vec<String> {
    use super::{LocalTerminal, Screen, inbox::Search};
    use std::{io::Write, time::Instant};
    const QUERY: &str = "needleλ.*";
    let canonical = std::fs::read(path.join("mail.fkv")).unwrap();
    let mut failures = Vec::new();
    for unicode in [false, true] {
        for group in if conversation {
            vec![Some(4)]
        } else {
            vec![None, Some(4)]
        } {
            // text, initial selection, start Unread, commands, final filter/index.
            let mut scenarios = vec![
                (
                    QUERY,
                    9,
                    false,
                    b"y".as_slice(),
                    "Sent",
                    Some(if conversation { 9 } else { 10 }),
                ),
                (QUERY, 4, false, b"Y", "Sent", Some(10)),
                (QUERY, 10, false, b"y", "Sent", Some(10)),
                (
                    QUERY,
                    9,
                    false,
                    b"yfzjdhNP",
                    "Sent",
                    Some(if conversation {
                        10
                    } else if group.is_some() {
                        9
                    } else {
                        1
                    }),
                ),
                ("synthetic record 5", 4, false, b"yjnpfzdh", "Sent", None),
                ("absent", 4, false, b"y", "Sent", None),
                ("", 4, false, b"y", "Sent", Some(11)),
                (
                    QUERY,
                    9,
                    false,
                    b"ya",
                    "All",
                    Some(if conversation { 9 } else { 10 }),
                ),
                (
                    QUERY,
                    9,
                    false,
                    b"yu",
                    if tracked { "Unread" } else { "Sent" },
                    Some(if tracked {
                        7
                    } else if conversation {
                        9
                    } else {
                        10
                    }),
                ),
            ];
            if tracked {
                scenarios.push((QUERY, 4, true, b"y", "Sent", Some(10)));
            }
            for &(text, initial, start_unread, actions, expected_mode, expected) in &scenarios {
                let mut list = Inbox::new(Screen::inbox_group_entries(vault, group).unwrap());
                let mut query = Search::parse(text.as_bytes()).unwrap();
                list.search(Screen::inbox_matches(vault, &query).unwrap());
                if start_unread {
                    assert!(list.filter(Filter::Unread));
                }
                list.select_index(initial);
                let (master, slave) = faction_client_pty::open(24, 40).unwrap();
                let mut input = std::fs::File::from(master);
                let saved = rustix::termios::tcgetattr(&slave).unwrap();
                let mut raw = saved.clone();
                raw.make_raw();
                rustix::termios::tcsetattr(&slave, rustix::termios::OptionalActions::Now, &raw)
                    .unwrap();
                let capture = root.join("sent-filter-output");
                let mut term = LocalTerminal {
                    input: slave.into(),
                    output: std::fs::File::create(&capture).unwrap(),
                    saved,
                };
                let mut keys = if conversation { vec![b't'] } else { vec![] };
                keys.extend_from_slice(actions);
                keys.extend_from_slice(if conversation { b"bb" } else { b"b" });
                input.write_all(&keys).unwrap();
                Screen {
                    term: &mut term,
                    activity: Instant::now(),
                    unicode,
                }
                .inbox_view(vault, false, None, group, &mut list, &mut query)
                .unwrap();
                drop(term);
                let output = std::fs::read_to_string(&capture).unwrap();
                if let Some(sink) = std::env::var_os("FACTION436_CAPTURE_DIR") {
                    use std::io::Write as _;
                    let name = format!(
                        "sent-c{conversation}-u{unicode}-t{tracked}-g{}-i{initial}-q{}-a{}.log",
                        group.is_some(),
                        text.len(),
                        String::from_utf8_lossy(actions)
                    );
                    let mut capture = std::fs::OpenOptions::new()
                        .create(true)
                        .append(true)
                        .open(std::path::Path::new(&sink).join(name))
                        .unwrap();
                    capture.write_all(output.as_bytes()).unwrap();
                }
                let context = format!(
                    "conversation={conversation} unicode={unicode} tracked={tracked} group={group:?} text={text:?} unread={start_unread} keys={actions:?}"
                );
                if format!("{:?}", list.mode()) != expected_mode
                    || list.selected().map(|e| e.index) != expected
                {
                    failures.push(format!("{context}: mode/selection {:?}/{:?}, expected {expected_mode}/{expected:?}", list.mode(), list.selected()));
                }
                let heading = if conversation {
                    "[LOCAL CONVERSATION]"
                } else if group.is_some() {
                    "[LOCAL CORRESPONDENT INBOX]"
                } else {
                    "[LOCAL INBOX]"
                };
                let frames: Vec<_> = output
                    .split("---------------------------------------\r\n")
                    .filter(|frame| frame.starts_with(heading))
                    .collect();
                if !frames.iter().any(|frame| {
                    frame.contains(if conversation {
                        "/ Sent"
                    } else {
                        "Sent retained; newest first"
                    })
                }) {
                    failures.push(format!("{context}: missing Sent view"));
                }
                for frame in &frames {
                    assert!(frame.lines().count() <= 23, "{context}: viewport rows");
                    assert!(
                        frame
                            .lines()
                            .all(|row| faction_terminal::text::width(row) <= 39),
                        "{context}: viewport width"
                    );
                    assert!(frame.contains("[Up/Down J/K] [N/P] [F/Z] [D/H] Unread"));
                    assert!(frame.contains("[B] Back"));
                    if !frame.contains("[U/A/Y] Unread/All/Sent") {
                        failures.push(format!("{context}: missing compact filter hint"));
                    }
                    if frame.contains("/ Sent") || frame.contains("Sent retained; newest first") {
                        if frame.contains("RECEIVED") || frame.contains("synthetic record") {
                            failures.push(format!("{context}: Sent included received record"));
                        }
                        if group.is_some() {
                            assert!(!frame.contains("other peer sent"));
                        }
                        if conversation {
                            assert!(frame.contains(if tracked {
                                "Unread: 0\r\n"
                            } else {
                                "Unread: unknown\r\n"
                            }));
                            assert_eq!(
                                frame.trim_end_matches(['\r', '\n']).lines().last(),
                                Some("[B] Back")
                            );
                        }
                    }
                }
                if expected_mode == "Sent" {
                    let expected_indices: Vec<_> = vault
                        .history()
                        .unwrap()
                        .iter()
                        .enumerate()
                        .filter_map(|(index, record)| {
                            (record.direction == faction_client::mail_checkpoint::Direction::Sent
                                && group.is_none_or(|g| {
                                    record.address == vault.history().unwrap()[g].address
                                        && record.device == vault.history().unwrap()[g].device
                                })
                                && query.matches(&record.address, &record.subject, &record.body))
                            .then_some(index)
                        })
                        .rev()
                        .collect();
                    if list.eligible().iter().map(|e| e.index).collect::<Vec<_>>()
                        != expected_indices
                    {
                        failures.push(format!(
                            "{context}: wrong eligible records {:?}, expected {expected_indices:?}",
                            list.eligible()
                        ));
                    }
                    if expected.is_none()
                        && !frames.last().unwrap().contains(if conversation {
                            "No eligible retained records."
                        } else if query.active() {
                            "No matching retained records."
                        } else {
                            "No sent retained records."
                        })
                    {
                        failures.push(format!("{context}: missing truthful empty view"));
                    }
                }
                assert_eq!(query.active(), !text.is_empty());
                if query.active() {
                    assert!(query.matches(text, "", ""));
                }
                assert!(!output.contains("[LOCAL INBOX RECORD]"));
                assert!(!output.contains("Type read to acknowledge locally"));
                assert_eq!(std::fs::read(path.join("mail.fkv")).unwrap(), canonical);
                if conversation && let Some(index) = expected {
                    let parent = output.rsplit("[LOCAL CORRESPONDENT INBOX]").next().unwrap();
                    if !parent.contains(&format!("> {:02} ", index + 1)) {
                        failures.push(format!("{context}: Back lost canonical selection"));
                    }
                }
            }
        }
    }
    failures
}
