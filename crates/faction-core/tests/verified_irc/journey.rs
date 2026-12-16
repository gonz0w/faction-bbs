//! Opt-in disposable two-process journey. Normal cargo tests never start services.
use super::{
    policy::Node,
    transport::{Client, Message},
};

#[test]
#[ignore = "requires the isolated verified IRC runner and synthetic credentials"]
fn board_adapter() {
    if let Err(error) = run() {
        panic!("{error}");
    }
}

type Result<T> = std::result::Result<T, &'static str>;
use std::{
    collections::HashSet,
    fs::{self, OpenOptions},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::PathBuf,
    thread,
    time::{Duration, Instant},
};
const CHANNEL: &str = "#shared";
const OWNER: &str = "blackbbs";
const SUBSCRIBER: &str = "vaultbbs";

fn authenticated_text<'a>(m: &'a Message, peer: &str) -> Result<&'a str> {
    if m.command != "PRIVMSG"
        || m.params.len() != 2
        || m.params[0] != CHANNEL
        || m.nick.as_deref() != Some(peer)
        || m.account.as_deref() != Some(peer)
    {
        return Err("shared line lacks exact authenticated origin and target");
    }
    Ok(&m.params[1])
}
fn handshake_epoch<'a>(verb: &str, payload: &'a str) -> Result<&'a str> {
    let (actual, epoch) = payload.split_once(' ').ok_or("invalid handshake")?;
    if actual != verb
        || epoch.len() != 32
        || !epoch
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err("invalid handshake generation");
    }
    Ok(epoch)
}
fn joined(m: &Message, nick: &str) -> Result<()> {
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
fn channel_modes(m: &Message, nick: &str) -> Result<()> {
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
struct Roster {
    nick: String,
    expected: HashSet<String>,
    names: HashSet<String>,
    ended: bool,
}
impl Roster {
    fn new(nick: &str, expected: &[&str]) -> Self {
        Self {
            nick: nick.into(),
            expected: expected.iter().map(|s| (*s).into()).collect(),
            names: HashSet::new(),
            ended: false,
        }
    }
    fn observe(&mut self, m: &Message) -> Result<bool> {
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
fn roster(client: &mut Client, nick: &str, expected: &[&str], initial: bool) -> Result<()> {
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
fn local_join(client: &mut Client, nick: &str, expected: &[&str]) -> Result<()> {
    client.send("JOIN #shared")?;
    joined(&client.next()?, nick)?;
    roster(client, nick, expected, true)
}
fn invite(client: &mut Client) -> Result<()> {
    client.send("INVITE vaultbbs #shared")?;
    let m = client.next()?;
    if m.command != "341" || m.nick.is_some() || m.params != [OWNER, SUBSCRIBER, CHANNEL] {
        return Err("owner invitation was not confirmed");
    }
    joined(&client.next()?, SUBSCRIBER)
}
fn accept_invite(client: &mut Client) -> Result<()> {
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
fn denied_join(client: &mut Client, banned: bool) -> Result<()> {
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
fn mode_event(m: &Message, mode: &str) -> Result<()> {
    if m.command != "MODE"
        || m.nick.as_deref() != Some(OWNER)
        || m.account.as_deref().is_some_and(|account| account != OWNER)
        || m.params != [CHANNEL, mode, "vaultbbs!*@*"]
    {
        return Err("unexpected moderation mode event");
    }
    Ok(())
}
fn ban_list(client: &mut Client, banned: bool) -> Result<()> {
    client.send("MODE #shared +b")?;
    if banned {
        let m = client.next()?;
        if m.command != "367"
            || m.nick.is_some()
            || m.params.len() != 5
            || m.params[0] != OWNER
            || m.params[1] != CHANNEL
            || m.params[2] != "vaultbbs!*@*"
        {
            return Err("ban list did not prove exact participant ban");
        }
    }
    let m = client.next()?;
    if m.command != "368"
        || m.nick.is_some()
        || m.params.len() != 3
        || m.params[0] != OWNER
        || m.params[1] != CHANNEL
    {
        return Err("ban list was not complete");
    }
    Ok(())
}
fn kicked(m: &Message) -> Result<()> {
    if m.command != "KICK"
        || m.nick.as_deref() != Some(OWNER)
        || m.account.as_deref().is_some_and(|account| account != OWNER)
        || m.params != [CHANNEL, SUBSCRIBER, "fixture removal"]
    {
        return Err("expected exact participant removal");
    }
    Ok(())
}
fn exchange(client: &mut Client, node: &mut Node, owner: bool) -> Result<()> {
    if owner {
        let epoch = faction_core::request_id().map_err(|_| "exchange randomness unavailable")?;
        client.send(&format!("PRIVMSG #shared :OFFER {epoch}"))?;
        let m = client.next()?;
        if handshake_epoch("ACCEPT", authenticated_text(&m, SUBSCRIBER)?)? != epoch {
            return Err("acceptance does not match fresh exact offer");
        }
        node.join(&epoch)?;
        client.send(&node.send("live owner")?)?;
        let m = client.next()?;
        let text = authenticated_text(&m, SUBSCRIBER)?;
        if node.receive(SUBSCRIBER, SUBSCRIBER, CHANNEL, text)?
            != "[IRC #shared] same@vault: live subscriber"
        {
            return Err("subscriber display did not retain authenticated home");
        }
    } else {
        let m = client.next()?;
        let epoch = handshake_epoch("OFFER", authenticated_text(&m, OWNER)?)?;
        client.send(&format!("PRIVMSG #shared :ACCEPT {epoch}"))?;
        node.join(epoch)?;
        let m = client.next()?;
        let text = authenticated_text(&m, OWNER)?;
        if node.receive(OWNER, OWNER, CHANNEL, text)? != "[IRC #shared] same@blackout: live owner" {
            return Err("owner display did not retain authenticated home");
        }
        client.send(&node.send("live subscriber")?)?;
    }
    node.local()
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
fn barrier(number: u8) -> Result<()> {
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
fn parted(m: &Message, nick: &str) -> Result<()> {
    if m.command != "PART"
        || m.nick.as_deref() != Some(nick)
        || m.account.as_deref().is_some_and(|account| account != nick)
        || m.params != [CHANNEL, "fixture done"]
    {
        return Err("unexpected PART event");
    }
    Ok(())
}
// The pinned daemon emits 221 after the MOTD and 329 immediately after
// the channel-mode proof. Neither grants membership or operator authority.
fn user_modes(m: &Message, nick: &str) -> Result<()> {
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
fn creation_time(m: &Message) -> Result<()> {
    if m.command != "329"
        || m.nick.is_some()
        || m.params.len() != 3
        || m.params[0] != OWNER
        || m.params[1] != CHANNEL
        || m.params[2].parse::<u64>().is_err()
    {
        return Err("unexpected channel creation reply");
    }
    Ok(())
}

fn run() -> Result<()> {
    let side = std::env::var("FACTION_IRC_SIDE").map_err(|_| "missing fixed board side")?;
    let owner = match side.as_str() {
        OWNER => true,
        SUBSCRIBER => false,
        _ => return Err("unknown fixed board side"),
    };
    let mut node = Node::new(owner);
    node.local()?;
    if node.send("disabled before deliberate join").is_ok() {
        return Err("adapter was enabled by default");
    }
    let mut client = Client::connect(&side)?;
    user_modes(&client.next()?, &side)?;
    if owner {
        local_join(&mut client, OWNER, &[OWNER])?;
        client.send("MODE #shared")?;
        channel_modes(&client.next()?, OWNER)?;
        creation_time(&client.next()?)?;
    }
    barrier(1)?;
    if !owner {
        denied_join(&mut client, false)?;
    }
    barrier(2)?;
    if owner {
        invite(&mut client)?;
    } else {
        accept_invite(&mut client)?;
    }
    exchange(&mut client, &mut node, owner)?;
    barrier(3)?;
    if owner {
        client.send("MODE #shared +b vaultbbs!*@*")?;
    }
    mode_event(&client.next()?, "+b")?;
    if owner {
        ban_list(&mut client, true)?;
        client.send("KICK #shared vaultbbs :fixture removal")?;
    }
    kicked(&client.next()?)?;
    node.withdraw();
    if node.send("denied after kick").is_ok() {
        return Err("kick did not invalidate shared join");
    }
    node.local()?;
    if !owner {
        denied_join(&mut client, true)?;
    }
    barrier(4)?;
    if owner {
        client.send("MODE #shared -b vaultbbs!*@*")?;
        mode_event(&client.next()?, "-b")?;
        ban_list(&mut client, false)?;
        invite(&mut client)?;
    } else {
        accept_invite(&mut client)?;
    }
    exchange(&mut client, &mut node, owner)?;
    if owner {
        let m = client.next()?;
        if m.command != "QUIT"
            || m.nick.as_deref() != Some(SUBSCRIBER)
            || m.account
                .as_deref()
                .is_some_and(|account| account != SUBSCRIBER)
            || m.params.len() != 1
        {
            return Err("subscriber disconnect was not observed");
        }
        node.withdraw();
        node.local()?;
        if node.send("no queue during outage").is_ok() {
            return Err("disconnect retained a shared join");
        }
        barrier(5)?;
        barrier(6)?;
        client.send("NAMES #shared")?;
        roster(&mut client, OWNER, &[OWNER], false)?;
        invite(&mut client)?;
    } else {
        drop(client);
        node.withdraw();
        node.local()?;
        if node.send("no queue during outage").is_ok() {
            return Err("disconnect retained a shared join");
        }
        barrier(5)?;
        client = Client::connect(SUBSCRIBER)?;
        user_modes(&client.next()?, SUBSCRIBER)?;
        if node.send("reconnect alone cannot rejoin").is_ok() {
            return Err("reconnection automatically rejoined");
        }
        barrier(6)?;
        accept_invite(&mut client)?;
    }
    exchange(&mut client, &mut node, owner)?;
    if !owner {
        parted(&client.next()?, OWNER)?;
    }
    client.send("PART #shared :fixture done")?;
    parted(&client.next()?, &side)?;
    node.withdraw();
    node.local()?;
    node.revoke();
    let fresh =
        faction_core::request_id().map_err(|_| "revocation probe randomness unavailable")?;
    if node.join(&fresh).is_ok()
        || node.send("revoked").is_ok()
        || node
            .receive(
                if owner { SUBSCRIBER } else { OWNER },
                if owner { SUBSCRIBER } else { OWNER },
                CHANNEL,
                "revoked",
            )
            .is_ok()
    {
        return Err("revocation did not deny shared participation");
    }
    drop(client);
    // Only fixed synthetic role/result labels are emitted; never wire data.
    if owner {
        println!(
            "owner adapter: consent, moderation, fresh reconnect, isolation and revocation passed"
        );
    } else {
        println!(
            "subscriber adapter: consent, moderation, fresh reconnect, isolation and revocation passed"
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn message(raw: &str) -> Message {
        Message::parse(raw.as_bytes()).unwrap()
    }
    #[test]
    fn ergo_mode_replies_are_bound_to_the_exact_nick_and_channel() {
        user_modes(&message(":s 221 blackbbs +Zi\r\n"), OWNER).unwrap();
        creation_time(&message(":s 329 blackbbs #shared 1700000000\r\n")).unwrap();
        for raw in [
            ":s 221 Blackbbs +Zi\r\n",
            ":s 221 blackbbs +i\r\n",
            ":peer!u@h 221 blackbbs +Zi\r\n",
            ":s 221 blackbbs +Zio\r\n",
        ] {
            assert!(user_modes(&message(raw), OWNER).is_err());
        }
        for raw in [
            ":s 329 blackbbs #other 1700000000\r\n",
            ":s 329 vaultbbs #shared 123\r\n",
            ":s 329 blackbbs #shared bogus\r\n",
        ] {
            assert!(creation_time(&message(raw)).is_err());
        }
    }
    #[test]
    fn journey_privmsg_authority_is_exact_for_handshake_and_live_text() {
        let good = message(
            "@account=vaultbbs :vaultbbs!u@h PRIVMSG #shared :ACCEPT 0123456789abcdef0123456789abcdef\r\n",
        );
        assert_eq!(
            authenticated_text(&good, "vaultbbs").unwrap(),
            "ACCEPT 0123456789abcdef0123456789abcdef"
        );
        for raw in [
            ":vaultbbs!u@h PRIVMSG #shared :ACCEPT fake\r\n",
            "@account=blackbbs :vaultbbs!u@h PRIVMSG #shared :ACCEPT fake\r\n",
            "@account=Vaultbbs :vaultbbs!u@h PRIVMSG #shared :ACCEPT fake\r\n",
            "@account=vaultbbs :Vaultbbs!u@h PRIVMSG #shared :ACCEPT fake\r\n",
            "@account=vaultbbs :outsider!u@h PRIVMSG #shared :ACCEPT fake\r\n",
            "@account=vaultbbs :vaultbbs!u@h PRIVMSG #Shared :ACCEPT fake\r\n",
            "@account=vaultbbs :vaultbbs!u@h NOTICE #shared :ACCEPT fake\r\n",
        ] {
            assert!(authenticated_text(&message(raw), "vaultbbs").is_err());
        }
        assert!(handshake_epoch("OFFER", "OFFER 0123456789abcdef0123456789abcdef").is_ok());
        for bad in [
            "OFFER 0123",
            "OFFER 0123456789abcdeF0123456789abcdef",
            "ACCEPT 0123456789abcdef0123456789abcdef",
            "OFFER 0123456789abcdef0123456789abcdef extra",
        ] {
            assert!(handshake_epoch("OFFER", bad).is_err());
        }
    }
    #[test]
    fn journey_roster_requires_complete_exact_current_membership() {
        let mut roster = Roster::new("vaultbbs", &["blackbbs", "vaultbbs"]);
        assert!(
            !roster
                .observe(&message(
                    ":s 353 vaultbbs @ #shared :~blackbbs vaultbbs\r\n"
                ))
                .unwrap()
        );
        assert!(
            roster
                .observe(&message(":s 366 vaultbbs #shared :End\r\n"))
                .unwrap()
        );
        for raw in [
            ":s 353 vaultbbs @ #shared :~blackbbs vaultbbs stranger\r\n",
            ":s 353 vaultbbs @ #shared :~Blackbbs vaultbbs\r\n",
            ":s 353 blackbbs @ #shared :~blackbbs vaultbbs\r\n",
            ":s 353 vaultbbs @ #Shared :~blackbbs vaultbbs\r\n",
            ":s 366 vaultbbs #shared :End\r\n",
            ":s 353 vaultbbs @ #shared :~blackbbs blackbbs\r\n",
        ] {
            assert!(
                Roster::new("vaultbbs", &["blackbbs", "vaultbbs"])
                    .observe(&message(raw))
                    .is_err()
            );
        }
        assert!(
            roster
                .observe(&message(":s 353 vaultbbs @ #shared :vaultbbs\r\n"))
                .is_err()
        );
    }
    #[test]
    fn journey_extended_join_binds_account_nick_and_channel() {
        let good = message(":vaultbbs!u@h JOIN #shared vaultbbs :Synthetic board\r\n");
        assert!(joined(&good, "vaultbbs").is_ok());
        for raw in [
            ":vaultbbs!u@h JOIN #shared\r\n",
            ":vaultbbs!u@h JOIN #shared blackbbs :Synthetic board\r\n",
            ":Vaultbbs!u@h JOIN #shared vaultbbs :Synthetic board\r\n",
            ":vaultbbs!u@h JOIN #other vaultbbs :Synthetic board\r\n",
            "@account=blackbbs :vaultbbs!u@h JOIN #shared vaultbbs :Synthetic board\r\n",
        ] {
            assert!(joined(&message(raw), "vaultbbs").is_err());
        }
        assert!(channel_modes(&message(":s 324 blackbbs #shared +Cinst\r\n"), "blackbbs").is_ok());
        for raw in [
            ":s 324 blackbbs #shared +inst\r\n",
            ":s 324 blackbbs #shared +Cinstk secret\r\n",
            ":s 324 blackbbs #other +Cinst\r\n",
        ] {
            assert!(channel_modes(&message(raw), "blackbbs").is_err());
        }
    }
}
