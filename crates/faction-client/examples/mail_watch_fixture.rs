//! Owned synthetic worker qualification. Never a product unlock/input path.
use faction_client::{
    mail_checkpoint::{CheckpointVault, Direction, Wire},
    mail_data::{Data, hex, invalid},
    mail_network::Settings,
    mail_vault::Store,
    mail_watch::{ReviewedBinding, Snapshot, StartRequest, Status, StopReason, WatchController},
};
use std::{
    fs,
    io::{self, BufRead, Read, Write},
    os::unix::fs::PermissionsExt,
    path::Path,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use zeroize::Zeroizing;

fn secret(input: &mut impl BufRead) -> io::Result<Zeroizing<String>> {
    let mut line = Zeroizing::new(String::new());
    input.take(130).read_line(&mut line)?;
    if !line.ends_with('\n') || line.len() > 129 {
        return Err(invalid());
    }
    line.pop();
    if line.ends_with('\r') {
        line.pop();
    }
    Ok(line)
}
fn open(root: &Path, name: &str, pass: &[u8]) -> io::Result<CheckpointVault> {
    CheckpointVault::unlock(Store::at(&root.join(name), false)?, pass, false)
}
fn write(root: &Path, name: &str, bytes: &[u8]) -> io::Result<()> {
    fs::write(root.join(name), bytes)?;
    fs::set_permissions(root.join(name), fs::Permissions::from_mode(0o600))
}
fn frame(wire: &Wire, operation: [u8; 16]) -> io::Result<String> {
    let mut bytes = Vec::new();
    faction_client::mail_wire::message(wire, operation)?
        .write_to(&mut bytes)
        .map_err(|_| invalid())?;
    String::from_utf8(bytes).map_err(|_| invalid())
}
fn seed(root: &Path, pass: &[u8], now: u64, tracking: bool) -> io::Result<()> {
    let (mut alice, _) = CheckpointVault::create(
        Store::at(&root.join("sender"), true)?,
        Data::new("alice@home.test".into())?,
        pass,
        101,
        now,
    )?;
    let (mut bob, recovery) = CheckpointVault::create(
        Store::at(&root.join("receiver"), true)?,
        Data::new("bob@away.test".into())?,
        pass,
        202,
        now,
    )?;
    let a = alice.bundle()?;
    let b = bob.bundle()?;
    alice.enroll(
        "bob@away.test",
        202,
        &format!("ed25519:{}", hex(&b.identity)),
        now,
    )?;
    bob.enroll(
        "alice@home.test",
        101,
        &format!("ed25519:{}", hex(&a.identity)),
        now,
    )?;
    alice.enable_archive(now)?;
    bob.enable_archive(now)?;
    if tracking {
        bob.enable_read_tracking()?;
    }
    alice.start(&b, now)?;
    let bootstrap = alice.queue(
        [1; 16],
        "owned bootstrap",
        "authenticated bootstrap body",
        now,
        now,
    )?;
    let mut wire = bootstrap.clone();
    wire.sent_at = 0;
    bob.receive_archive(&bob.archive_checkpoint(now)?, "fixture1-1", &wire, now)?;
    let received = bob.history()?[0].received_id().ok_or_else(invalid)?;
    if tracking {
        bob.mark_read(0, received)?;
    }
    let reply = bob.queue(
        [2; 16],
        "owned pending reply",
        "authenticated reply body",
        now,
        now,
    )?;
    let mut arrived = reply.clone();
    arrived.sent_at = 0;
    alice.receive_network(&arrived, now)?;
    let first = alice.queue(
        [3; 16],
        "owned fresh one",
        "authenticated fresh body one",
        now,
        now,
    )?;
    let second = alice.queue(
        [4; 16],
        "owned fresh two",
        "authenticated fresh body two",
        now,
        now,
    )?;
    for (name, wire, op) in [
        ("bootstrap.xml", &bootstrap, [1; 16]),
        ("reply.xml", &reply, [2; 16]),
        ("first.xml", &first, [3; 16]),
        ("second.xml", &second, [4; 16]),
    ] {
        write(root, name, frame(wire, op)?.as_bytes())?;
    }
    write(root, "recovery.bin", &*recovery)?;
    println!("seeded");
    Ok(())
}
fn inspect(root: &Path, pass: &[u8], now: u64) -> io::Result<()> {
    let vault = open(root, "receiver", pass)?;
    let summary = vault.read_summary()?;
    let mut records = String::new();
    for (index, row) in vault.history()?.iter().enumerate() {
        let read = row
            .received_id()
            .map(|id| vault.received_read(index, id))
            .transpose()?
            .flatten();
        records.push_str(&format!(
            "{}|{}|{}|{}|{:?}\n",
            if row.direction == Direction::Received {
                "received"
            } else {
                "sent"
            },
            row.subject.as_str(),
            row.body.as_str(),
            row.sent_at,
            read
        ));
    }
    let pending = vault
        .inspect_outbox()?
        .into_iter()
        .map(|r| hex(&r.operation))
        .collect::<Vec<_>>()
        .join(",");
    let cursor = vault
        .archive_checkpoint(now)
        .ok()
        .and_then(|a| a.after)
        .unwrap_or_default();
    write(
        root,
        "inspection.private",
        format!(
            "received={}\nretained={}\nunread={:?}\npending={}\ncursor={}\n{}",
            summary.received, summary.retained, summary.unread, pending, cursor, records
        )
        .as_bytes(),
    )?;
    println!("inspected");
    Ok(())
}
fn complete(worker: &mut WatchController, stop_on_success: bool) -> io::Result<Snapshot> {
    let limit = Instant::now() + Duration::from_secs(15);
    loop {
        let snapshot = worker.snapshot();
        if stop_on_success && snapshot.last_success.is_some() {
            worker.request_stop(StopReason::LocalStop);
        }
        if let Some(final_state) = worker.reap() {
            return Ok(final_state);
        }
        if Instant::now() >= limit {
            worker.request_stop(StopReason::LocalStop);
            return Err(invalid());
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}
fn watch(
    root: &Path,
    pass: Zeroizing<String>,
    home: Zeroizing<String>,
    case: &str,
    now: u64,
    input: &mut impl BufRead,
) -> io::Result<()> {
    let config = root.join("receiver.toml");
    let settings = Settings::load(&config)?;
    let mut vault = open(root, "receiver", pass.as_bytes())?;
    let reviewed = ReviewedBinding::capture(&vault, &settings, now)?;
    match case {
        "revoked" => vault.revoke()?,
        "recovered" => {
            drop(vault);
            let key = Zeroizing::new(fs::read(root.join("recovery.bin"))?);
            vault = CheckpointVault::unlock(Store::at(&root.join("receiver"), false)?, &key, true)?;
        }
        "full" => {
            for i in 0..7 {
                vault.queue(
                    [10 + i; 16],
                    "owned fill",
                    "owned bounded outbox body",
                    now,
                    now,
                )?;
            }
        }
        "expired" | "good" | "partial" | "dedup" | "tracking-off" | "changed-config" => (),
        _ => return Err(invalid()),
    }
    drop(vault);
    drop(settings);
    if case == "changed-config" {
        let mut raw = fs::read_to_string(&config)?;
        let offset = raw.find("pin = \"").ok_or_else(invalid)? + 7;
        let different = if &raw[offset..offset + 2] == "ff" {
            "00"
        } else {
            "ff"
        };
        raw.replace_range(offset..offset + 2, different);
        write(root, "receiver.toml", raw.as_bytes())?;
    }
    let consent_at = if case == "expired" {
        Instant::now() - Duration::from_secs(120)
    } else {
        Instant::now()
    };
    let request = StartRequest {
        consent_at,
        store_path: root.join("receiver"),
        config_path: config,
        reviewed,
        checkpoint_password: Zeroizing::new(pass.as_bytes().to_vec()),
        home_password: home,
    };
    drop(pass);
    let mut worker = WatchController::start(request)?;
    let limit = Instant::now() + Duration::from_secs(10);
    loop {
        let snapshot = worker.snapshot();
        if snapshot.status == Status::Ready {
            println!("ready");
            io::stdout().flush()?;
            let line = secret(input)?;
            if line.as_str() != "activate" {
                worker.request_stop(StopReason::LocalStop);
            } else {
                worker.activate().map_err(|_| invalid())?;
            }
            break;
        }
        if snapshot.status == Status::Finished {
            break;
        }
        if Instant::now() >= limit {
            worker.request_stop(StopReason::LocalStop);
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    let final_state = complete(&mut worker, true)?;
    println!("{:?}", final_state);
    if final_state.status != Status::Finished || worker.is_alive() {
        return Err(invalid());
    }
    Ok(())
}
fn run() -> io::Result<()> {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    if args.len() < 2 || args.len() > 3 {
        return Err(invalid());
    }
    let root = Path::new(&args[1]);
    if !root.is_absolute()
        || root.symlink_metadata()?.file_type().is_symlink()
        || fs::metadata(root)?.permissions().mode() & 0o777 != 0o700
        || fs::read(root.join("OWNED"))? != b"Owned issue356 foreground conversation fixture\n"
    {
        return Err(invalid());
    }
    let mut input = io::stdin().lock();
    let pass = secret(&mut input)?;
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| invalid())?
        .as_secs();
    match args[0].as_str() {
        "seed" => seed(
            root,
            pass.as_bytes(),
            now,
            args.get(2).is_none_or(|mode| mode != "tracking-off"),
        ),
        "inspect" => inspect(root, pass.as_bytes(), now),
        "watch" if args.len() == 3 => {
            let home = secret(&mut input)?;
            watch(root, pass, home, &args[2], now, &mut input)
        }
        _ => Err(invalid()),
    }
}
fn main() {
    if run().is_err() {
        std::process::exit(1);
    }
}
