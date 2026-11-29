//! Explicit experimental device-local receive lease. No terminal/SSH handles,
//! native objects or live sessions cross the worker boundary.
use crate::{
    mail_checkpoint::{CheckpointVault, ReadSummary},
    mail_data::invalid,
    mail_network::{self, Settings},
    mail_vault::Store,
};
use std::{
    io,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU8, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use zeroize::Zeroizing;

const LEASE: Duration = Duration::from_secs(120);
const INTERVAL: Duration = Duration::from_secs(30);
const POLL: Duration = Duration::from_millis(25);

/// Inert verified peer metadata already disclosed by the trusted local console.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ReviewedPeer {
    pub address: String,
    pub device: u32,
    pub identity: [u8; 32],
}
/// Owned review binding, never an unlocked vault or a credential.
#[derive(Clone, Eq, PartialEq)]
pub struct ReviewedBinding {
    home: String,
    local_device: u32,
    local_identity: [u8; 32],
    peer: ReviewedPeer,
    transport: [u8; 32],
}
impl ReviewedBinding {
    pub fn capture(vault: &CheckpointVault, settings: &Settings, now: u64) -> io::Result<Self> {
        let state = vault.inspection()?;
        let peer = state.peer.ok_or_else(invalid)?;
        if vault.legacy()?.home != settings.account || peer.revoked || state.history_only {
            return Err(invalid());
        }
        vault.archive_checkpoint(now)?;
        Ok(Self {
            home: settings.account.clone(),
            local_device: state.local_device,
            local_identity: *state.identity,
            peer: ReviewedPeer {
                address: peer.address.to_owned(),
                device: peer.device,
                identity: *peer.identity,
            },
            transport: settings.transport_review_digest(),
        })
    }
    pub fn home(&self) -> &str {
        &self.home
    }
    pub fn local_device(&self) -> u32 {
        self.local_device
    }
    pub fn peer(&self) -> &ReviewedPeer {
        &self.peer
    }
    fn check(&self, vault: &CheckpointVault, settings: &Settings, now: u64) -> Result<(), Failure> {
        let state = vault.inspection().map_err(|_| Failure::State)?;
        let peer = state.peer.ok_or(Failure::State)?;
        if vault.legacy().map_err(|_| Failure::State)?.home != self.home
            || settings.account != self.home
            || state.local_device != self.local_device
            || *state.identity != self.local_identity
            || peer.address != self.peer.address
            || peer.device != self.peer.device
            || *peer.identity != self.peer.identity
            || settings.transport_review_digest() != self.transport
        {
            return Err(Failure::Binding);
        }
        vault.archive_checkpoint(now).map_err(|_| Failure::State)?;
        Ok(())
    }
}

