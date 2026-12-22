//! Common private channel and process barriers for both opt-in IRC fixtures.
use super::transport::{Client, Message};
type Result<T> = std::result::Result<T, &'static str>;
use std::{
    collections::HashSet,
    fs::{self, OpenOptions},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::PathBuf,
    thread,
    time::{Duration, Instant},
};
pub(super) const CHANNEL: &str = "#shared";
pub(super) const OWNER: &str = "blackbbs";
pub(super) const SUBSCRIBER: &str = "vaultbbs";

pub(super) fn joined(m: &Message, nick: &str) -> Result<()> {
    if m.command != "JOIN"
        || m.nick.as_deref() != Some(nick)
        || m.params.len() != 3
        || m.params[0] != CHANNEL
        || m.params[1] != nick
        || m.account.as_deref().is_some_and(|account| account != nick)
    {
        return Err("unexpected participant or unauthenticated extended JOIN");
    }
    Ok(())
}
pub(super) fn channel_modes(m: &Message, nick: &str) -> Result<()> {
    if m.command != "324"
        || m.nick.is_some()
        || m.params.len() != 3
        || m.params[0] != nick
        || m.params[1] != CHANNEL
        || !m.params[2].starts_with('+')
    {
        return Err("invalid channel mode proof");
    }
    let modes: HashSet<_> = m.params[2][1..].chars().collect();
    if modes != ['C', 'i', 'n', 's', 't'].into_iter().collect() || m.params[2].len() != 6 {
        return Err("required private channel modes absent or changed");
    }
    Ok(())
}
pub(super) struct Roster {
    nick: String,
    expected: HashSet<String>,
    names: HashSet<String>,
    ended: bool,
}
impl Roster {
    pub(super) fn new(nick: &str, expected: &[&str]) -> Self {
        Self {
            nick: nick.into(),
            expected: expected.iter().map(|s| (*s).into()).collect(),
            names: HashSet::new(),
            ended: false,
        }
    }
    pub(super) fn observe(&mut self, m: &Message) -> Result<bool> {
        if self.ended || m.nick.is_some() || m.params.first() != Some(&self.nick) {
            return Err("unexpected or repeated roster proof");
        }
        match m.command.as_str() {
            "353"
                if m.params.len() == 4
                    && ["=", "@"].contains(&m.params[1].as_str())
                    && m.params[2] == CHANNEL =>
            {
                let mut any = false;
                for name in m.params[3].split_ascii_whitespace() {
                    any = true;
                    let name = name.trim_start_matches(['~', '&', '@', '%', '+']);
                    if !self.expected.contains(name) || !self.names.insert(name.into()) {
                        return Err(
                            "unexpected participant, case collision or duplicate in roster",
                        );
                    }
                }
                if !any {
                    return Err("empty roster frame");
                }
                Ok(false)
            }
            "366"
                if m.params.len() == 3 && m.params[1] == CHANNEL && self.names == self.expected =>
            {
                self.ended = true;
                Ok(true)
            }
            _ => Err("incomplete or invalid exact roster"),
        }
    }
}
pub(super) fn roster(
    client: &mut Client,
    nick: &str,
    expected: &[&str],
    initial: bool,
) -> Result<()> {
    let mut roster = Roster::new(nick, expected);
    for _ in 0..8 {
        let m = client.next()?;
        if initial
            && m.command == "331"
            && m.nick.is_none()
            && m.params.len() == 3
            && m.params[0] == nick
            && m.params[1] == CHANNEL
        {
            continue;
        }
        if roster.observe(&m)? {
            return Ok(());
        }
    }
    Err("roster response budget exhausted")
}
pub(super) fn local_join(client: &mut Client, nick: &str, expected: &[&str]) -> Result<()> {
    client.send("JOIN #shared")?;
    joined(&client.next()?, nick)?;
    roster(client, nick, expected, true)
}
pub(super) fn invite(client: &mut Client) -> Result<()> {
    client.send("INVITE vaultbbs #shared")?;
    let m = client.next()?;
    if m.command != "341" || m.nick.is_some() || m.params != [OWNER, SUBSCRIBER, CHANNEL] {
        return Err("owner invitation was not confirmed");
    }
    joined(&client.next()?, SUBSCRIBER)
}
pub(super) fn accept_invite(client: &mut Client) -> Result<()> {
    let m = client.next()?;
    if m.command != "INVITE"
        || m.nick.as_deref() != Some(OWNER)
        || m.account.as_deref().is_some_and(|account| account != OWNER)
        || m.params != [SUBSCRIBER, CHANNEL]
    {
        return Err("unexpected invitation");
    }
    local_join(client, SUBSCRIBER, &[OWNER, SUBSCRIBER])
}
pub(super) fn denied_join(client: &mut Client, banned: bool) -> Result<()> {
    client.send("JOIN #shared")?;
    let m = client.next()?;
    if !(m.command == "473" || (banned && m.command == "474"))
        || m.nick.is_some()
        || m.params.len() != 3
        || m.params[0] != SUBSCRIBER
        || m.params[1] != CHANNEL
    {
        return Err("unauthorized or banned JOIN was not denied");
    }
    Ok(())
}
struct BarrierFiles {
    ready: PathBuf,
    go: PathBuf,
}
impl Drop for BarrierFiles {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.ready);
        let _ = fs::remove_file(&self.go);
    }
}
pub(super) fn barrier(number: u8) -> Result<()> {
    let cwd = std::env::current_dir().map_err(|_| "missing private process directory")?;
    let metadata = fs::symlink_metadata(&cwd).map_err(|_| "missing process directory")?;
    if !metadata.is_dir() || metadata.mode() & 0o077 != 0 {
        return Err("process directory must be private");
    }
    let files = BarrierFiles {
        ready: cwd.join(format!("ready-{number}")),
        go: cwd.join(format!("go-{number}")),
    };
    if files.go.exists() {
        return Err("barrier must be fresh");
    }
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&files.ready)
        .map_err(|_| "cannot create fresh barrier")?;
    let deadline = Instant::now() + Duration::from_secs(18);
    loop {
        if let Ok(metadata) = fs::symlink_metadata(&files.go) {
            if metadata.is_file() && metadata.len() == 0 {
                return Ok(());
            }
            return Err("invalid barrier release");
        }
        if Instant::now() >= deadline {
            return Err("barrier timed out");
        }
        thread::sleep(Duration::from_millis(25));
    }
}
// The pinned daemon emits 221 after the MOTD and 329 immediately after
// the channel-mode proof. Neither grants membership or operator authority.
pub(super) fn user_modes(m: &Message, nick: &str) -> Result<()> {
    if m.command != "221"
        || m.nick.is_some()
        || m.params.len() != 2
        || m.params[0] != nick
        || !matches!(m.params[1].as_str(), "+Zi" | "+iZ")
    {
        return Err("unexpected service user modes");
    }
    Ok(())
}
pub(super) fn creation_time(m: &Message, nick: &str) -> Result<()> {
    if m.command != "329"
        || m.nick.is_some()
        || m.params.len() != 3
        || m.params[0] != nick
        || m.params[1] != CHANNEL
        || m.params[2].parse::<u64>().is_err()
    {
        return Err("unexpected channel creation reply");
    }
    Ok(())
}
