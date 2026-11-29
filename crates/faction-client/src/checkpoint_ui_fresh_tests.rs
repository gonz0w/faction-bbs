use super::*;
use faction_client::{mail_data::Data, mail_network::Settings};
use std::{
    fs,
    io::{Read, Write},
    os::unix::fs::PermissionsExt,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

fn terminal() -> (fs::File, LocalTerminal) {
    let (master, slave) = faction_client_pty::open(24, 40).unwrap();
    let saved = rustix::termios::tcgetattr(&slave).unwrap();
    let mut raw = saved.clone();
    raw.make_raw();
    rustix::termios::tcsetattr(&slave, rustix::termios::OptionalActions::Now, &raw).unwrap();
    (
        master.into(),
        LocalTerminal {
            input: slave.try_clone().unwrap().into(),
            output: slave.into(),
            saved,
        },
    )
}
#[test]
fn fresh_secret_input_expiry_is_checked_before_waiting_without_renewal() {
    let (_master, mut terminal) = terminal();
    let mut screen = Screen {
        term: &mut terminal,
        activity: Instant::now(),
        unicode: false,
    };
    let expired = Instant::now() - Duration::from_millis(1);
    assert_eq!(
        screen
            .fresh_line("Fresh secret: ", 128, true, expired)
            .unwrap_err()
            .kind(),
        io::ErrorKind::TimedOut
    );
}
#[test]
fn fresh_review_collects_two_owned_new_secrets_after_explicit_consent() {
    let before = rustix::process::getrlimit(rustix::process::Resource::Core);
    // Vault allocation permanently disables this process's core limits. Keep
    // native fixture work in a child, as the other checkpoint UI controls do.
    let child = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "checkpoint_ui::fresh_tests::fresh_review_consent_helper",
            "--ignored",
            "--nocapture",
            "--test-threads=1",
        ])
        .output()
        .unwrap();
    let after = rustix::process::getrlimit(rustix::process::Resource::Core);
    eprintln!("consent parent core: before={before:?}, after={after:?}");
    assert_eq!(
        (after.current, after.maximum),
        (before.current, before.maximum)
    );
    let output = String::from_utf8_lossy(&child.stdout);
    assert!(
        child.status.success() && output.contains("1 passed; 0 failed"),
        "owned consent helper did not run successfully: {output} {}",
        String::from_utf8_lossy(&child.stderr)
    );
}

#[test]
#[ignore = "owned subprocess helper, exercised by the fresh consent control"]
fn fresh_review_consent_helper() {
    let mut random = [0; 16];
    getrandom::fill(&mut random).unwrap();
    let root = std::env::temp_dir()
        .canonicalize()
        .unwrap()
        .join(format!("faction403-consent-OWNED-{}", hex(&random)));
    fs::create_dir(&root).unwrap();
    fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).unwrap();
    fs::write(root.join("OWNED"), b"Owned synthetic consent test\n").unwrap();
    let time = now().unwrap();
    let path = root.join("vault");
    let (mut vault, _) = CheckpointVault::create(
        Store::at(&path, true).unwrap(),
        Data::new("alice@home.test".into()).unwrap(),
        b"foreground unlock secret",
        101,
        time,
    )
    .unwrap();
    let peer = faction_omemo::Device::fresh().unwrap();
    let identity = peer.bundle().unwrap().identity;
    vault
        .enroll(
            "bob@away.test",
            202,
            &format!("ed25519:{}", hex(&identity)),
            time,
        )
        .unwrap();
    vault.enable_archive(time).unwrap();
    let ca = root.join("ca");
    fs::write(&ca, b"owned synthetic CA input").unwrap();
    fs::set_permissions(&ca, fs::Permissions::from_mode(0o600)).unwrap();
    let config = root.join("home.toml");
    fs::write(&config,format!("version=1\naccount='alice@home.test'\nendpoint='127.0.0.1:9'\ndomain='home.test'\nca='{}'\npin='{}'\n",ca.display(),"00".repeat(32))).unwrap();
    fs::set_permissions(&config, fs::Permissions::from_mode(0o600)).unwrap();
    let settings = Settings::load(&config).unwrap();
    for unicode in [false, true] {
        let (mut master, mut terminal) = terminal();
        crate::transport::nonblock(&master).unwrap();
        let captured = Arc::new(Mutex::new(Vec::new()));
        let capture = captured.clone();
        let finished = Arc::new(AtomicBool::new(false));
        let done = finished.clone();
        let first_secret = Arc::new(Mutex::new(None));
        let first = first_secret.clone();
        let driver = std::thread::spawn(move || {
            let script = [
                (
                    "Type start for 120-second fresh checks: ",
                    b"start\r".as_slice(),
                ),
                (
                    "Fresh worker checkpoint passphrase (hidden): ",
                    b"new worker secret\r".as_slice(),
                ),
                (
                    "Fresh home password (hidden): ",
                    b"new home secret\r".as_slice(),
                ),
            ];
            let mut stage = 0;
            let mut offset = 0;
            let limit = Instant::now() + Duration::from_secs(10);
            while !done.load(Ordering::Acquire) {
                assert!(Instant::now() < limit, "consent driver timed out");
                let mut bytes = [0; 4096];
                match master.read(&mut bytes) {
                    Ok(n) if n > 0 => {
                        let mut all = capture.lock().unwrap();
                        all.extend_from_slice(&bytes[..n]);
                        if stage < script.len() {
                            let text = String::from_utf8_lossy(&all);
                            if let Some(at) = text[offset..].find(script[stage].0) {
                                offset += at + script[stage].0.len();
                                if stage == 1 {
                                    *first.lock().unwrap() = Some(Instant::now());
                                }
                                master.write_all(script[stage].1).unwrap();
                                stage += 1;
                            }
                        }
                    }
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(1))
                    }
                    _ => break,
                }
            }
            assert_eq!(stage, script.len());
        });
        let before = Instant::now();
        let request = {
            let mut screen = Screen {
                term: &mut terminal,
                activity: Instant::now(),
                unicode,
            };
            screen
                .fresh_request(&vault, &settings, &path, &config)
                .unwrap()
                .unwrap()
        };
        finished.store(true, Ordering::Release);
        driver.join().unwrap();
        assert!(request.consent_at >= before);
        assert!(request.consent_at <= first_secret.lock().unwrap().unwrap());
        assert_eq!(&*request.checkpoint_password, b"new worker secret");
        assert_eq!(request.home_password.as_str(), "new home secret");
        assert_eq!(request.reviewed.home(), "alice@home.test");
        assert_eq!(request.reviewed.peer().address, "bob@away.test");
        let bytes = captured.lock().unwrap();
        let text = String::from_utf8_lossy(&bytes);
        for marker in [
            "alice@home.test",
            "bob@away.test",
            "120",
            "four",
            "background",
            "cooperative",
        ] {
            assert!(text.contains(marker), "missing disclosure {marker}");
        }
        assert!(
            !text.contains("new worker secret")
                && !text.contains("new home secret")
                && !text.contains("foreground unlock secret")
        );
        drop(request);
        drop(terminal);
    }
    drop(vault);
    fs::remove_dir_all(root).unwrap();
}