/// Final consent is captured before setup. No Debug implementation: both
/// passwords are owned zeroizing buffers, never logs/config/argv/environment.
pub struct StartRequest {
    pub consent_at: Instant,
    pub store_path: PathBuf,
    pub config_path: PathBuf,
    pub reviewed: ReviewedBinding,
    pub checkpoint_password: Zeroizing<Vec<u8>>,
    pub home_password: Zeroizing<String>,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Status {
    Admitting,
    Ready,
    Active,
    Stopping,
    Finished,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StopReason {
    LocalStop,
    Departure,
    ForegroundEntry,
    Expired,
    AttemptsComplete,
    Error,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Failure {
    Configuration,
    Unlock,
    Binding,
    State,
    Runtime,
    Network(mail_network::Error),
    WorkerPanicked,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ActivateError {
    NotReady,
    AlreadyActive,
}
/// One coalesced generic local snapshot. No history, peer, cursor or native state.
/// Counts describe retained device state; None never means a fresh empty inbox.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Snapshot {
    pub status: Status,
    pub attempts: u8,
    pub newly_retained: usize,
    pub summary: Option<ReadSummary>,
    pub last_success: Option<Duration>,
    pub reason: Option<StopReason>,
    pub error: Option<Failure>,
}
impl Snapshot {
    fn initial() -> Self {
        Self {
            status: Status::Admitting,
            attempts: 0,
            newly_retained: 0,
            summary: None,
            last_success: None,
            reason: None,
            error: None,
        }
    }
}
struct Shared {
    snapshot: Mutex<Snapshot>,
    activated: AtomicBool,
    stop: AtomicU8,
}
impl Shared {
    fn publish(&self, snapshot: Snapshot) {
        // Only the worker takes a blocking lock. Readers always use try_lock.
        if let Ok(mut current) = self.snapshot.lock() {
            *current = snapshot;
        }
    }
    fn stop_reason(&self) -> Option<StopReason> {
        match self.stop.load(Ordering::Acquire) {
            0 => None,
            1 => Some(StopReason::Departure),
            2 => Some(StopReason::ForegroundEntry),
            _ => Some(StopReason::LocalStop),
        }
    }
}
trait Clock: Send + Sync {
    fn now(&self) -> Instant;
    fn epoch(&self) -> io::Result<u64>;
}
struct SystemClock;
impl Clock for SystemClock {
    fn now(&self) -> Instant {
        Instant::now()
    }
    fn epoch(&self) -> io::Result<u64> {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .map_err(|_| invalid())
    }
}
#[derive(Default)]
struct Hooks {
    #[cfg(test)]
    before_unlock: Option<Arc<tests::Gate>>,
    #[cfg(test)]
    before_exit: Option<Arc<tests::Gate>>,
}
impl Hooks {
    fn admission(&self) {
        #[cfg(test)]
        if let Some(gate) = &self.before_unlock {
            gate.enter();
        }
    }
    fn exit(&self) {
        #[cfg(test)]
        if let Some(gate) = &self.before_exit {
            gate.enter();
        }
    }
}

/// The caller retains this owner through actual completion, including departure
/// and foreground entry. Stop does not free its slot or permit another unlock.
/// Never discard a live owner during a continuing process/visit transition.
pub struct WatchController {
    handle: Option<JoinHandle<Snapshot>>,
    shared: Arc<Shared>,
    cached: Snapshot,
    clock: Arc<dyn Clock>,
    consent_at: Instant,
}
impl WatchController {
    pub fn start(request: StartRequest) -> io::Result<Self> {
        Self::start_with(request, Arc::new(SystemClock), Hooks::default())
    }
    fn start_with(request: StartRequest, clock: Arc<dyn Clock>, hooks: Hooks) -> io::Result<Self> {
        let cached = Snapshot::initial();
        let shared = Arc::new(Shared {
            snapshot: Mutex::new(cached),
            activated: AtomicBool::new(false),
            stop: AtomicU8::new(0),
        });
        let worker_shared = shared.clone();
        let worker_clock = clock.clone();
        let consent_at = request.consent_at;
        let handle = thread::Builder::new()
            .name("faction-mail-receive".into())
            .spawn(move || {
                let mut result = Snapshot::initial();
                match worker(
                    request,
                    &worker_shared,
                    worker_clock.as_ref(),
                    &hooks,
                    &mut result,
                ) {
                    Ok(reason) => result.reason = Some(reason),
                    Err(error) => {
                        result.reason = Some(StopReason::Error);
                        result.error = Some(error);
                    }
                }
                // worker() has dropped vault, runtime and owned password buffers.
                // This publication alone is NOT proof the thread has finished.
                result.status = Status::Finished;
                worker_shared.publish(result);
                hooks.exit();
                result
            })?;
        Ok(Self {
            handle: Some(handle),
            shared,
            cached,
            clock,
            consent_at,
        })
    }
    /// Called only after the caller validates its same-SSH return/handoff.
    /// Admission alone can never make a connection or renew the authorization.
    pub fn activate(&mut self) -> Result<(), ActivateError> {
        if self.shared.activated.load(Ordering::Acquire) {
            return Err(ActivateError::AlreadyActive);
        }
        if self.snapshot().status != Status::Ready
            || stopped(&self.shared, self.clock.as_ref(), self.consent_at).is_some()
        {
            return Err(ActivateError::NotReady);
        }
        self.shared.activated.store(true, Ordering::Release);
        self.wake();
        Ok(())
    }
    /// Nonblocking cooperative request. Already-started native/OS work can delay
    /// cleanup; no hard erasure or preemptive cancellation is promised.
    pub fn request_stop(&self, reason: StopReason) {
        let code = match reason {
            StopReason::Departure => 1,
            StopReason::ForegroundEntry => 2,
            _ => 3,
        };
        let _ = self
            .shared
            .stop
            .compare_exchange(0, code, Ordering::AcqRel, Ordering::Acquire);
        self.wake();
    }
    fn wake(&self) {
        if let Some(handle) = &self.handle {
            handle.thread().unpark();
        }
    }
    pub fn is_finished(&self) -> bool {
        self.handle.as_ref().is_none_or(JoinHandle::is_finished)
    }
    pub fn is_alive(&self) -> bool {
        !self.is_finished()
    }
    /// try_lock keeps the SSH loop independent of the worker publisher. A stale
    /// snapshot may delay a notice, but never claims cleanup before thread exit.
    pub fn snapshot(&mut self) -> Snapshot {
        if let Ok(current) = self.shared.snapshot.try_lock() {
            self.cached = *current;
        }
        let mut visible = self.cached;
        if self.is_alive() {
            if self.shared.stop_reason().is_some() || visible.status == Status::Finished {
                visible.status = Status::Stopping;
            }
        } else if visible.status != Status::Finished {
            visible.status = Status::Finished;
            visible.reason = Some(StopReason::Error);
            visible.error = Some(Failure::WorkerPanicked);
        }
        visible
    }
    /// Join only an already-finished worker. None means no completed handle was
    /// reaped; the caller must keep the owner while is_alive() is true.
    pub fn reap(&mut self) -> Option<Snapshot> {
        if self
            .handle
            .as_ref()
            .is_none_or(|handle| !handle.is_finished())
        {
            return None;
        }
        let handle = self.handle.take()?;
        self.cached = handle.join().unwrap_or_else(|_| {
            let mut snapshot = self.cached;
            snapshot.status = Status::Finished;
            snapshot.reason = Some(StopReason::Error);
            snapshot.error = Some(Failure::WorkerPanicked);
            snapshot
        });
        Some(self.cached)
    }
}
impl Drop for WatchController {
    fn drop(&mut self) {
        self.request_stop(StopReason::Departure);
        // Normal process exit is not secure erasure. Continuing callers must
        // retain this owner; Drop never blocks the board on a live join.
        if self.is_finished() {
            let _ = self.reap();
        }
    }
}

struct Schedule {
    consent_at: Instant,
    last_slot: Option<u8>,
    last_start: Option<Instant>,
    attempts: u8,
}
impl Schedule {
    fn new(consent_at: Instant) -> Self {
        Self {
            consent_at,
            last_slot: None,
            last_start: None,
            attempts: 0,
        }
    }
    fn eligible(&self, now: Instant) -> bool {
        let Some(elapsed) = now.checked_duration_since(self.consent_at) else {
            return false;
        };
        if elapsed >= LEASE || self.attempts >= 4 {
            return false;
        }
        let slot = (elapsed.as_secs() / 30) as u8;
        if self.last_slot.is_some_and(|previous| slot <= previous)
            || self
                .last_start
                .is_some_and(|previous| now.saturating_duration_since(previous) < INTERVAL)
        {
            return false;
        }
        true
    }
    fn claim(&mut self, now: Instant) -> bool {
        if !self.eligible(now) {
            return false;
        }
        self.last_slot = Some((now.duration_since(self.consent_at).as_secs() / 30) as u8);
        self.last_start = Some(now);
        self.attempts += 1;
        true
    }
}
fn stopped(shared: &Shared, clock: &dyn Clock, consent_at: Instant) -> Option<StopReason> {
    shared.stop_reason().or_else(|| {
        let elapsed = clock.now().checked_duration_since(consent_at);
        if elapsed.is_none_or(|elapsed| elapsed >= LEASE) {
            Some(StopReason::Expired)
        } else {
            None
        }
    })
}
async fn cancellation(shared: &Shared, clock: &dyn Clock, consent_at: Instant) -> StopReason {
    loop {
        if let Some(reason) = stopped(shared, clock, consent_at) {
            return reason;
        }
        tokio::time::sleep(POLL).await;
    }
}
fn summary(vault: &CheckpointVault, baseline: usize, snapshot: &mut Snapshot) {
    snapshot.summary = vault.read_summary().ok();
    snapshot.newly_retained = snapshot
        .summary
        .map(|s| s.received.saturating_sub(baseline))
        .unwrap_or(0);
}
fn worker(
    request: StartRequest,
    shared: &Shared,
    clock: &dyn Clock,
    hooks: &Hooks,
    snapshot: &mut Snapshot,
) -> Result<StopReason, Failure> {
    let StartRequest {
        consent_at,
        store_path,
        config_path,
        reviewed,
        checkpoint_password,
        home_password,
    } = request;
    if let Some(reason) = stopped(shared, clock, consent_at) {
        return Ok(reason);
    }
    hooks.admission();
    if let Some(reason) = stopped(shared, clock, consent_at) {
        return Ok(reason);
    }
    let settings = Settings::load(&config_path).map_err(|_| Failure::Configuration)?;
    let store = Store::at(&store_path, false).map_err(|_| Failure::Unlock)?;
    let unlocked = CheckpointVault::unlock(store, &checkpoint_password, false);
    drop(checkpoint_password);
    let mut vault = unlocked.map_err(|_| Failure::Unlock)?;
    if let Some(reason) = stopped(shared, clock, consent_at) {
        return Ok(reason);
    }
    reviewed.check(
        &vault,
        &settings,
        clock.epoch().map_err(|_| Failure::State)?,
    )?;
    let baseline = vault.read_summary().map_err(|_| Failure::State)?.received;
    summary(&vault, baseline, snapshot);
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| Failure::Runtime)?;
    if let Some(reason) = stopped(shared, clock, consent_at) {
        return Ok(reason);
    }
    snapshot.status = Status::Ready;
    shared.publish(*snapshot);
    drop(settings);
    let mut schedule = Schedule::new(consent_at);
    loop {
        if let Some(reason) = stopped(shared, clock, consent_at) {
            return Ok(reason);
        }
        if !shared.activated.load(Ordering::Acquire) {
            thread::park_timeout(POLL);
            continue;
        }
        if !schedule.eligible(clock.now()) {
            thread::park_timeout(POLL);
            continue;
        }
        // Read and compare the full current private transport configuration on
        // every attempt; never send the retained password to a changed endpoint.
        let settings = Settings::load(&config_path).map_err(|_| Failure::Configuration)?;
        reviewed.check(
            &vault,
            &settings,
            clock.epoch().map_err(|_| Failure::State)?,
        )?;
        if let Some(reason) = stopped(shared, clock, consent_at) {
            return Ok(reason);
        }
        if !schedule.claim(clock.now()) {
            thread::park_timeout(POLL);
            continue;
        }
        snapshot.attempts = schedule.attempts;
        snapshot.status = Status::Active;
        shared.publish(*snapshot);
        let epoch = clock.epoch().map_err(|_| Failure::State)?;
        let allowed = || stopped(shared, clock, consent_at).is_none();
        let outcome=runtime.block_on(async {
            tokio::select! {biased;
                reason=cancellation(shared,clock,consent_at)=>Err(Ok(reason)),
                result=mail_network::watch_cycle(&mut vault,&settings,&home_password,epoch,&allowed)=>result.map_err(Err),
            }
        });
        // A later failure can follow real durable commits. Canonical received
        // counts exclude duplicate ciphertext and recognized own sent echoes.
        summary(&vault, baseline, snapshot);
        if let Some(reason) = stopped(shared, clock, consent_at) {
            return Ok(reason);
        }
        match outcome {
            Ok(_) => {
                snapshot.last_success = Some(clock.now().saturating_duration_since(consent_at))
            }
            Err(Ok(reason)) => return Ok(reason),
            Err(Err(error)) => return Err(Failure::Network(error)),
        }
        shared.publish(*snapshot);
        if schedule.attempts == 4 {
            return Ok(StopReason::AttemptsComplete);
        }
        // The owned home password drops when this worker actually returns.
        // The transport documents temporary ordinary-memory SASL copies.
    }
}

#[cfg(test)]
mod tests;
