use super::*;
use crate::{mail_data::Data, mail_vault::Store};
use std::{fs, os::unix::fs::PermissionsExt, sync::Condvar};

const PASS: &[u8] = b"owned synthetic worker passphrase";
const NOW: u64 = 1_795_968_000;

struct Owned(PathBuf);
impl Owned {
    fn new() -> Self {
        let path = std::env::temp_dir().canonicalize().unwrap().join(format!(
            "faction401-worker-{}",
            crate::mail_data::hex(&crate::mail_vault::random::<16>().unwrap())
        ));
        fs::create_dir(&path).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
        fs::write(path.join("OWNED"), b"Owned issue401 worker tests\n").unwrap();
        Self(path)
    }
    fn settings(&self) -> PathBuf {
        let ca = self.0.join("ca.pem");
        fs::write(&ca, b"synthetic public CA placeholder").unwrap();
        fs::set_permissions(&ca, fs::Permissions::from_mode(0o600)).unwrap();
        let path = self.0.join("home.toml");
        fs::write(&path, format!("version=1\naccount='bob@away.test'\nendpoint='127.0.0.1:9'\ndomain='away.test'\nca='{}'\npin='{}'\n",ca.display(), "12".repeat(32))).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        path
    }
    fn request(&self, clock: &FakeClock) -> StartRequest {
        let (mut vault, recovery) = CheckpointVault::create(
            Store::at(&self.0.join("store"), true).unwrap(),
            Data::new("bob@away.test".into()).unwrap(),
            PASS,
            202,
            NOW,
        )
        .unwrap();
        fs::write(self.0.join("recovery"), *recovery).unwrap();
        fs::set_permissions(self.0.join("recovery"), fs::Permissions::from_mode(0o600)).unwrap();
        // This public identity comes from another real native checkpoint.
        let peer = CheckpointVault::create(
            Store::at(&self.0.join("peer"), true).unwrap(),
            Data::new("alice@home.test".into()).unwrap(),
            PASS,
            101,
            NOW,
        )
        .unwrap()
        .0;
        let identity = *peer.inspection().unwrap().identity;
        vault
            .enroll(
                "alice@home.test",
                101,
                &format!("ed25519:{}", crate::mail_data::hex(&identity)),
                NOW,
            )
            .unwrap();
        vault.enable_archive(NOW).unwrap();
        vault.enable_read_tracking().unwrap();
        let config_path = self.settings();
        let settings = Settings::load(&config_path).unwrap();
        let reviewed = ReviewedBinding::capture(&vault, &settings, NOW).unwrap();
        StartRequest {
            consent_at: clock.origin,
            store_path: self.0.join("store"),
            config_path,
            reviewed,
            checkpoint_password: Zeroizing::new(PASS.to_vec()),
            home_password: Zeroizing::new("owned synthetic home password".into()),
        }
    }
}
impl Drop for Owned {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

struct FakeClock {
    origin: Instant,
    elapsed: Mutex<Duration>,
    epoch: std::sync::atomic::AtomicU64,
}
impl FakeClock {
    fn new() -> Self {
        Self {
            origin: Instant::now(),
            elapsed: Mutex::new(Duration::ZERO),
            epoch: std::sync::atomic::AtomicU64::new(NOW),
        }
    }
    fn set(&self, seconds: u64) {
        *self.elapsed.lock().unwrap() = Duration::from_secs(seconds);
    }
}
impl Clock for FakeClock {
    fn now(&self) -> Instant {
        self.origin + *self.elapsed.lock().unwrap()
    }
    fn epoch(&self) -> io::Result<u64> {
        Ok(self.epoch.load(Ordering::Acquire) + self.elapsed.lock().unwrap().as_secs())
    }
}

#[derive(Default)]
pub(super) struct Gate {
    state: Mutex<(bool, bool)>,
    changed: Condvar,
}
impl Gate {
    pub(super) fn enter(&self) {
        let mut state = self.state.lock().unwrap();
        state.0 = true;
        self.changed.notify_all();
        while !state.1 {
            state = self.changed.wait(state).unwrap();
        }
    }
    fn entered(&self) {
        let state = self.state.lock().unwrap();
        let (state, timeout) = self
            .changed
            .wait_timeout_while(state, Duration::from_secs(5), |s| !s.0)
            .unwrap();
        assert!(
            !timeout.timed_out() && state.0,
            "worker never reached owned gate"
        );
    }
    fn release(&self) {
        self.state.lock().unwrap().1 = true;
        self.changed.notify_all();
    }
}
// Even a failed assertion releases the owned gates and reaps the worker. Tests
// must never leave an unlock/native thread detached against a deleted fixture.
struct Running {
    worker: WatchController,
    gates: Vec<Arc<Gate>>,
}
impl Drop for Running {
    fn drop(&mut self) {
        self.worker.request_stop(StopReason::LocalStop);
        for gate in &self.gates {
            gate.release();
        }
        let deadline = Instant::now() + Duration::from_secs(10);
        while !self.worker.is_finished() && Instant::now() < deadline {
            std::thread::yield_now();
        }
        assert!(self.worker.reap().is_some(), "owned worker did not finish");
    }
}
fn wait(worker: &mut WatchController, predicate: impl Fn(Snapshot) -> bool) -> Snapshot {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let snapshot = worker.snapshot();
        if predicate(snapshot) {
            return snapshot;
        }
        assert!(
            Instant::now() < deadline,
            "worker state did not progress: {snapshot:?}"
        );
        std::thread::yield_now();
    }
}

