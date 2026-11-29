//! Actual client loop/private UI/worker, owned simulated SSH child and real TLS.
use super::*;
use faction_client::{
    mail_checkpoint::CheckpointVault,
    mail_data::{Data, hex},
    mail_vault::Store,
};
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    process::{Command, Stdio},
    time::{SystemTime, UNIX_EPOCH},
};
const PASS: &str = "owned fresh-visit checkpoint secret";
const MARKER: &[u8] = b"Owned issue356 foreground conversation fixture\n";
fn epoch() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs()
}
fn seed(root: &Path) {
    let time = epoch();
    let (mut alice, _) = CheckpointVault::create(
        Store::at(&root.join("sender"), true).unwrap(),
        Data::new("alice@home.test".into()).unwrap(),
        PASS.as_bytes(),
        101,
        time,
    )
    .unwrap();
    let (mut bob, _) = CheckpointVault::create(
        Store::at(&root.join("receiver"), true).unwrap(),
        Data::new("bob@away.test".into()).unwrap(),
        PASS.as_bytes(),
        202,
        time,
    )
    .unwrap();
    let a = alice.bundle().unwrap();
    let b = bob.bundle().unwrap();
    alice
        .enroll(
            "bob@away.test",
            202,
            &format!("ed25519:{}", hex(&b.identity)),
            time,
        )
        .unwrap();
    bob.enroll(
        "alice@home.test",
        101,
        &format!("ed25519:{}", hex(&a.identity)),
        time,
    )
    .unwrap();
    alice.enable_archive(time).unwrap();
    bob.enable_archive(time).unwrap();
    bob.enable_read_tracking().unwrap();
    alice.start(&b, time).unwrap();
    let bootstrap = alice
        .queue(
            [1; 16],
            "owned bootstrap",
            "private bootstrap body",
            time,
            time,
        )
        .unwrap();
    let mut wire = bootstrap.clone();
    wire.sent_at = 0;
    bob.receive_archive(
        &bob.archive_checkpoint(time).unwrap(),
        "fixture1-1",
        &wire,
        time,
    )
    .unwrap();
    let id = bob.history().unwrap()[0].received_id().unwrap();
    bob.mark_read(0, id).unwrap();
    let reply = bob
        .queue(
            [2; 16],
            "owned pending reply",
            "private pending body",
            time,
            time,
        )
        .unwrap();
    let mut wire = reply.clone();
    wire.sent_at = 0;
    alice.receive_network(&wire, time).unwrap();
    let fresh = alice
        .queue(
            [3; 16],
            "owned fresh arrival",
            "private fresh body",
            time,
            time,
        )
        .unwrap();
    for (name, wire, operation) in [
        ("bootstrap.xml", bootstrap, [1; 16]),
        ("reply.xml", reply, [2; 16]),
        ("fresh.xml", fresh, [3; 16]),
    ] {
        let mut bytes = Vec::new();
        faction_client::mail_wire::message(&wire, operation)
            .unwrap()
            .write_to(&mut bytes)
            .unwrap();
        fs::write(root.join(name), bytes).unwrap();
        fs::set_permissions(root.join(name), fs::Permissions::from_mode(0o600)).unwrap();
    }
}
fn client_fixture(root: &Path, mode: &str) {
    let mut terminal = Terminal::start().unwrap();
    let size = termios::tcgetwinsize(&terminal.input).unwrap();
    let (master, slave) = faction_client_pty::open(size.ws_row, size.ws_col).unwrap();
    let mut raw = termios::tcgetattr(&slave).unwrap();
    raw.make_raw();
    termios::tcsetattr(&slave, OptionalActions::Now, &raw).unwrap();
    let slave = File::from(slave);
    let child = Command::new("python3")
        .args([
            "-u",
            root.join("board.py").to_str().unwrap(),
            root.to_str().unwrap(),
            mode,
        ])
        .stdin(Stdio::from(slave.try_clone().unwrap()))
        .stdout(Stdio::from(slave.try_clone().unwrap()))
        .stderr(Stdio::from(
            fs::File::create(root.join("board.stderr")).unwrap(),
        ))
        .spawn()
        .unwrap();
    drop(slave);
    let master = File::from(master);
    transport::nonblock(&master).unwrap();
    let remote = Remote::owned_child(child, master);
    let profile = Profile {
        host: "owned.invalid".into(),
        port: 9,
        file_host: "owned.invalid".into(),
        file_port: 9,
        identity: root.join("unused-key"),
        public_key: String::new(),
        known_hosts: root.join("unused-hosts"),
        experimental_terminal: None,
    };
    let paths = launcher::HomeMail {
        store: root.join("receiver"),
        config: root.join("receiver.toml"),
    };
    let home = visit_mail::Home {
        paths: &paths,
        unicode: mode == "unicode",
        provider_profile: None,
    };
    let mut fresh = visit_mail::FreshChecks::default();
    session_with_remote(
        &mut terminal,
        &profile,
        VisitOptions {
            graphics: false,
            boards: true,
            experimental: mode != "default",
        },
        &Travel::default(),
        Some(&home),
        &mut fresh,
        remote,
    )
    .unwrap();
    let blocked_at_picker = fresh.blocks_foreground();
    terminal.print("OWNED PICKER CONTINUATION\r\n").unwrap();
    fs::write(root.join("picker-continuation.json"),format!("{{\"worker_owner_retained_or_completed\":true,\"foreground_blocked_if_owner_remains\":{blocked_at_picker},\"blocking_join\":false}}\n")).unwrap();
    fresh.stop(faction_client::mail_watch::StopReason::Departure);
    let until = Instant::now() + Duration::from_secs(2);
    while fresh.blocks_foreground() {
        assert!(
            Instant::now() < until,
            "worker did not complete after controlled home released"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    let vault = CheckpointVault::unlock(
        Store::at(&paths.store, false).unwrap(),
        PASS.as_bytes(),
        false,
    )
    .unwrap();
    let summary = vault.read_summary().unwrap();
    let received = vault
        .history()
        .unwrap()
        .iter()
        .filter(|row| row.direction == faction_client::mail_checkpoint::Direction::Received)
        .count();
    // A separately declared cancellation phase stops before authenticated fin.
    // Keep the original receive-positive oracle intact for ordinary runs.
    let cancelled =
        std::env::var_os("FACTION403_CANCEL_BEFORE_FIN").is_some_and(|value| value == "1");
    let changed = matches!(mode, "classic" | "unicode") && !cancelled;
    assert_eq!(summary.retained, if changed { 3 } else { 2 });
    assert_eq!(summary.pending, 1);
    assert_eq!(received, if changed { 2 } else { 1 });
    assert_eq!(summary.unread, Some(usize::from(changed)));
    if cancelled {
        assert_eq!(
            vault.archive_checkpoint(epoch()).unwrap().after.as_deref(),
            Some("fixture1-1")
        );
        assert_eq!(
            vault
                .inspect_outbox()
                .unwrap()
                .iter()
                .map(|item| item.operation)
                .collect::<Vec<_>>(),
            vec![[2; 16]]
        );
        let received_id = vault.history().unwrap()[0].received_id().unwrap();
        assert_eq!(vault.received_read(0, received_id).unwrap(), Some(true));
    }
    if changed {
        assert!(
            vault
                .history()
                .unwrap()
                .iter()
                .any(|row| row.subject.as_str() == "owned fresh arrival"
                    && row.body.as_str() == "private fresh body")
        );
    }
    fs::write(root.join("canonical-after.json"),format!("{{\"retained\":{},\"pending\":{},\"received\":{},\"fresh_manual_unlock_after_completion\":true}}\n",summary.retained,summary.pending,received)).unwrap();
    drop(vault);
    drop(terminal);
}
#[test]
fn fresh_same_child_pty_tls() {
    if let (Some(root), Some(mode)) = (
        std::env::var_os("FACTION403_OWNED_ROOT"),
        std::env::var_os("FACTION403_MODE"),
    ) {
        let root = PathBuf::from(root);
        assert_eq!(fs::read(root.join("OWNED")).unwrap(), MARKER);
        client_fixture(&root, mode.to_str().unwrap());
        return;
    }
    let before = rustix::process::getrlimit(rustix::process::Resource::Core);
    // Isolate the entire fixture, including native seeding in its coordinator.
    // Python still enters this public test's owned-root dispatch above.
    let child = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "fresh_visit_tests::fresh_same_child_pty_tls_helper",
            "--ignored",
            "--nocapture",
            "--test-threads=1",
        ])
        .output()
        .unwrap();
    let after = rustix::process::getrlimit(rustix::process::Resource::Core);
    eprintln!("visit parent core: before={before:?}, after={after:?}");
    assert_eq!(
        (after.current, after.maximum),
        (before.current, before.maximum)
    );
    let output = String::from_utf8_lossy(&child.stdout);
    assert!(
        child.status.success() && output.contains("1 passed; 0 failed"),
        "owned visit helper did not run successfully: {output} {}",
        String::from_utf8_lossy(&child.stderr)
    );
}

