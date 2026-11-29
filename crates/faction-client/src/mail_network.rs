//! Explicit bounded member-to-home cycles. No background or remote unlock entry.
use crate::{
    mail_checkpoint::CheckpointVault,
    mail_data::{address, invalid, unhex},
};
use rustix::fs::{self, Mode as FsMode, OFlags};
use std::{
    fs::File,
    io::{self, Read},
    net::SocketAddr,
    os::unix::fs::MetadataExt,
    path::{Component, Path},
};
mod foreground;
pub use foreground::{
    ForegroundAction, ForegroundPeer, ForegroundReport, ForegroundWrite, foreground_cycle,
};

/// Trusted local configuration. Home passwords and device secrets have no field.
pub struct Settings {
    pub account: String,
    endpoint: SocketAddr,
    domain: String,
    ca: Vec<u8>,
    pin: [u8; 32],
}
fn private_file(path: &Path, cap: u64) -> io::Result<Vec<u8>> {
    if !path.is_absolute()
        || path
            .components()
            .any(|p| matches!(p, Component::ParentDir | Component::CurDir))
    {
        return Err(invalid());
    }
    let mut dir = File::from(fs::open(
        "/",
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
        FsMode::empty(),
    )?);
    let components: Vec<_> = path
        .components()
        .filter_map(|p| {
            if let Component::Normal(n) = p {
                Some(n)
            } else {
                None
            }
        })
        .collect();
    let (name, parents) = components.split_last().ok_or_else(invalid)?;
    for parent in parents {
        dir = File::from(fs::openat(
            &dir,
            *parent,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            FsMode::empty(),
        )?);
    }
    let m = dir.metadata()?;
    if m.uid() != rustix::process::geteuid().as_raw() || m.mode() & 0o7777 != 0o700 {
        return Err(invalid());
    }
    let file = File::from(fs::openat(
        &dir,
        *name,
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
        FsMode::empty(),
    )?);
    let m = file.metadata()?;
    if !m.is_file()
        || m.nlink() != 1
        || m.uid() != rustix::process::geteuid().as_raw()
        || m.mode() & 0o7777 != 0o600
        || m.len() > cap
    {
        return Err(invalid());
    }
    let mut bytes = Vec::new();
    file.take(cap + 1).read_to_end(&mut bytes)?;
    if bytes.is_empty() || bytes.len() as u64 > cap {
        return Err(invalid());
    }
    Ok(bytes)
}
impl Settings {
    /// Exact operational transport review, including preloaded CA and leaf pin.
    /// Length prefixes bind complete fields without ambiguous concatenation.
    pub(crate) fn transport_review_digest(&self) -> [u8; 32] {
        use sha2::{Digest, Sha256};
        let mut digest = Sha256::new();
        digest.update(b"Faction receive-lease transport review v1\0");
        for field in [
            self.account.as_bytes(),
            self.endpoint.to_string().as_bytes(),
            self.domain.as_bytes(),
            &self.ca,
            &self.pin,
        ] {
            digest.update((field.len() as u64).to_be_bytes());
            digest.update(field);
        }
        digest.finalize().into()
    }
    pub fn load(path: &Path) -> io::Result<Self> {
        let bytes = private_file(path, 8192)?;
        let text = std::str::from_utf8(&bytes).map_err(|_| invalid())?;
        let mut table = text.parse::<toml::Table>().map_err(|_| invalid())?;
        if table.remove("version").and_then(|x| x.as_integer()) != Some(1) {
            return Err(invalid());
        }
        let mut take = |name: &str| {
            table
                .remove(name)
                .and_then(|x| x.as_str().map(str::to_owned))
                .ok_or_else(invalid)
        };
        let account = take("account")?;
        let endpoint = take("endpoint")?
            .parse::<SocketAddr>()
            .map_err(|_| invalid())?;
        let domain = take("domain")?;
        let ca = take("ca")?;
        let pin = unhex(&take("pin")?)?;
        if !table.is_empty()
            || !address(&account)
            || account.split_once('@').map(|x| x.1) != Some(domain.as_str())
            || endpoint.port() == 0
            || endpoint.ip().is_unspecified()
            || endpoint.ip().is_multicast()
        {
            return Err(invalid());
        }
        let ca = private_file(Path::new(&ca), 65536)?;
        Ok(Self {
            account,
            endpoint,
            domain,
            ca,
            pin,
        })
    }
    pub fn transport(&self, device: u32) -> Result<faction_xmpp::Home, faction_xmpp::Error> {
        faction_xmpp::Home::new(
            self.endpoint,
            &self.domain,
            &format!("{}/faction{}", self.account, device),
            &self.ca,
            self.pin,
        )
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Mode {
    Publish,
    Prepare,
    Sync,
    CatchUp,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Configuration,
    Account,
    State,
    Protocol,
    PeerUnavailable,
    ArchiveCursorUnavailable,
    Transport(faction_xmpp::Error),
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
/// One validated page; `complete` is only the home's claim for this query.
pub struct ArchiveReport {
    pub entries: usize,
    pub complete: bool,
}
#[derive(Default, Debug)]
pub struct Report {
    pub archive: Option<ArchiveReport>,
    pub sent: usize,
    pub accepted: usize,
    pub duplicates: usize,
}
fn backend<T>(r: io::Result<T>) -> Result<T, Error> {
    r.map_err(|_| Error::State)
}
fn protocol<T>(r: io::Result<T>) -> Result<T, Error> {
    r.map_err(|_| Error::Protocol)
}
fn local_response(
    xml: &faction_xmpp::Element,
    id: &str,
    settings: &Settings,
) -> Result<faction_xmpp::Element, Error> {
    if !xml.is("iq", "jabber:client") || xml.attr("id") != Some(id) {
        return Err(Error::Protocol);
    }
    let own = |s: &str| s.split('/').next() == Some(settings.account.as_str());
    if xml.attr("to").is_some_and(|s| !own(s))
        || xml
            .attr("from")
            .is_some_and(|s| !own(s) && s != settings.domain)
    {
        return Err(Error::Protocol);
    }
    let mut result = xml.clone();
    result.set_attr(
        "".into(),
        "from".try_into().map_err(|_| Error::Protocol)?,
        settings.account.as_str(),
    );
    if result.attr("to").is_none() {
        result.set_attr(
            "".into(),
            "to".try_into().map_err(|_| Error::Protocol)?,
            settings.account.as_str(),
        );
    }
    Ok(result)
}
fn accept(
    vault: &mut CheckpointVault,
    xml: &faction_xmpp::Element,
    clock: &CycleClock,
    report: &mut Report,
) -> Result<(), Error> {
    if xml.is("presence", "jabber:client") {
        return Ok(());
    }
    if !xml.is("message", "jabber:client") {
        return Ok(());
    }
    if xml
        .get_child("event", "http://jabber.org/protocol/pubsub#event")
        .is_some()
    {
        return Ok(());
    }
    let state = backend(vault.inspection())?;
    if state.archive_enabled {
        // Explicit archive receive requires the matching own MAM query and fin.
        // Unsolicited live frames must not advance native keys without a cursor.
        return Err(Error::Protocol);
    }
    let peer = state.peer.ok_or(Error::State)?;
    let binding = crate::mail_wire::Binding {
        peer: peer.address,
        peer_device: peer.device,
        peer_identity: *peer.identity,
        own: backend(vault.legacy())?.home.as_str(),
        own_device: state.local_device,
    };
    let wire = protocol(crate::mail_wire::decode_message(xml, binding))?;
    let receipt = backend(vault.receive_network(&wire, clock.now()))?;
    if receipt.duplicate {
        report.duplicates += 1;
    } else {
        report.accepted += 1;
    }
    Ok(())
}
// Kept internal so deterministic tests can exercise real checkpoint mutations
// interleaved with matching IQ replies without weakening the transport boundary.
trait Channel {
    async fn send(&mut self, xml: &faction_xmpp::Element) -> Result<(), faction_xmpp::Error>;
    async fn next(&mut self) -> Result<faction_xmpp::Element, faction_xmpp::Error>;
}
impl Channel for faction_xmpp::Session {
    async fn send(&mut self, xml: &faction_xmpp::Element) -> Result<(), faction_xmpp::Error> {
        faction_xmpp::Session::send(self, xml).await
    }
    async fn next(&mut self) -> Result<faction_xmpp::Element, faction_xmpp::Error> {
        faction_xmpp::Session::next(self).await
    }
}
struct Ready {
    archive: Option<crate::mail_checkpoint::ArchiveCheckpoint>,
    device: u32,
    peer: Option<(String, u32, [u8; 32])>,
    clock: CycleClock,
}
struct CycleClock {
    epoch: u64,
    started: std::time::Instant,
}
impl CycleClock {
    fn new(epoch: u64) -> Self {
        Self {
            epoch,
            started: std::time::Instant::now(),
        }
    }
    fn now(&self) -> u64 {
        self.epoch.saturating_add(self.started.elapsed().as_secs())
    }
}
async fn request<C: Channel>(
    session: &mut C,
    vault: &mut CheckpointVault,
    xml: faction_xmpp::Element,
    id: &str,
    clock: &CycleClock,
    report: &mut Report,
) -> Result<faction_xmpp::Element, Error> {
    session.send(&xml).await.map_err(Error::Transport)?;
    for _ in 0..32 {
        let response = session.next().await.map_err(Error::Transport)?;
        if response.is("iq", "jabber:client") && response.attr("id") == Some(id) {
            return Ok(response);
        }
        accept(vault, &response, clock, report)?;
    }
    Err(Error::Protocol)
}
fn preflight(
    vault: &CheckpointVault,
    settings: &Settings,
    mode: Mode,
    now: u64,
) -> Result<Ready, Error> {
    // This is the first operation in cycle, before TLS setup and connection.
    let clock = CycleClock::new(now);
    if backend(vault.legacy())?.home != settings.account {
        return Err(Error::Account);
    }
    let state = backend(vault.inspection())?;
    if state.history_only
        || now < state.created
        || now > state.expires
        || state.peer.as_ref().is_some_and(|p| p.revoked)
    {
        return Err(Error::State);
    }
    let device = state.local_device;
    let started = state.started;
    let peer = state
        .peer
        .map(|p| (p.address.to_owned(), p.device, *p.identity));
    if mode != Mode::Publish && peer.is_none() || mode == Mode::Prepare && started {
        return Err(Error::State);
    }
    if mode == Mode::CatchUp {
        let archive = backend(vault.archive_checkpoint(clock.now()))?;
        return Ok(Ready {
            device,
            peer,
            clock,
            archive: Some(archive),
        });
    }
    // Preserve the pre-connection native-state validation, but never retain its
    // public keys across an await which may durably accept a prekey message.
    backend(vault.publication(clock.now()))?;
    Ok(Ready {
        archive: None,
        device,
        peer,
        clock,
    })
}
/// One deliberate connection/cycle. A write never retires pending ciphertext.
/// All key generation and accepted plaintext remain in the member checkpoint.
pub async fn cycle(
    vault: &mut CheckpointVault,
    settings: &Settings,
    password: &str,
    mode: Mode,
    now: u64,
) -> Result<Report, Error> {
    let ready = preflight(vault, settings, mode, now)?;
    let home = settings.transport(ready.device).map_err(Error::Transport)?;
    let mut session = faction_xmpp::connect(&home, password)
        .await
        .map_err(Error::Transport)?;
    exchange(vault, settings, &mut session, mode, ready).await
}
/// Receive-lease-only cooperative checks. Existing manual cycles continue
/// unconditionally; the caller retains the lease/stop authority and runtime.
pub(crate) async fn watch_cycle(
    vault: &mut CheckpointVault,
    settings: &Settings,
    password: &str,
    now: u64,
    allowed: &impl Fn() -> bool,
) -> Result<Report, Error> {
    let ready = preflight(vault, settings, Mode::CatchUp, now)?;
    if !allowed() {
        return Err(Error::State);
    }
    let home = settings.transport(ready.device).map_err(Error::Transport)?;
    if !allowed() {
        return Err(Error::State);
    }
    let mut session = faction_xmpp::connect(&home, password)
        .await
        .map_err(Error::Transport)?;
    catch_up_checked(vault, settings, &mut session, ready, allowed).await
}
// The capability can only be created after the transfer module validates an
// actual authenticated committed-store response. Fresh peer discovery remains
// mandatory on this separate bounded Session before releasing its exact wire.
pub(crate) async fn release_attachment(
    vault: &mut CheckpointVault,
    settings: &Settings,
    password: &str,
    release: &crate::mail_blob_transfer::Release,
    now: u64,
) -> Result<Report, Error> {
    let ready = preflight(vault, settings, Mode::Sync, now)?;
    let home = settings.transport(ready.device).map_err(Error::Transport)?;
    let mut session = faction_xmpp::connect(&home, password)
        .await
        .map_err(Error::Transport)?;
    exchange_ready(
        vault,
        settings,
        &mut session,
        Mode::Sync,
        ready,
        Some(release),
    )
    .await
}
async fn catch_up<C: Channel>(
    vault: &mut CheckpointVault,
    settings: &Settings,
    session: &mut C,
    ready: Ready,
) -> Result<Report, Error> {
    catch_up_checked(vault, settings, session, ready, &|| true).await
}
async fn catch_up_checked<C: Channel>(
    vault: &mut CheckpointVault,
    settings: &Settings,
    session: &mut C,
    ready: Ready,
    allowed: &impl Fn() -> bool,
) -> Result<Report, Error> {
    if !allowed() {
        return Err(Error::State);
    }
    let mut checkpoint = ready.archive.ok_or(Error::State)?;
    if backend(vault.archive_checkpoint(ready.clock.now()))? != checkpoint {
        return Err(Error::State);
    }
    let (peer, peer_device, peer_identity) = ready.peer.ok_or(Error::State)?;
    let own_identity = *backend(vault.inspection())?.identity;
    let mut random = [0; 32];
    getrandom::fill(&mut random).map_err(|_| Error::State)?;
    let iq_id = format!("mam-iq-{}", crate::mail_data::hex(&random[..16]));
    let query_id = format!("mam-q-{}", crate::mail_data::hex(&random[16..]));
    let full = format!("{}/faction{}", settings.account, ready.device);
    let q = crate::mail_archive::Query {
        iq_id: &iq_id,
        query_id: &query_id,
        own: &settings.account,
        full: &full,
        peer: &peer,
        after: checkpoint.after.as_deref(),
    };
    let query = protocol(crate::mail_archive::query(&q))?;
    session.send(&query).await.map_err(Error::Transport)?;
    let mut entries = Vec::new();
    for _ in 0..32 {
        let xml = tokio::time::timeout(std::time::Duration::from_secs(2), session.next())
            .await
            .map_err(|_| Error::Transport(faction_xmpp::Error::Timeout))?
            .map_err(Error::Transport)?;
        if xml.is("iq", "jabber:client") {
            if xml.attr("type") == Some("error") {
                protocol(crate::mail_archive::cursor_unavailable(&xml, &q))?;
                return Err(Error::ArchiveCursorUnavailable);
            }
            // A finishing IQ must match exactly; errors (including a stale RSM
            // cursor) cannot be normalized into an empty or completed page.
            if xml.attr("id") == Some(iq_id.as_str())
                || xml.get_child("fin", crate::mail_archive::MAM).is_some()
            {
                let complete = protocol(crate::mail_archive::fin(&xml, &q, &entries))?;
                backend(vault.archive_checkpoint(ready.clock.now()))?;
                let mut report = Report::default();
                for entry in entries {
                    // An already-started atomic commit can finish late. Do not
                    // begin another after observing lease expiry or local Stop.
                    if !allowed() {
                        return Err(Error::State);
                    }
                    let receipt = backend(vault.receive_archive(
                        &checkpoint,
                        &entry.id,
                        &entry.wire,
                        ready.clock.now(),
                    ))?;
                    checkpoint.after = Some(entry.id);
                    if receipt.duplicate {
                        report.duplicates += 1;
                    } else {
                        report.accepted += 1;
                    }
                }
                report.archive = Some(ArchiveReport {
                    entries: report.accepted + report.duplicates,
                    complete,
                });
                return Ok(report);
            }
        } else if xml.is("message", "jabber:client") {
            if entries.len() == 4 {
                return Err(Error::Protocol);
            }
            let binding = crate::mail_wire::Binding {
                peer: &peer,
                peer_device,
                peer_identity,
                own: &settings.account,
                own_device: ready.device,
            };
            let entry = protocol(crate::mail_archive::result(&xml, &q, binding, own_identity))?;
            if entries
                .iter()
                .any(|old: &crate::mail_archive::Entry| old.id == entry.id)
            {
                return Err(Error::Protocol);
            }
            entries.push(entry);
        } else if !xml.is("presence", "jabber:client") {
            return Err(Error::Protocol);
        }
    }
    Err(Error::Protocol)
}
async fn exchange<C: Channel>(
    vault: &mut CheckpointVault,
    settings: &Settings,
    session: &mut C,
    mode: Mode,
    ready: Ready,
) -> Result<Report, Error> {
    exchange_ready(vault, settings, session, mode, ready, None).await
}
async fn exchange_ready<C: Channel>(
    vault: &mut CheckpointVault,
    settings: &Settings,
    session: &mut C,
    mode: Mode,
    ready: Ready,
    release: Option<&crate::mail_blob_transfer::Release>,
) -> Result<Report, Error> {
    if mode == Mode::CatchUp {
        return catch_up(vault, settings, session, ready).await;
    }
    let Ready {
        archive: _,
        device,
        peer,
        clock,
    } = ready;
    let mut report = Report::default();
    let own_query = protocol(crate::mail_wire::devices_query(
        "own-devices",
        &settings.account,
        &settings.account,
    ))?;
    let own = request(
        session,
        vault,
        own_query,
        "own-devices",
        &clock,
        &mut report,
    )
    .await?;
    let own = local_response(&own, "own-devices", settings)?;
    let current = if own.attr("type") == Some("error") {
        let error = own
            .get_child("error", "jabber:client")
            .ok_or(Error::Protocol)?;
        if error
            .get_child("item-not-found", "urn:ietf:params:xml:ns:xmpp-stanzas")
            .is_none()
        {
            return Err(Error::Protocol);
        }
        Vec::new()
    } else {
        protocol(crate::mail_wire::devices_result(
            &own,
            "own-devices",
            &settings.account,
            &settings.account,
        ))?
    };
    if current.iter().any(|&id| id != device) {
        return Err(Error::State);
    }
    for id in ["pub-bundle", "pub-devices"] {
        // request() can accept and commit native prekey messages while awaiting
        // an IQ. Export immediately before each publication from that durable
        // current snapshot, and recheck expiry after the preceding network wait.
        let (bundle, prekeys) = backend(vault.publication(clock.now()))?;
        let publication = if id == "pub-bundle" {
            protocol(crate::mail_wire::bundle_publish(
                id,
                &settings.account,
                device,
                &bundle,
                &prekeys,
            ))?
        } else {
            protocol(crate::mail_wire::devices_publish(
                id,
                &settings.account,
                &[device],
            ))?
        };
        let response = request(session, vault, publication, id, &clock, &mut report).await?;
        if local_response(&response, id, settings)?.attr("type") != Some("result") {
            return Err(Error::Protocol);
        }
    }
    let current = backend(vault.inspection())?;
    let now = clock.now();
    if current.history_only
        || now < current.created
        || now > current.expires
        || current.peer.as_ref().is_some_and(|peer| peer.revoked)
    {
        return Err(Error::State);
    }
    if !current.archive_enabled {
        session
            .send(&faction_xmpp::Element::builder("presence", "jabber:client").build())
            .await
            .map_err(Error::Transport)?;
    }
    if mode == Mode::Publish {
        return Ok(report);
    }
    let (address, peer_device, identity) = peer.ok_or(Error::State)?;
    let query = protocol(crate::mail_wire::devices_query(
        "peer-devices",
        &settings.account,
        &address,
    ))?;
    let response = request(session, vault, query, "peer-devices", &clock, &mut report).await?;
    let devices =
        crate::mail_wire::devices_result(&response, "peer-devices", &settings.account, &address)
            .map_err(|_| Error::PeerUnavailable)?;
    if !devices.contains(&peer_device) {
        return Err(Error::PeerUnavailable);
    }
    let query = protocol(crate::mail_wire::bundle_query(
        "peer-bundle",
        &settings.account,
        &address,
        peer_device,
    ))?;
    let response = request(session, vault, query, "peer-bundle", &clock, &mut report).await?;
    let peer_bundle = protocol(crate::mail_wire::bundle_result(
        &response,
        "peer-bundle",
        &settings.account,
        &address,
        peer_device,
        &identity,
    ))?;
    if mode == Mode::Prepare {
        backend(vault.start(&peer_bundle, clock.now()))?;
        return Ok(report);
    }
    for delivery in backend(vault.pending_deliveries(clock.now()))? {
        let managed = backend(vault.history())?.iter().any(|row| {
            row.direction == crate::mail_checkpoint::Direction::Sent
                && row.operation() == delivery.operation
                && row
                    .attachment()
                    .is_some_and(|d| d.locator.starts_with("urn:faction:blob:1:"))
        });
        let permitted = release.is_some_and(|ready| {
            ready.permits(vault, delivery.operation, &delivery.wire, clock.now())
        });
        if (managed || release.is_some()) && !permitted {
            continue;
        }
        let xml = protocol(crate::mail_wire::message(
            &delivery.wire,
            delivery.operation,
        ))?;
        session.send(&xml).await.map_err(Error::Transport)?;
        report.sent += 1;
    }
    if release.is_some() {
        return Ok(report);
    }
    if backend(vault.inspection())?.archive_enabled {
        return Ok(report);
    }
    for _ in 0..32 {
        match tokio::time::timeout(std::time::Duration::from_secs(2), session.next()).await {
            Err(_) => return Ok(report),
            Ok(Err(error)) => return Err(Error::Transport(error)),
            Ok(Ok(xml)) => accept(vault, &xml, &clock, &mut report)?,
        }
    }
    Err(Error::Protocol)
}

#[cfg(test)]
mod tests {
    mod foreground;
    mod foreground_recovery;
    mod watch;

    use super::*;
    use std::{
        fs,
        os::unix::fs::{PermissionsExt, symlink},
    };
    struct Owned(std::path::PathBuf);
    impl Owned {
        fn new() -> Self {
            let mut id = [0; 16];
            getrandom::fill(&mut id).unwrap();
            let path = std::env::temp_dir()
                .canonicalize()
                .unwrap()
                .join(format!("faction209-config-{}", crate::mail_data::hex(&id)));
            fs::create_dir(&path).unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).unwrap();
            Self(path)
        }
        fn files(&self) -> std::path::PathBuf {
            let ca = self.0.join("ca.pem");
            fs::write(&ca, b"generated public fixture CA placeholder").unwrap();
            fs::set_permissions(&ca, fs::Permissions::from_mode(0o600)).unwrap();
            let path = self.0.join("home.toml");
            fs::write(&path,format!("version=1\naccount='alice@home.test'\nendpoint='127.0.0.1:5223'\ndomain='home.test'\nca='{}'\npin='{}'\n",ca.display(),"12".repeat(32))).unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
            path
        }
    }
    impl Drop for Owned {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    #[test]
    fn foreign_account_and_expired_state_cannot_open_a_home_connection() {
        let owned = Owned::new();
        let path = owned.files();
        let mut settings = Settings::load(&path).unwrap();
        let store = owned.0.join("store");
        let t = 1_792_886_400;
        let (mut vault, _) = CheckpointVault::create(
            crate::mail_vault::Store::at(&store, true).unwrap(),
            crate::mail_data::Data::new("alice@home.test".into()).unwrap(),
            b"synthetic private passphrase",
            101,
            t,
        )
        .unwrap();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        settings.account = "mallory@home.test".into();
        assert!(matches!(
            runtime.block_on(cycle(
                &mut vault,
                &settings,
                "synthetic-home-password",
                Mode::Publish,
                t
            )),
            Err(Error::Account)
        ));
        settings.account = "alice@home.test".into();
        assert!(matches!(
            runtime.block_on(cycle(
                &mut vault,
                &settings,
                "synthetic-home-password",
                Mode::Publish,
                t + crate::mail_checkpoint::SESSION_AGE + 1
            )),
            Err(Error::State)
        ));
    }
    #[test]
    fn private_regular_local_configuration_is_preloaded() {
        let owned = Owned::new();
        assert!(Settings::load(&owned.files()).is_ok());
    }
    #[test]
    fn symlinks_hardlinks_fifo_and_public_files_are_refused() {
        let owned = Owned::new();
        let path = owned.files();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        assert!(Settings::load(&path).is_err());
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        let link = owned.0.join("link");
        symlink(&path, &link).unwrap();
        assert!(Settings::load(&link).is_err());
        let hard = owned.0.join("hard");
        fs::hard_link(&path, &hard).unwrap();
        assert!(Settings::load(&path).is_err());
        fs::remove_file(hard).unwrap();
        fs::remove_file(owned.0.join("ca.pem")).unwrap();
        assert!(
            std::process::Command::new("mkfifo")
                .arg(owned.0.join("ca.pem"))
                .status()
                .unwrap()
                .success()
        );
        assert!(Settings::load(&path).is_err());
    }
    #[test]
    fn unknown_fields_credentials_and_non_numeric_endpoints_are_rejected() {
        let owned = Owned::new();
        let path = owned.files();
        let good = fs::read_to_string(&path).unwrap();
        for text in [
            format!("{good}password='forbidden'\n"),
            good.replace("127.0.0.1:5223", "home.test:5223"),
            good.replace("alice@home.test", "alice@elsewhere.test"),
        ] {
            fs::write(&path, text).unwrap();
            assert!(Settings::load(&path).is_err());
        }
    }
    const NOW: u64 = 1_792_886_400;
    const PASS: &[u8] = b"synthetic network regression passphrase";
    fn pair() -> (Owned, CheckpointVault, CheckpointVault, Settings) {
        let owned = Owned::new();
        let mut alice = CheckpointVault::create(
            crate::mail_vault::Store::at(&owned.0.join("alice"), true).unwrap(),
            crate::mail_data::Data::new("alice@home.test".into()).unwrap(),
            PASS,
            101,
            NOW,
        )
        .unwrap()
        .0;
        let mut bob = CheckpointVault::create(
            crate::mail_vault::Store::at(&owned.0.join("bob"), true).unwrap(),
            crate::mail_data::Data::new("bob@away.test".into()).unwrap(),
            PASS,
            202,
            NOW,
        )
        .unwrap()
        .0;
        let alice_bundle = alice.bundle().unwrap();
        let bob_bundle = bob.bundle().unwrap();
        alice
            .enroll(
                "bob@away.test",
                202,
                &format!("ed25519:{}", crate::mail_data::hex(&bob_bundle.identity)),
                NOW,
            )
            .unwrap();
        bob.enroll(
            "alice@home.test",
            101,
            &format!("ed25519:{}", crate::mail_data::hex(&alice_bundle.identity)),
            NOW,
        )
        .unwrap();
        alice.start(&bob_bundle, NOW).unwrap();
        let settings = Settings {
            account: "bob@away.test".into(),
            endpoint: "127.0.0.1:9".parse().unwrap(),
            domain: "away.test".into(),
            ca: vec![],
            pin: [0; 32],
        };
        (owned, alice, bob, settings)
    }
    struct Scripted {
        reads: std::collections::VecDeque<(std::time::Duration, faction_xmpp::Element)>,
        sent: Vec<faction_xmpp::Element>,
    }
    impl Channel for Scripted {
        async fn send(&mut self, xml: &faction_xmpp::Element) -> Result<(), faction_xmpp::Error> {
            self.sent.push(xml.clone());
            Ok(())
        }
        async fn next(&mut self) -> Result<faction_xmpp::Element, faction_xmpp::Error> {
            let (delay, xml) = self.reads.pop_front().ok_or(faction_xmpp::Error::Lost)?;
            if !delay.is_zero() {
                tokio::time::sleep(delay).await;
            }
            Ok(xml)
        }
    }
    fn interleaved(message: faction_xmpp::Element, delay: std::time::Duration) -> Scripted {
        let empty = "<iq xmlns='jabber:client' type='error' id='own-devices'><error><item-not-found xmlns='urn:ietf:params:xml:ns:xmpp-stanzas'/></error></iq>".parse().unwrap();
        let ack = |id| {
            format!("<iq xmlns='jabber:client' type='result' id='{id}'/>")
                .parse()
                .unwrap()
        };
        Scripted {
            reads: [
                (delay, message),
                (std::time::Duration::ZERO, empty),
                (std::time::Duration::ZERO, ack("pub-bundle")),
                (std::time::Duration::ZERO, ack("pub-devices")),
            ]
            .into(),
            sent: vec![],
        }
    }
    #[tokio::test(flavor = "current_thread")]
    async fn publication_excludes_prekey_consumed_while_awaiting_own_device_iq() {
        let (_owned, mut alice, mut bob, settings) = pair();
        let consumed = bob.bundle().unwrap().prekey_id;
        assert!(
            bob.publication(NOW)
                .unwrap()
                .1
                .iter()
                .any(|(id, _)| *id == consumed)
        );
        let wire = alice
            .queue(
                [21; 16],
                "interleaved subject",
                "authenticated native body",
                NOW,
                NOW,
            )
            .unwrap();
        assert!(wire.prekey);
        let message = crate::mail_wire::message(&wire, [21; 16]).unwrap();
        let mut channel = interleaved(message, std::time::Duration::ZERO);
        let ready = preflight(&bob, &settings, Mode::Publish, NOW).unwrap();
        let report = exchange(&mut bob, &settings, &mut channel, Mode::Publish, ready)
            .await
            .unwrap();
        assert_eq!(report.accepted, 1);
        assert_eq!(bob.history().unwrap().len(), 1);
        let (bundle, prekeys) = bob.publication(NOW).unwrap();
        assert!(!prekeys.iter().any(|(id, _)| *id == consumed));
        let expected = crate::mail_wire::bundle_publish(
            "pub-bundle",
            &settings.account,
            202,
            &bundle,
            &prekeys,
        )
        .unwrap();
        let publication = channel
            .sent
            .iter()
            .find(|xml| xml.attr("id") == Some("pub-bundle"))
            .unwrap();
        let published_ids: Vec<_> = publication
            .get_child("pubsub", "http://jabber.org/protocol/pubsub")
            .unwrap()
            .get_child("publish", "http://jabber.org/protocol/pubsub")
            .unwrap()
            .get_child("item", "http://jabber.org/protocol/pubsub")
            .unwrap()
            .get_child("bundle", "urn:xmpp:omemo:2")
            .unwrap()
            .get_child("prekeys", "urn:xmpp:omemo:2")
            .unwrap()
            .children()
            .map(|pk| pk.attr("id").unwrap().parse::<u32>().unwrap())
            .collect();
        assert!(
            !published_ids.contains(&consumed),
            "a committed receive must remove its consumed public prekey before publication"
        );
        assert_eq!(
            publication, &expected,
            "publication must match the current durable snapshot"
        );
    }
    #[tokio::test(flavor = "current_thread")]
    async fn delayed_iq_wait_rechecks_expiry_before_accepting_authenticated_message() {
        let (owned, mut alice, mut bob, settings) = pair();
        let wire = alice
            .queue(
                [22; 16],
                "late subject",
                "late authenticated body",
                NOW,
                NOW,
            )
            .unwrap();
        let message = crate::mail_wire::message(&wire, [22; 16]).unwrap();
        let mut channel = interleaved(message, std::time::Duration::from_millis(1200));
        let at_expiry = bob.inspection().unwrap().expires;
        let ready = preflight(&bob, &settings, Mode::Publish, at_expiry).unwrap();
        let before = fs::read(owned.0.join("bob/mail.fkv")).unwrap();
        let result = exchange(&mut bob, &settings, &mut channel, Mode::Publish, ready).await;
        assert!(
            matches!(result, Err(Error::State)),
            "expired state must not accept a message after a network wait"
        );
        assert!(bob.history().unwrap().is_empty());
        assert_eq!(fs::read(owned.0.join("bob/mail.fkv")).unwrap(), before);
        assert_eq!(
            channel.sent.len(),
            1,
            "only the preceding own-device query may be sent"
        );
    }
    #[tokio::test(flavor = "current_thread")]
    async fn connection_elapsed_is_counted_before_the_exchange_begins() {
        let (_owned, mut alice, mut bob, settings) = pair();
        let wire = alice
            .queue(
                [23; 16],
                "connection-delayed subject",
                "authenticated body",
                NOW,
                NOW,
            )
            .unwrap();
        let mut channel = interleaved(
            crate::mail_wire::message(&wire, [23; 16]).unwrap(),
            std::time::Duration::ZERO,
        );
        let at_expiry = bob.inspection().unwrap().expires;
        let ready = preflight(&bob, &settings, Mode::Publish, at_expiry).unwrap();
        // The real cycle awaits TLS/SASL/binding at this same boundary.
        tokio::time::sleep(std::time::Duration::from_millis(1200)).await;
        let result = exchange(&mut bob, &settings, &mut channel, Mode::Publish, ready).await;
        assert!(
            matches!(result, Err(Error::State)),
            "connection elapsed time belongs to the original cycle clock"
        );
        assert!(bob.history().unwrap().is_empty());
        assert_eq!(channel.sent.len(), 1);
    }
    #[test]
    fn revoked_recovered_and_poisoned_handles_stop_before_transport_setup() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let (_owned, _alice, mut bob, settings) = pair();
        bob.revoke().unwrap();
        assert!(bob.inspection().unwrap().peer.unwrap().revoked);
        assert!(matches!(
            runtime.block_on(cycle(
                &mut bob,
                &settings,
                "synthetic-home",
                Mode::Publish,
                NOW
            )),
            Err(Error::State)
        ));

        let owned = Owned::new();
        let path = owned.0.join("recovered");
        let (vault, recovery) = CheckpointVault::create(
            crate::mail_vault::Store::at(&path, true).unwrap(),
            crate::mail_data::Data::new(settings.account.clone()).unwrap(),
            PASS,
            202,
            NOW,
        )
        .unwrap();
        drop(vault);
        let mut recovered = CheckpointVault::unlock(
            crate::mail_vault::Store::at(&path, false).unwrap(),
            &*recovery,
            true,
        )
        .unwrap();
        assert!(recovered.inspection().unwrap().history_only);
        assert!(matches!(
            runtime.block_on(cycle(
                &mut recovered,
                &settings,
                "synthetic-home",
                Mode::Publish,
                NOW
            )),
            Err(Error::State)
        ));

        let (_poison_owned, _alice, mut poisoned, settings) = pair();
        poisoned.fail_once(crate::mail_checkpoint::Fault::BeforeWrite);
        assert!(poisoned.revoke().is_err());
        assert!(poisoned.inspection().is_err());
        // These settings have no CA bytes: proceeding into transport setup would
        // return Transport(Config), so State proves the local guard stopped it.
        assert!(matches!(
            runtime.block_on(cycle(
                &mut poisoned,
                &settings,
                "synthetic-home",
                Mode::Publish,
                NOW
            )),
            Err(Error::State)
        ));
    }
    enum MamEnd {
        Good,
        WrongId,
        Lost,
        Idle,
    }
    struct MamScript {
        offset: usize,
        presence: usize,
        wires: Vec<crate::mail_checkpoint::Wire>,
        operations: Vec<[u8; 16]>,
        sent: Vec<faction_xmpp::Element>,
        index: usize,
        end: MamEnd,
        complete: bool,
        delay: std::time::Duration,
    }
    impl MamScript {
        fn new(wires: Vec<crate::mail_checkpoint::Wire>) -> Self {
            Self {
                offset: 0,
                presence: 0,
                operations: vec![[1; 16]; wires.len()],
                wires,
                sent: vec![],
                index: 0,
                end: MamEnd::Good,
                complete: true,
                delay: std::time::Duration::ZERO,
            }
        }
    }
    impl Channel for MamScript {
        async fn send(&mut self, xml: &faction_xmpp::Element) -> Result<(), faction_xmpp::Error> {
            self.sent.push(xml.clone());
            Ok(())
        }
        async fn next(&mut self) -> Result<faction_xmpp::Element, faction_xmpp::Error> {
            if self.presence > 0 {
                self.presence -= 1;
                return Ok(faction_xmpp::Element::builder("presence", "jabber:client").build());
            }
            if !self.delay.is_zero() {
                tokio::time::sleep(self.delay).await;
            }
            let request = self.sent.first().ok_or(faction_xmpp::Error::Lost)?;
            let query = request
                .get_child("query", crate::mail_archive::MAM)
                .ok_or(faction_xmpp::Error::Lost)?;
            if self.index < self.wires.len() {
                let wire = &self.wires[self.index];
                self.index += 1;
                let delay = faction_xmpp::Element::builder("delay", "urn:xmpp:delay").build();
                let mut delay = delay;
                delay.set_attr(
                    "".into(),
                    "stamp".try_into().unwrap(),
                    "1999-01-01T00:00:00Z",
                );
                let forwarded = faction_xmpp::Element::builder("forwarded", "urn:xmpp:forward:0")
                    .append(delay)
                    .append(
                        crate::mail_wire::message(wire, self.operations[self.index - 1]).unwrap(),
                    )
                    .build();
                let mut result = faction_xmpp::Element::builder("result", crate::mail_archive::MAM)
                    .append(forwarded)
                    .build();
                result.set_attr(
                    "".into(),
                    "queryid".try_into().unwrap(),
                    query.attr("queryid").unwrap(),
                );
                result.set_attr(
                    "".into(),
                    "id".try_into().unwrap(),
                    format!("item{}", self.index + self.offset),
                );
                let mut message = faction_xmpp::Element::builder("message", "jabber:client")
                    .append(result)
                    .build();
                message.set_attr(
                    "".into(),
                    "to".try_into().unwrap(),
                    request.attr("to").unwrap(),
                );
                return Ok(message);
            }
            match self.end {
                MamEnd::Lost => return Err(faction_xmpp::Error::Lost),
                MamEnd::Idle => {
                    std::future::pending::<()>().await;
                }
                _ => {}
            }
            let bounds = if self.wires.is_empty() {
                String::new()
            } else {
                format!(
                    "<first>item{}</first><last>item{}</last>",
                    self.offset + 1,
                    self.wires.len() + self.offset
                )
            };
            let id = if matches!(self.end, MamEnd::WrongId) {
                "wrong"
            } else {
                request.attr("id").unwrap()
            };
            Ok(format!("<iq xmlns='jabber:client' type='result' id='{id}'><fin xmlns='urn:xmpp:mam:2' complete='{}'><set xmlns='http://jabber.org/protocol/rsm'>{bounds}<count>999</count></set></fin></iq>",self.complete).parse().unwrap())
        }
    }
    #[tokio::test(flavor = "current_thread")]
    async fn catch_up_commits_native_page_without_presence_pep_or_retry() {
        let (_owned, mut alice, mut bob, settings) = pair();
        bob.enable_archive(NOW).unwrap();
        let wire = alice
            .queue([31; 16], "offline subject", "offline body", NOW, NOW)
            .unwrap();
        let mut channel = MamScript::new(vec![wire]);
        let ready = preflight(&bob, &settings, Mode::CatchUp, NOW).unwrap();
        let report = exchange(&mut bob, &settings, &mut channel, Mode::CatchUp, ready)
            .await
            .unwrap();
        assert_eq!(report.accepted, 1);
        assert_eq!(report.sent, 0);
        assert_eq!(report.duplicates, 0);
        let page = report.archive.unwrap();
        assert_eq!(page.entries, 1);
        assert!(page.complete);
        assert_eq!(
            bob.history().unwrap()[0].subject.as_str(),
            "offline subject"
        );
        assert_eq!(
            bob.archive_checkpoint(NOW).unwrap().after.as_deref(),
            Some("item1")
        );
        assert_eq!(channel.sent.len(), 1);
        assert!(
            channel.sent[0]
                .get_child("query", crate::mail_archive::MAM)
                .is_some()
        );
    }
    #[tokio::test(flavor = "current_thread")]
    async fn catch_up_lost_idle_or_invalid_fin_commits_nothing() {
        for end in [MamEnd::WrongId, MamEnd::Lost, MamEnd::Idle] {
            let (owned, mut alice, mut bob, settings) = pair();
            bob.enable_archive(NOW).unwrap();
            let before = fs::read(owned.0.join("bob/mail.fkv")).unwrap();
            let wire = alice
                .queue(
                    [32; 16],
                    "uncommitted subject",
                    "uncommitted body",
                    NOW,
                    NOW,
                )
                .unwrap();
            let mut channel = MamScript::new(vec![wire]);
            channel.end = end;
            let ready = preflight(&bob, &settings, Mode::CatchUp, NOW).unwrap();
            assert!(
                exchange(&mut bob, &settings, &mut channel, Mode::CatchUp, ready)
                    .await
                    .is_err()
            );
            assert_eq!(fs::read(owned.0.join("bob/mail.fkv")).unwrap(), before);
            assert!(bob.history().unwrap().is_empty());
            assert_eq!(channel.sent.len(), 1);
        }
    }
    #[tokio::test(flavor = "current_thread")]
    async fn catch_up_page_rejects_fifth_before_any_commit_and_reports_empty_partial() {
        let (owned, mut alice, mut bob, settings) = pair();
        bob.enable_archive(NOW).unwrap();
        let mut wires = vec![];
        for id in 40..45 {
            wires.push(
                alice
                    .queue([id; 16], "bounded subject", "bounded body", NOW, NOW)
                    .unwrap(),
            );
        }
        let before = fs::read(owned.0.join("bob/mail.fkv")).unwrap();
        let mut channel = MamScript::new(wires);
        let ready = preflight(&bob, &settings, Mode::CatchUp, NOW).unwrap();
        assert!(
            exchange(&mut bob, &settings, &mut channel, Mode::CatchUp, ready)
                .await
                .is_err()
        );
        assert_eq!(fs::read(owned.0.join("bob/mail.fkv")).unwrap(), before);
        let mut channel = MamScript::new(vec![]);
        channel.complete = false;
        let ready = preflight(&bob, &settings, Mode::CatchUp, NOW).unwrap();
        let report = exchange(&mut bob, &settings, &mut channel, Mode::CatchUp, ready)
            .await
            .unwrap();
        assert_eq!(report.archive.unwrap().entries, 0);
        assert!(!report.archive.unwrap().complete);
        assert_eq!(fs::read(owned.0.join("bob/mail.fkv")).unwrap(), before);
    }
    #[tokio::test(flavor = "current_thread")]
    async fn catch_up_tampered_second_stops_at_last_good_cursor_and_reopens() {
        let (owned, mut alice, mut bob, settings) = pair();
        bob.enable_archive(NOW).unwrap();
        let first = alice
            .queue([51; 16], "first", "authenticated first body", NOW, NOW)
            .unwrap();
        let mut second = alice
            .queue([52; 16], "second", "authenticated second body", NOW, NOW)
            .unwrap();
        second.payload[0] ^= 1;
        let mut channel = MamScript::new(vec![first.clone(), second]);
        let ready = preflight(&bob, &settings, Mode::CatchUp, NOW).unwrap();
        assert!(matches!(
            exchange(&mut bob, &settings, &mut channel, Mode::CatchUp, ready).await,
            Err(Error::State)
        ));
        assert_eq!(bob.history().unwrap().len(), 1);
        assert_eq!(
            bob.archive_checkpoint(NOW).unwrap().after.as_deref(),
            Some("item1")
        );
        drop(bob);
        let mut bob = CheckpointVault::unlock(
            crate::mail_vault::Store::at(&owned.0.join("bob"), false).unwrap(),
            PASS,
            false,
        )
        .unwrap();
        assert_eq!(
            bob.archive_checkpoint(NOW).unwrap().after.as_deref(),
            Some("item1")
        );
        let mut channel = MamScript::new(vec![first.clone()]);
        // A repeated ciphertext may have another opaque archive id; history and
        // native keys must deduplicate while the later archive position commits.
        let ready = preflight(&bob, &settings, Mode::CatchUp, NOW).unwrap();
        // Reuse starts at item1 here, so the same cursor itself is rejected.
        assert!(
            exchange(&mut bob, &settings, &mut channel, Mode::CatchUp, ready)
                .await
                .is_err()
        );
        assert_eq!(bob.history().unwrap().len(), 1);
        let mut channel = MamScript::new(vec![first]);
        channel.offset = 1;
        let ready = preflight(&bob, &settings, Mode::CatchUp, NOW).unwrap();
        let report = exchange(&mut bob, &settings, &mut channel, Mode::CatchUp, ready)
            .await
            .unwrap();
        assert_eq!(report.accepted, 0);
        assert_eq!(report.duplicates, 1);
        assert_eq!(bob.history().unwrap().len(), 1);
        assert_eq!(
            bob.archive_checkpoint(NOW).unwrap().after.as_deref(),
            Some("item2")
        );
        assert_eq!(
            channel.sent[0]
                .get_child("query", crate::mail_archive::MAM)
                .unwrap()
                .get_child("set", crate::mail_archive::RSM)
                .unwrap()
                .get_child("after", crate::mail_archive::RSM)
                .unwrap()
                .text(),
            "item1"
        );
    }
    #[tokio::test(flavor = "current_thread")]
    async fn catch_up_preflight_rejects_disabled_and_expiry_after_wait() {
        let (_owned, mut alice, mut bob, settings) = pair();
        assert!(matches!(
            preflight(&bob, &settings, Mode::CatchUp, NOW),
            Err(Error::State)
        ));
        bob.enable_archive(NOW).unwrap();
        let wire = alice
            .queue([61; 16], "late", "authenticated late body", NOW, NOW)
            .unwrap();
        let mut channel = MamScript::new(vec![wire]);
        channel.delay = std::time::Duration::from_millis(1200);
        let ready = preflight(
            &bob,
            &settings,
            Mode::CatchUp,
            bob.inspection().unwrap().expires,
        )
        .unwrap();
        assert!(matches!(
            exchange(&mut bob, &settings, &mut channel, Mode::CatchUp, ready).await,
            Err(Error::State)
        ));
        assert!(bob.history().unwrap().is_empty());
        assert_eq!(bob.archive_checkpoint(NOW).unwrap().after, None);
    }
    #[tokio::test(flavor = "current_thread")]
    async fn catch_up_expired_during_connect_sends_no_query() {
        let (_owned, _alice, mut bob, settings) = pair();
        bob.enable_archive(NOW).unwrap();
        let ready = preflight(
            &bob,
            &settings,
            Mode::CatchUp,
            bob.inspection().unwrap().expires,
        )
        .unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(1200)).await;
        let mut channel = MamScript::new(vec![]);
        assert!(matches!(
            exchange(&mut bob, &settings, &mut channel, Mode::CatchUp, ready).await,
            Err(Error::State)
        ));
        assert!(
            channel.sent.is_empty(),
            "a local expiry after connect must precede query transmission"
        );
    }
    #[tokio::test(flavor = "current_thread")]
    async fn catch_up_cancellation_after_result_preserves_checkpoint() {
        let (owned, mut alice, mut bob, settings) = pair();
        bob.enable_archive(NOW).unwrap();
        let wire = alice
            .queue([71; 16], "cancelled page", "authenticated body", NOW, NOW)
            .unwrap();
        let before = fs::read(owned.0.join("bob/mail.fkv")).unwrap();
        let ready = preflight(&bob, &settings, Mode::CatchUp, NOW).unwrap();
        let mut channel = MamScript::new(vec![wire]);
        channel.end = MamEnd::Idle;
        assert!(
            tokio::time::timeout(
                std::time::Duration::from_millis(50),
                exchange(&mut bob, &settings, &mut channel, Mode::CatchUp, ready)
            )
            .await
            .is_err()
        );
        assert_eq!(channel.index, 1);
        assert_eq!(fs::read(owned.0.join("bob/mail.fkv")).unwrap(), before);
        assert!(bob.history().unwrap().is_empty());
        assert_eq!(bob.archive_checkpoint(NOW).unwrap().after, None);
    }
    #[tokio::test(flavor = "current_thread")]
    async fn catch_up_own_sent_echo_matches_durable_history_without_retiring_outbox() {
        let (owned, mut alice, _bob, _settings) = pair();
        alice.enable_archive(NOW).unwrap();
        let wire = alice
            .queue(
                [72; 16],
                "own archived send",
                "retained immutable ciphertext",
                NOW,
                NOW,
            )
            .unwrap();
        let settings = Settings {
            account: "alice@home.test".into(),
            endpoint: "127.0.0.1:9".parse().unwrap(),
            domain: "home.test".into(),
            ca: vec![],
            pin: [0; 32],
        };
        let pending = alice.pending_deliveries(NOW).unwrap();
        let mut channel = MamScript::new(vec![wire.clone()]);
        let ready = preflight(&alice, &settings, Mode::CatchUp, NOW).unwrap();
        let report = exchange(&mut alice, &settings, &mut channel, Mode::CatchUp, ready)
            .await
            .unwrap();
        assert_eq!(report.accepted, 0);
        assert_eq!(report.duplicates, 1);
        assert_eq!(report.sent, 0);
        assert_eq!(alice.history().unwrap().len(), 1);
        assert_eq!(alice.pending_deliveries(NOW).unwrap()[0].wire, wire);
        assert_eq!(
            alice.pending_deliveries(NOW).unwrap()[0].operation,
            pending[0].operation
        );
        drop(alice);
        let alice = CheckpointVault::unlock(
            crate::mail_vault::Store::at(&owned.0.join("alice"), false).unwrap(),
            PASS,
            false,
        )
        .unwrap();
        assert_eq!(alice.history().unwrap().len(), 1);
        assert_eq!(
            alice.archive_checkpoint(NOW).unwrap().after.as_deref(),
            Some("item1")
        );
    }
    #[test]
    fn catch_up_full_outbox_and_foreign_settings_stop_before_transport() {
        let (_owned, mut alice, mut bob, mut settings) = pair();
        bob.enable_archive(NOW).unwrap();
        let mut first = alice
            .queue([80; 16], "start passive", "authenticated body", NOW, NOW)
            .unwrap();
        first.sent_at = 0; // The selected network codec supplies this marker.
        bob.receive_network(&first, NOW).unwrap();
        for id in 81..89 {
            bob.queue([id; 16], "pending", "immutable body", NOW, NOW)
                .unwrap();
        }
        assert_eq!(bob.pending_deliveries(NOW).unwrap().len(), 8);
        assert!(matches!(
            preflight(&bob, &settings, Mode::CatchUp, NOW),
            Err(Error::State)
        ));
        settings.account = "mallory@away.test".into();
        assert!(matches!(
            preflight(&bob, &settings, Mode::CatchUp, NOW),
            Err(Error::Account)
        ));
    }
    #[tokio::test(flavor = "current_thread")]
    async fn catch_up_total_stanza_budget_and_stale_local_token_stop() {
        let (owned, mut alice, mut bob, settings) = pair();
        bob.enable_archive(NOW).unwrap();
        let before = fs::read(owned.0.join("bob/mail.fkv")).unwrap();
        let mut channel = MamScript::new(vec![]);
        channel.presence = 32;
        let ready = preflight(&bob, &settings, Mode::CatchUp, NOW).unwrap();
        assert!(matches!(
            exchange(&mut bob, &settings, &mut channel, Mode::CatchUp, ready).await,
            Err(Error::Protocol)
        ));
        assert_eq!(fs::read(owned.0.join("bob/mail.fkv")).unwrap(), before);
        let ready = preflight(&bob, &settings, Mode::CatchUp, NOW).unwrap();
        let mut wire = alice
            .queue(
                [91; 16],
                "intervening commit",
                "authenticated body",
                NOW,
                NOW,
            )
            .unwrap();
        wire.sent_at = 0;
        bob.receive_archive(
            &bob.archive_checkpoint(NOW).unwrap(),
            "intervening",
            &wire,
            NOW,
        )
        .unwrap();
        let mut channel = MamScript::new(vec![]);
        assert!(matches!(
            exchange(&mut bob, &settings, &mut channel, Mode::CatchUp, ready).await,
            Err(Error::State)
        ));
        assert!(channel.sent.is_empty());
    }
    struct UnavailableCursor {
        buffered: Option<crate::mail_checkpoint::Wire>,
        sent: Vec<faction_xmpp::Element>,
        foreign: bool,
        wrong_id: bool,
        echo: bool,
    }
    impl Channel for UnavailableCursor {
        async fn send(&mut self, xml: &faction_xmpp::Element) -> Result<(), faction_xmpp::Error> {
            self.sent.push(xml.clone());
            Ok(())
        }
        async fn next(&mut self) -> Result<faction_xmpp::Element, faction_xmpp::Error> {
            if let Some(wire) = self.buffered.take() {
                let mut scripted = MamScript::new(vec![wire]);
                scripted.sent = self.sent.clone();
                scripted.offset = 1;
                return scripted.next().await;
            }
            let request = &self.sent[0];
            let mut children = vec![];
            if self.echo {
                children.push(request.children().next().unwrap().clone());
            }
            let condition = faction_xmpp::Element::builder(
                "item-not-found",
                "urn:ietf:params:xml:ns:xmpp-stanzas",
            )
            .build();
            children.push(
                faction_xmpp::Element::builder("error", "jabber:client")
                    .attr("type".try_into().unwrap(), "cancel")
                    .append(condition)
                    .build(),
            );
            Ok(faction_xmpp::Element::builder("iq", "jabber:client")
                .attr("type".try_into().unwrap(), "error")
                .attr(
                    "id".try_into().unwrap(),
                    if self.wrong_id {
                        "wrong"
                    } else {
                        request.attr("id").unwrap()
                    },
                )
                .attr(
                    "from".try_into().unwrap(),
                    if self.foreign {
                        "mallory@away.test"
                    } else {
                        request.attr("to").unwrap()
                    },
                )
                .attr("to".try_into().unwrap(), request.attr("to").unwrap())
                .append_all(children)
                .build())
        }
    }
    #[tokio::test(flavor = "current_thread")]
    async fn catch_up_saved_cursor_error_is_actionable_without_reset_or_retry() {
        for (foreign, wrong_id, echo) in [
            (false, false, false),
            (false, false, true),
            (true, false, false),
            (false, true, false),
        ] {
            let (owned, mut alice, mut bob, settings) = pair();
            bob.enable_archive(NOW).unwrap();
            let mut wire = alice
                .queue(
                    [101; 16],
                    "already retained",
                    "authenticated body",
                    NOW,
                    NOW,
                )
                .unwrap();
            wire.sent_at = 0;
            let token = bob.archive_checkpoint(NOW).unwrap();
            bob.receive_archive(&token, "saved-position", &wire, NOW)
                .unwrap();
            let token = bob.archive_checkpoint(NOW).unwrap();
            let before = fs::read(owned.0.join("bob/mail.fkv")).unwrap();
            let next = alice
                .queue(
                    [102; 16],
                    "buffered but uncommitted",
                    "authenticated body",
                    NOW,
                    NOW,
                )
                .unwrap();
            let mut channel = UnavailableCursor {
                buffered: Some(next),
                sent: vec![],
                foreign,
                wrong_id,
                echo,
            };
            let ready = preflight(&bob, &settings, Mode::CatchUp, NOW).unwrap();
            let actual = exchange(&mut bob, &settings, &mut channel, Mode::CatchUp, ready)
                .await
                .unwrap_err();
            assert_eq!(
                actual,
                if foreign || wrong_id {
                    Error::Protocol
                } else {
                    Error::ArchiveCursorUnavailable
                }
            );
            assert_eq!(channel.sent.len(), 1);
            assert_eq!(bob.archive_checkpoint(NOW).unwrap(), token);
            assert_eq!(fs::read(owned.0.join("bob/mail.fkv")).unwrap(), before);
            assert_eq!(
                channel.sent[0]
                    .get_child("query", crate::mail_archive::MAM)
                    .unwrap()
                    .get_child("set", crate::mail_archive::RSM)
                    .unwrap()
                    .get_child("after", crate::mail_archive::RSM)
                    .unwrap()
                    .text(),
                "saved-position"
            );
        }
        let (owned, _alice, mut bob, settings) = pair();
        bob.enable_archive(NOW).unwrap();
        let before = fs::read(owned.0.join("bob/mail.fkv")).unwrap();
        let mut channel = UnavailableCursor {
            buffered: None,
            sent: vec![],
            foreign: false,
            wrong_id: false,
            echo: false,
        };
        let ready = preflight(&bob, &settings, Mode::CatchUp, NOW).unwrap();
        assert_eq!(
            exchange(&mut bob, &settings, &mut channel, Mode::CatchUp, ready)
                .await
                .unwrap_err(),
            Error::Protocol
        );
        assert_eq!(fs::read(owned.0.join("bob/mail.fkv")).unwrap(), before);
        assert_eq!(channel.sent.len(), 1);
    }
    struct PresenceScript {
        read_after_pending: bool,
        sent: Vec<faction_xmpp::Element>,
        peer: String,
        device: u32,
        bundle: faction_omemo::Bundle,
        prekeys: Vec<(u32, [u8; 32])>,
    }
    impl Channel for PresenceScript {
        async fn send(&mut self, xml: &faction_xmpp::Element) -> Result<(), faction_xmpp::Error> {
            self.sent.push(xml.clone());
            Ok(())
        }
        async fn next(&mut self) -> Result<faction_xmpp::Element, faction_xmpp::Error> {
            let request = self.sent.last().unwrap();
            if request.is("message", "jabber:client") {
                self.read_after_pending = true;
            }
            let id = request.attr("id").unwrap_or("");
            if id == "own-devices" {
                return Ok("<iq xmlns='jabber:client' type='error' id='own-devices'><error><item-not-found xmlns='urn:ietf:params:xml:ns:xmpp-stanzas'/></error></iq>".parse().unwrap());
            }
            if id == "pub-bundle" || id == "pub-devices" {
                return Ok(
                    format!("<iq xmlns='jabber:client' type='result' id='{id}'/>")
                        .parse()
                        .unwrap(),
                );
            }
            let publication = if id == "peer-devices" {
                crate::mail_wire::devices_publish(id, &self.peer, &[self.device]).unwrap()
            } else if id == "peer-bundle" {
                crate::mail_wire::bundle_publish(
                    id,
                    &self.peer,
                    self.device,
                    &self.bundle,
                    &self.prekeys,
                )
                .unwrap()
            } else {
                return std::future::pending().await;
            };
            let publish = publication
                .get_child("pubsub", "http://jabber.org/protocol/pubsub")
                .unwrap()
                .get_child("publish", "http://jabber.org/protocol/pubsub")
                .unwrap();
            let items =
                faction_xmpp::Element::builder("items", "http://jabber.org/protocol/pubsub")
                    .attr("node".try_into().unwrap(), publish.attr("node").unwrap())
                    .append_all(publish.children().cloned())
                    .build();
            let pubsub =
                faction_xmpp::Element::builder("pubsub", "http://jabber.org/protocol/pubsub")
                    .append(items)
                    .build();
            Ok(faction_xmpp::Element::builder("iq", "jabber:client")
                .attr("type".try_into().unwrap(), "result")
                .attr("id".try_into().unwrap(), id)
                .attr("from".try_into().unwrap(), self.peer.as_str())
                .attr("to".try_into().unwrap(), request.attr("from").unwrap())
                .append(pubsub)
                .build())
        }
    }
    #[tokio::test(flavor = "current_thread")]
    async fn archive_enabled_modes_avoid_presence_while_legacy_v2_keeps_presence_and_pending_is_exact()
     {
        for archive in [false, true] {
            for mode in [Mode::Publish, Mode::Prepare, Mode::Sync] {
                let (owned, mut alice, mut bob, mut settings) = pair();
                let (vault, peer) = if mode == Mode::Prepare {
                    (&mut bob, &mut alice)
                } else {
                    settings.account = "alice@home.test".into();
                    settings.domain = "home.test".into();
                    (&mut alice, &mut bob)
                };
                if archive {
                    vault.enable_archive(NOW).unwrap();
                }
                let pending = if mode == Mode::Sync {
                    Some(
                        vault
                            .queue(
                                [111; 16],
                                "pending encrypted subject",
                                "retained immutable body",
                                NOW,
                                NOW,
                            )
                            .unwrap(),
                    )
                } else {
                    None
                };
                let cursor = if archive {
                    Some(vault.archive_checkpoint(NOW).unwrap())
                } else {
                    None
                };
                let before = fs::read(owned.0.join(if mode == Mode::Prepare {
                    "bob/mail.fkv"
                } else {
                    "alice/mail.fkv"
                }))
                .unwrap();
                let peer_state = peer.inspection().unwrap();
                let peer_device = peer_state.local_device;
                let peer_address = peer.legacy().unwrap().home.clone();
                let (bundle, prekeys) = peer.publication(NOW).unwrap();
                let mut channel = PresenceScript {
                    read_after_pending: false,
                    sent: vec![],
                    peer: peer_address,
                    device: peer_device,
                    bundle,
                    prekeys,
                };
                let ready = preflight(vault, &settings, mode, NOW).unwrap();
                let report = exchange(vault, &settings, &mut channel, mode, ready)
                    .await
                    .unwrap();
                assert_eq!(
                    channel
                        .sent
                        .iter()
                        .filter(|e| e.is("presence", "jabber:client"))
                        .count(),
                    usize::from(!archive),
                    "archive-enabled explicit send/publication/preparation must avoid normal offline-queue release"
                );
                let messages: Vec<_> = channel
                    .sent
                    .iter()
                    .filter(|e| e.is("message", "jabber:client"))
                    .collect();
                if let Some(wire) = pending {
                    assert_eq!(messages.len(), 1);
                    assert_eq!(
                        *messages[0],
                        crate::mail_wire::message(&wire, [111; 16]).unwrap()
                    );
                    assert_eq!(vault.pending_deliveries(NOW).unwrap()[0].wire, wire);
                    assert_eq!(report.sent, 1);
                    assert_eq!(
                        channel.read_after_pending, !archive,
                        "archive-enabled send returns after persisted ciphertext writes without another live read"
                    );
                } else {
                    assert!(messages.is_empty());
                }
                if let Some(cursor) = cursor {
                    assert_eq!(vault.archive_checkpoint(NOW).unwrap(), cursor);
                }
                if mode != Mode::Prepare {
                    assert_eq!(fs::read(owned.0.join("alice/mail.fkv")).unwrap(), before);
                }
            }
        }
    }
    #[tokio::test(flavor = "current_thread")]
    async fn archive_enabled_modes_reject_interleaved_live_encrypted_before_any_commit() {
        for mode in [Mode::Publish, Mode::Prepare, Mode::Sync] {
            let (owned, mut alice, mut bob, settings) = pair();
            bob.enable_archive(NOW).unwrap();
            let wire = alice
                .queue(
                    [112; 16],
                    "unqueried live message",
                    "authenticated body",
                    NOW,
                    NOW,
                )
                .unwrap();
            let before = fs::read(owned.0.join("bob/mail.fkv")).unwrap();
            let cursor = bob.archive_checkpoint(NOW).unwrap();
            let mut channel = interleaved(
                crate::mail_wire::message(&wire, [112; 16]).unwrap(),
                std::time::Duration::ZERO,
            );
            let ready = preflight(&bob, &settings, mode, NOW).unwrap();
            assert!(
                matches!(
                    exchange(&mut bob, &settings, &mut channel, mode, ready).await,
                    Err(Error::Protocol)
                ),
                "opted-in archive receive requires matched MAM forwarding and fin"
            );
            assert!(bob.history().unwrap().is_empty());
            assert_eq!(bob.archive_checkpoint(NOW).unwrap(), cursor);
            assert_eq!(fs::read(owned.0.join("bob/mail.fkv")).unwrap(), before);
            assert_eq!(
                channel.sent.len(),
                1,
                "reject before later publication or pending writes"
            );
        }
    }
    fn attachment_fixture() -> (faction_omemo::attachment::Descriptor, Vec<u8>) {
        let encrypted =
            faction_omemo::blob::encrypt(b"manual supplied attachment bytes\0\xff").unwrap();
        (
            faction_omemo::attachment::Descriptor {
                name: zeroize::Zeroizing::new("remote-name-never-selected.bin".into()),
                media_type: zeroize::Zeroizing::new("application/octet-stream".into()),
                size: encrypted.size,
                hash: encrypted.hash,
                key: encrypted.key,
                iv: encrypted.iv,
                locator: zeroize::Zeroizing::new("https://blob.invalid/inert-no-fetch".into()),
            },
            encrypted.ciphertext,
        )
    }
    struct AttachmentWriteScript {
        inner: PresenceScript,
        fail_message: bool,
    }
    #[tokio::test(flavor = "current_thread")]
    async fn ordinary_sync_skips_managed_private_attachment_but_sends_text() {
        let (_owned, mut alice, bob, _) = pair();
        alice.enable_attachments().unwrap();
        alice.enable_archive(NOW).unwrap();
        let (mut descriptor, _) = attachment_fixture();
        *descriptor.locator = format!("urn:faction:blob:1:{}", "ab".repeat(32));
        alice
            .queue_attachment(
                [124; 16],
                "private attachment",
                "wait for commit",
                &descriptor,
                NOW,
                NOW,
            )
            .unwrap();
        let text = alice
            .queue([125; 16], "ordinary text", "independent delivery", NOW, NOW)
            .unwrap();
        let settings = Settings {
            account: "alice@home.test".into(),
            endpoint: "127.0.0.1:9".parse().unwrap(),
            domain: "home.test".into(),
            ca: vec![],
            pin: [0; 32],
        };
        let (bundle, prekeys) = bob.publication(NOW).unwrap();
        let mut channel = PresenceScript {
            read_after_pending: false,
            sent: vec![],
            peer: "bob@away.test".into(),
            device: 202,
            bundle,
            prekeys,
        };
        let ready = preflight(&alice, &settings, Mode::Sync, NOW).unwrap();
        let report = exchange(&mut alice, &settings, &mut channel, Mode::Sync, ready)
            .await
            .unwrap();
        assert_eq!(report.sent, 1);
        let messages: Vec<_> = channel
            .sent
            .iter()
            .filter(|v| v.is("message", "jabber:client"))
            .collect();
        assert_eq!(messages.len(), 1);
        assert_eq!(
            *messages[0],
            crate::mail_wire::message(&text, [125; 16]).unwrap()
        );
        assert_eq!(alice.pending(NOW).unwrap().len(), 2);
    }
    impl Channel for AttachmentWriteScript {
        async fn send(&mut self, xml: &faction_xmpp::Element) -> Result<(), faction_xmpp::Error> {
            if self.fail_message && xml.is("message", "jabber:client") {
                return Err(faction_xmpp::Error::Lost);
            }
            self.inner.send(xml).await
        }
        async fn next(&mut self) -> Result<faction_xmpp::Element, faction_xmpp::Error> {
            self.inner.next().await
        }
    }
    #[tokio::test(flavor = "current_thread")]
    async fn attachment_manual_bytes_home_delivery_live_archive_restart_and_explicit_save() {
        let (owned, mut alice, mut bob, bob_settings) = pair();
        let marker = b"Owned issue 258 scripted home manual-byte fixture";
        fs::write(owned.0.join("OWNER258"), marker).unwrap();
        let selected = owned.0.join("selected258");
        fs::create_dir(&selected).unwrap();
        fs::set_permissions(&selected, fs::Permissions::from_mode(0o700)).unwrap();
        alice.enable_attachments().unwrap();
        bob.enable_attachments().unwrap();
        // Archive-enabled sender Sync writes persisted frames then returns; the
        // receiver first proves the existing live Channel path independently.
        alice.enable_archive(NOW).unwrap();
        let (descriptor, ciphertext) = attachment_fixture();
        let first = alice
            .queue_attachment(
                [121; 16],
                "attachment",
                "manual bytes",
                &descriptor,
                NOW,
                NOW,
            )
            .unwrap();
        drop(alice);
        let mut alice = CheckpointVault::unlock(
            crate::mail_vault::Store::at(&owned.0.join("alice"), false).unwrap(),
            PASS,
            false,
        )
        .unwrap();
        assert!(alice.pending(NOW).unwrap() == [first.clone()]);
        assert!(
            alice
                .queue_attachment(
                    [121; 16],
                    "attachment",
                    "manual bytes",
                    &descriptor,
                    NOW,
                    NOW
                )
                .unwrap()
                == first
        );
        let alice_settings = Settings {
            account: "alice@home.test".into(),
            endpoint: "127.0.0.1:9".parse().unwrap(),
            domain: "home.test".into(),
            ca: vec![],
            pin: [0; 32],
        };
        let (bundle, prekeys) = bob.publication(NOW).unwrap();
        let mut outbound = AttachmentWriteScript {
            inner: PresenceScript {
                read_after_pending: false,
                sent: vec![],
                peer: "bob@away.test".into(),
                device: 202,
                bundle,
                prekeys,
            },
            fail_message: true,
        };
        let before = fs::read(owned.0.join("alice/mail.fkv")).unwrap();
        let ready = preflight(&alice, &alice_settings, Mode::Sync, NOW).unwrap();
        assert!(matches!(
            exchange(
                &mut alice,
                &alice_settings,
                &mut outbound,
                Mode::Sync,
                ready
            )
            .await,
            Err(Error::Transport(faction_xmpp::Error::Lost))
        ));
        assert!(fs::read(owned.0.join("alice/mail.fkv")).unwrap() == before);
        assert!(alice.pending(NOW).unwrap() == [first.clone()]);
        outbound.fail_message = false;
        outbound.inner.sent.clear();
        let ready = preflight(&alice, &alice_settings, Mode::Sync, NOW).unwrap();
        let report = exchange(
            &mut alice,
            &alice_settings,
            &mut outbound,
            Mode::Sync,
            ready,
        )
        .await
        .unwrap();
        assert_eq!(report.sent, 1);
        assert!(alice.pending(NOW).unwrap() == [first.clone()]);
        let delivered = outbound
            .inner
            .sent
            .iter()
            .find(|xml| xml.is("message", "jabber:client"))
            .unwrap()
            .clone();
        assert!(delivered == crate::mail_wire::message(&first, [121; 16]).unwrap());
        let mut live = interleaved(delivered.clone(), std::time::Duration::ZERO);
        live.reads.insert(1, (std::time::Duration::ZERO, delivered));
        let ready = preflight(&bob, &bob_settings, Mode::Publish, NOW).unwrap();
        let report = exchange(&mut bob, &bob_settings, &mut live, Mode::Publish, ready)
            .await
            .unwrap();
        assert_eq!(report.accepted, 1);
        assert_eq!(report.duplicates, 1);
        assert_eq!(bob.history().unwrap().len(), 1);
        bob.enable_archive(NOW).unwrap();
        let second = alice
            .queue_attachment(
                [122; 16],
                "archive attachment",
                "manual bytes",
                &descriptor,
                NOW,
                NOW,
            )
            .unwrap();
        let mut damaged = alice
            .queue_attachment(
                [123; 16],
                "bad archive frame",
                "manual bytes",
                &descriptor,
                NOW,
                NOW,
            )
            .unwrap();
        damaged.payload[0] ^= 1;
        let mut archive = MamScript::new(vec![first.clone(), second, damaged]);
        let ready = preflight(&bob, &bob_settings, Mode::CatchUp, NOW).unwrap();
        assert!(matches!(
            exchange(&mut bob, &bob_settings, &mut archive, Mode::CatchUp, ready).await,
            Err(Error::State)
        ));
        assert_eq!(bob.history().unwrap().len(), 2);
        assert!(bob.archive_checkpoint(NOW).unwrap().after.as_deref() == Some("item2"));
        drop(bob);
        let bob = CheckpointVault::unlock(
            crate::mail_vault::Store::at(&owned.0.join("bob"), false).unwrap(),
            PASS,
            false,
        )
        .unwrap();
        assert!(bob.archive_checkpoint(NOW).unwrap().after.as_deref() == Some("item2"));
        for index in 0..2 {
            let frame = bob.history().unwrap()[index].received_id().unwrap();
            let verified =
                crate::mail_attachments::verify_received(&bob, index, frame, &ciphertext).unwrap();
            assert!(verified.as_bytes() == b"manual supplied attachment bytes\0\xff");
            let destination = selected.join(format!("explicit-{index}"));
            crate::mail_attachments::save_received(&bob, index, frame, &ciphertext, &destination)
                .unwrap();
            assert!(fs::read(&destination).unwrap() == b"manual supplied attachment bytes\0\xff");
            assert_eq!(fs::metadata(destination).unwrap().mode() & 0o7777, 0o600);
        }
        assert_eq!(fs::read_dir(&selected).unwrap().count(), 2);
        assert!(!selected.join("remote-name-never-selected.bin").exists());
        // Authenticated own archive echo remains a duplicate and never ACKs.
        let mut echo = MamScript::new(vec![first.clone()]);
        let ready = preflight(&alice, &alice_settings, Mode::CatchUp, NOW).unwrap();
        let report = exchange(&mut alice, &alice_settings, &mut echo, Mode::CatchUp, ready)
            .await
            .unwrap();
        assert_eq!(report.duplicates, 1);
        assert!(alice.pending(NOW).unwrap()[0] == first);
        drop(alice);
        drop(bob);
        assert!(fs::read(owned.0.join("OWNER258")).unwrap() == marker);
        let root = owned.0.clone();
        drop(owned);
        assert!(!root.exists());
    }
    #[test]
    fn attachment_poisoned_history_fails_before_any_save_action() {
        let (owned, mut alice, mut bob, _settings) = pair();
        let marker = b"Owned issue 258 poisoned bridge fixture";
        fs::write(owned.0.join("OWNER258"), marker).unwrap();
        alice.enable_attachments().unwrap();
        bob.enable_attachments().unwrap();
        let (descriptor, ciphertext) = attachment_fixture();
        let wire = alice
            .queue_attachment(
                [124; 16],
                "attachment",
                "manual bytes",
                &descriptor,
                NOW,
                NOW,
            )
            .unwrap();
        bob.receive(&wire, NOW).unwrap();
        let frame = bob.history().unwrap()[0].received_id().unwrap();
        bob.fail_once(crate::mail_checkpoint::Fault::BeforeWrite);
        assert!(bob.revoke().is_err());
        let selected = owned.0.join("uncreated-destination");
        assert_eq!(
            crate::mail_attachments::save_received(&bob, 0, frame, &ciphertext, &selected),
            Err(crate::mail_attachments::Error::State)
        );
        assert!(!selected.exists());
        assert!(fs::read(owned.0.join("OWNER258")).unwrap() == marker);
        drop(alice);
        drop(bob);
        let root = owned.0.clone();
        drop(owned);
        assert!(!root.exists());
    }
}