#[test]
fn thirty_second_windows_skip_elapsed_slots_and_never_burst() {
    let origin = Instant::now();
    let mut schedule = Schedule::new(origin);
    assert!(schedule.claim(origin + Duration::from_secs(17)));
    assert!(!schedule.claim(origin + Duration::from_secs(30)));
    assert!(!schedule.claim(origin + Duration::from_secs(46)));
    assert!(schedule.claim(origin + Duration::from_secs(47)));
    assert!(!schedule.claim(origin + Duration::from_secs(60)));
    assert!(schedule.claim(origin + Duration::from_secs(77)));
    assert!(schedule.claim(origin + Duration::from_secs(107)));
    assert!(!schedule.claim(origin + Duration::from_secs(119)));
    assert!(!schedule.claim(origin + Duration::from_secs(120)));
    assert_eq!(schedule.attempts, 4);
    let mut delayed = Schedule::new(origin);
    assert!(delayed.claim(origin + Duration::from_secs(61)));
    assert!(!delayed.claim(origin + Duration::from_secs(89)));
    assert!(delayed.claim(origin + Duration::from_secs(91)));
    assert_eq!(delayed.attempts, 2);
    let mut expired = Schedule::new(origin);
    assert!(!expired.claim(origin + Duration::from_secs(120)));
    assert_eq!(expired.attempts, 0);
}

#[test]
fn lease_expiry_cancels_an_inflight_wait_without_a_new_ten_second_budget() {
    use std::{future::Future, task::Poll};
    let clock = FakeClock::new();
    clock.set(119);
    let shared = Shared {
        snapshot: Mutex::new(Snapshot::initial()),
        activated: AtomicBool::new(true),
        stop: AtomicU8::new(0),
    };
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        let cancelled = cancellation(&shared, &clock, clock.origin);
        tokio::pin!(cancelled);
        // Prove it is pending before expiry, then advance only the owned clock.
        std::future::poll_fn(|cx| {
            assert!(cancelled.as_mut().poll(cx).is_pending());
            Poll::Ready(())
        })
        .await;
        clock.set(120);
        let reason = tokio::time::timeout(Duration::from_millis(250), cancelled)
            .await
            .unwrap();
        assert_eq!(reason, StopReason::Expired);
    });
}