#[test]
#[ignore = "owned subprocess helper, exercised by the fresh visit control"]
fn fresh_same_child_pty_tls_helper() {
    let preserve = std::env::var_os("FACTION403_EVIDENCE_DIR").map(PathBuf::from);
    let parent = preserve
        .clone()
        .unwrap_or_else(|| std::env::temp_dir().canonicalize().unwrap());
    let mut random = [0; 16];
    getrandom::fill(&mut random).unwrap();
    let base = parent.join(format!("fresh-visit-OWNED-{}", hex(&random)));
    fs::create_dir(&base).unwrap();
    fs::set_permissions(&base, fs::Permissions::from_mode(0o700)).unwrap();
    let cancel_phase =
        std::env::var_os("FACTION403_CANCEL_PHASE").is_some_and(|value| value == "1");
    let modes: &[&str] = if cancel_phase {
        &["classic", "unicode"]
    } else {
        &[
            "classic",
            "unicode",
            "admission-failure",
            "unsupported",
            "default",
        ]
    };
    for mode in modes {
        let root = base.join(mode);
        fs::create_dir(&root).unwrap();
        fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).unwrap();
        fs::write(root.join("OWNED"), MARKER).unwrap();
        seed(&root);
        let runner = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/probe_fresh_visit.py");
        let mut command = Command::new("python3");
        command
            .arg(runner)
            .arg("--owned-root")
            .arg(&root)
            .arg("--test-executable")
            .arg(std::env::current_exe().unwrap())
            .arg("--mode")
            .arg(mode);
        if cancel_phase {
            command.arg("--cancel-before-fin");
        }
        let result = command.output().unwrap();
        fs::write(root.join("runner.stdout"), &result.stdout).unwrap();
        fs::write(root.join("runner.stderr"), &result.stderr).unwrap();
        assert!(
            result.status.success(),
            "owned {mode} journey failed; evidence {}",
            root.display()
        );
    }
    if preserve.is_none() {
        fs::remove_dir_all(base).unwrap();
    }
}