#[test]
fn admission_and_cleanup_never_block_stop_snapshot_or_reap() {
    let owned = Owned::new();
    let clock = Arc::new(FakeClock::new());
    let request = owned.request(&clock);
    let admission = Arc::new(Gate::default());
    let exit = Arc::new(Gate::default());
    let worker = WatchController::start_with(
        request,
        clock,
        Hooks {
            before_unlock: Some(admission.clone()),
            before_exit: Some(exit.clone()),
        },
    )
    .unwrap();
    let mut running = Running {
        worker,
        gates: vec![admission.clone(), exit.clone()],
    };
    admission.entered();
    let marker = Instant::now();
    assert_eq!(running.worker.snapshot().status, Status::Admitting);
    assert!(running.worker.activate().is_err());
    running.worker.request_stop(StopReason::ForegroundEntry);
    assert_eq!(running.worker.snapshot().status, Status::Stopping);
    assert!(running.worker.reap().is_none());
    assert!(running.worker.is_alive());
    assert!(marker.elapsed() < Duration::from_millis(100));
    admission.release();
    exit.entered();
    // The result may be computed, but a live worker still owns its inputs.
    assert_eq!(running.worker.snapshot().status, Status::Stopping);
    assert!(running.worker.reap().is_none());
    exit.release();
    wait(&mut running.worker, |s| s.status == Status::Finished);
}

#[test]
fn ready_is_not_activation_and_expiry_consumes_setup_budget() {
    let owned = Owned::new();
    let clock = Arc::new(FakeClock::new());
    let request = owned.request(&clock);
    let worker = WatchController::start_with(request, clock.clone(), Hooks::default()).unwrap();
    let mut running = Running {
        worker,
        gates: vec![],
    };
    let ready = wait(&mut running.worker, |s| s.status == Status::Ready);
    assert_eq!(ready.attempts, 0);
    assert_eq!(ready.summary.unwrap().unread, Some(0));
    assert!(Store::at(&owned.0.join("store"), false).is_err());
    // snapshot never waits even if the publisher currently owns the lock.
    let shared = running.worker.shared.clone();
    let guard = shared.snapshot.lock().unwrap();
    let start = Instant::now();
    assert_eq!(running.worker.snapshot().attempts, 0);
    assert!(start.elapsed() < Duration::from_millis(100));
    drop(guard);
    clock.set(120);
    running.worker.wake();
    let final_state = wait(&mut running.worker, |s| s.status == Status::Finished);
    assert_eq!(final_state.reason, Some(StopReason::Expired));
    assert_eq!(final_state.attempts, 0);
    assert!(running.worker.activate().is_err());
}

#[test]
fn changed_binding_and_complete_transport_are_rejected_before_authentication() {
    for field in [
        "home",
        "device",
        "peer-address",
        "peer-device",
        "peer-identity",
        "local-identity",
        "endpoint",
        "ca",
        "pin",
    ] {
        let owned = Owned::new();
        let clock = Arc::new(FakeClock::new());
        let mut request = owned.request(&clock);
        match field {
            "home" => request.reviewed.home = "mallory@away.test".into(),
            "device" => request.reviewed.local_device += 1,
            "peer-address" => request.reviewed.peer.address = "mallory@home.test".into(),
            "peer-device" => request.reviewed.peer.device += 1,
            "peer-identity" => request.reviewed.peer.identity[0] ^= 1,
            "local-identity" => request.reviewed.local_identity[0] ^= 1,
            "endpoint" => {
                let raw = fs::read_to_string(&request.config_path).unwrap();
                fs::write(
                    &request.config_path,
                    raw.replace("127.0.0.1:9", "127.0.0.1:19"),
                )
                .unwrap();
            }
            "ca" => fs::write(owned.0.join("ca.pem"), b"changed public CA bytes").unwrap(),
            "pin" => {
                let raw = fs::read_to_string(&request.config_path).unwrap();
                fs::write(
                    &request.config_path,
                    raw.replace(&"12".repeat(32), &"34".repeat(32)),
                )
                .unwrap();
            }
            _ => unreachable!(),
        }
        let worker = WatchController::start_with(request, clock, Hooks::default()).unwrap();
        let mut running = Running {
            worker,
            gates: vec![],
        };
        let snapshot = wait(&mut running.worker, |s| s.status == Status::Finished);
        assert_eq!(snapshot.error, Some(Failure::Binding), "{field}");
        assert_eq!(snapshot.attempts, 0);
    }
}

#[test]
fn changed_transport_after_ready_is_not_authenticated_on_activation() {
    let owned = Owned::new();
    let clock = Arc::new(FakeClock::new());
    let request = owned.request(&clock);
    let config = request.config_path.clone();
    let worker = WatchController::start_with(request, clock, Hooks::default()).unwrap();
    let mut running = Running {
        worker,
        gates: vec![],
    };
    wait(&mut running.worker, |s| s.status == Status::Ready);
    let raw = fs::read_to_string(&config).unwrap();
    fs::write(config, raw.replace("127.0.0.1:9", "127.0.0.1:19")).unwrap();
    running.worker.activate().unwrap();
    let snapshot = wait(&mut running.worker, |s| s.status == Status::Finished);
    assert_eq!(snapshot.error, Some(Failure::Binding));
    assert_eq!(snapshot.attempts, 0);
}

#[test]
fn already_expired_and_revoked_or_full_stores_never_become_ready() {
    for variant in [
        "lease-expired",
        "protocol-expired",
        "revoked",
        "history-only",
        "full",
        "wrong-password",
    ] {
        let owned = Owned::new();
        let clock = Arc::new(FakeClock::new());
        let mut request = owned.request(&clock);
        match variant {
            "lease-expired" => clock.set(120),
            "protocol-expired" => clock.epoch.store(
                NOW + crate::mail_checkpoint::SESSION_AGE + 1,
                Ordering::Release,
            ),
            "revoked" => {
                let mut vault = CheckpointVault::unlock(
                    Store::at(&request.store_path, false).unwrap(),
                    PASS,
                    false,
                )
                .unwrap();
                vault.revoke().unwrap();
            }
            "history-only" => {
                let key = Zeroizing::new(fs::read(owned.0.join("recovery")).unwrap());
                let _vault = CheckpointVault::unlock(
                    Store::at(&request.store_path, false).unwrap(),
                    &key,
                    true,
                )
                .unwrap();
            }
            "full" => {
                // A full outbox is an existing preflight refusal; no relaxation for receives.
                let mut vault = CheckpointVault::unlock(
                    Store::at(&request.store_path, false).unwrap(),
                    PASS,
                    false,
                )
                .unwrap();
                let peer = CheckpointVault::unlock(
                    Store::at(&owned.0.join("peer"), false).unwrap(),
                    PASS,
                    false,
                )
                .unwrap();
                vault.start(&peer.bundle().unwrap(), NOW).unwrap();
                for index in 0..8 {
                    vault
                        .queue(
                            [index + 1; 16],
                            "bounded subject",
                            "owned fixture body",
                            NOW,
                            NOW,
                        )
                        .unwrap();
                }
            }
            "wrong-password" => {
                request.checkpoint_password =
                    Zeroizing::new(b"incorrect worker passphrase".to_vec())
            }
            _ => unreachable!(),
        }
        let worker = WatchController::start_with(request, clock, Hooks::default()).unwrap();
        let mut running = Running {
            worker,
            gates: vec![],
        };
        let snapshot = wait(&mut running.worker, |s| s.status == Status::Finished);
        assert_eq!(snapshot.attempts, 0, "{variant}");
        assert!(
            snapshot.error.is_some() || snapshot.reason == Some(StopReason::Expired),
            "{variant}"
        );
    }
}
