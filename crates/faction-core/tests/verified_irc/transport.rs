//! Test-only IRCv3 transport over the separately verified TLS stdio fixture.
use std::collections::HashSet;
use std::io::{BufReader, Read, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

const MAX_FRAME: usize = 8703;
const REQUIRED: [&str; 3] = ["sasl", "account-tag", "extended-join"];

#[derive(Debug, PartialEq, Eq)]
pub struct Message {
    pub command: String,
    pub params: Vec<String>,
    pub nick: Option<String>,
    pub account: Option<String>,
}

fn nick_valid(n: &str) -> bool {
    !n.is_empty()
        && n.len() <= 32
        && n.bytes().enumerate().all(|(i, b)| {
            b.is_ascii_alphabetic()
                || b"[]\\`_^{|}".contains(&b)
                || (i != 0 && (b.is_ascii_digit() || b == b'-'))
        })
}

impl Message {
    pub fn parse(raw: &[u8]) -> Result<Self, &'static str> {
        if raw.len() > MAX_FRAME || !raw.ends_with(b"\r\n") {
            return Err("invalid IRC frame bounds");
        }
        let body = &raw[..raw.len() - 2];
        if body.is_empty()
            || body
                .iter()
                .any(|b| matches!(b, 0 | b'\r' | b'\n' | 0x7f | 0x1b))
        {
            return Err("invalid IRC framing");
        }
        let mut rest = std::str::from_utf8(body).map_err(|_| "invalid IRC UTF-8")?;
        let mut account = None;
        if rest.starts_with('@') {
            let (tags, tail) = rest.split_once(' ').ok_or("missing tagged command")?;
            if tags.len() + 1 > 8191 || tags.len() == 1 {
                return Err("invalid IRC tags");
            }
            let mut seen = HashSet::new();
            for tag in tags[1..].split(';') {
                let (key, value) = tag
                    .split_once('=')
                    .map_or((tag, None), |(k, v)| (k, Some(v)));
                let bare = key.strip_prefix('+').unwrap_or(key);
                if bare.is_empty()
                    || !bare
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"-./".contains(&b))
                    || !seen.insert(key)
                    || key == "+account"
                    || value.is_some_and(|v| v.bytes().any(|b| b <= 0x20 || b == 0x7f))
                {
                    return Err("invalid or duplicate IRC tag");
                }
                if key == "account" {
                    let v = value.ok_or("missing account value")?;
                    if v.is_empty()
                        || v.len() > 64
                        || !v
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
                    {
                        return Err("invalid account value");
                    }
                    account = Some(v.to_owned());
                }
            }
            rest = tail;
        }
        let untagged_len = rest.len() + 2;
        let mut nick = None;
        if rest.starts_with(':') {
            let (prefix, tail) = rest[1..]
                .split_once(' ')
                .ok_or("missing prefixed command")?;
            if prefix.is_empty() || prefix.bytes().any(|b| b <= 0x20 || b == 0x7f) {
                return Err("invalid prefix");
            }
            if let Some((n, userhost)) = prefix.split_once('!') {
                let (user, host) = userhost.split_once('@').ok_or("invalid user prefix")?;
                if !nick_valid(n)
                    || user.is_empty()
                    || host.is_empty()
                    || userhost.contains('!')
                    || host.contains('@')
                {
                    return Err("invalid user prefix");
                }
                nick = Some(n.to_owned());
            }
            rest = tail;
        }
        let origin_len = body.len() - rest.len();
        let (command, mut tail) = rest.split_once(' ').unwrap_or((rest, ""));
        if command.is_empty()
            || !(command.bytes().all(|b| b.is_ascii_uppercase())
                || (command.len() == 3 && command.bytes().all(|b| b.is_ascii_digit())))
        {
            return Err("invalid IRC command");
        }
        let mut params = Vec::new();
        while !tail.is_empty() {
            if params.len() == 15 || tail.starts_with(' ') {
                return Err("invalid IRC parameters");
            }
            if let Some(trailing) = tail.strip_prefix(':') {
                params.push(trailing.to_owned());
                break;
            }
            let (param, remaining) = tail.split_once(' ').unwrap_or((tail, ""));
            if param.is_empty() || param.bytes().any(|b| b <= 0x20 || b == 0x7f) {
                return Err("invalid middle parameter");
            }
            params.push(param.to_owned());
            tail = remaining;
        }
        for p in &params {
            if p.bytes().any(|b| {
                b < 0x20
                    && !(command != "PRIVMSG" && [2, 3, 4, 15, 17, 22, 29, 30, 31].contains(&b))
            }) {
                return Err("invalid IRC control");
            }
        }
        if command == "PRIVMSG"
            && (origin_len > 128 || untagged_len > 512 || params.len() != 2 || params[0].is_empty())
        {
            return Err("invalid PRIVMSG bounds");
        }
        Ok(Self {
            command: command.to_owned(),
            params,
            nick,
            account,
        })
    }
}

pub(super) struct Registration {
    nick: String,
    offered: HashSet<String>,
    acked: HashSet<String>,
    phase: u8,
    login_target: Option<String>,
    welcome: bool,
    ascii: bool,
    ready: bool,
}

impl Registration {
    pub(super) fn new(nick: &str) -> Self {
        Self {
            nick: nick.to_owned(),
            offered: HashSet::new(),
            acked: HashSet::new(),
            phase: 0,
            login_target: None,
            welcome: false,
            ascii: false,
            ready: false,
        }
    }

    pub(super) fn ready(&self) -> bool {
        self.ready
    }

    pub(super) fn observe(&mut self, m: &Message) -> Result<Vec<&'static str>, &'static str> {
        let p = &m.params;
        if m.nick.is_some() {
            return Err("user traffic during registration");
        }
        match m.command.as_str() {
            "CAP" => {
                if p.len() < 3 || (p[0] != "*" && p[0] != self.nick) {
                    return Err("invalid CAP reply");
                }
                match p[1].as_str() {
                    "LS" => {
                        if self.phase != 0 || !(p.len() == 3 || (p.len() == 4 && p[2] == "*")) {
                            return Err("unexpected CAP LS");
                        }
                        for cap in p.last().unwrap().split_ascii_whitespace() {
                            let (name, value) = cap
                                .split_once('=')
                                .map_or((cap, None), |(n, v)| (n, Some(v)));
                            if name == "sasl"
                                && value.is_some_and(|v| !v.split(',').any(|s| s == "PLAIN"))
                            {
                                return Err("PLAIN unavailable");
                            }
                            if !self.offered.insert(name.to_owned()) {
                                return Err("duplicate offered capability");
                            }
                        }
                        if p.len() == 3 {
                            if !REQUIRED.iter().all(|c| self.offered.contains(*c)) {
                                return Err("required capability unavailable");
                            }
                            self.phase = 1;
                            return Ok(vec!["CAP REQ :sasl account-tag extended-join"]);
                        }
                    }
                    "ACK" => {
                        if self.phase != 1 || p.len() != 3 {
                            return Err("unexpected CAP ACK");
                        }
                        for cap in p[2].split_ascii_whitespace() {
                            if !REQUIRED.contains(&cap) || !self.acked.insert(cap.to_owned()) {
                                return Err("invalid CAP ACK");
                            }
                        }
                        if self.acked.len() == REQUIRED.len() {
                            self.phase = 2;
                            return Ok(vec!["AUTHENTICATE PLAIN"]);
                        }
                    }
                    _ => return Err("unexpected capability transition"),
                }
            }
            "AUTHENTICATE" => {
                if self.phase != 2 || p.as_slice() != ["+"] {
                    return Err("invalid SASL challenge");
                }
                self.phase = 3;
                return Ok(vec!["AUTHENTICATE <payload>"]);
            }
            "900" => {
                // Ergo defers assigning NICK until CAP END. These two fields
                // can both be placeholders, but the account never can.
                if self.phase != 3
                    || self.login_target.is_some()
                    || p.len() < 3
                    || p[2] != self.nick
                    || !((p[0] == "*" && p[1] == "*")
                        || (p[0] == self.nick && p[1].starts_with(&format!("{}!", self.nick))))
                {
                    return Err("wrong authenticated account");
                }
                self.login_target = Some(p[0].clone());
            }
            "903" => {
                if self.phase != 3
                    || self.login_target.is_none()
                    || p.first() != self.login_target.as_ref()
                {
                    return Err("SASL success without account proof");
                }
                self.phase = 4;
                return Ok(vec!["CAP END"]);
            }
            "001" => {
                if self.phase != 4 || self.welcome || p.first() != Some(&self.nick) {
                    return Err("wrong registered nick");
                }
                self.welcome = true;
            }
            "005" => {
                if !self.welcome || p.first() != Some(&self.nick) {
                    return Err("unexpected ISUPPORT");
                }
                for value in p.iter().skip(1) {
                    if value.starts_with("CASEMAPPING=") {
                        if value != "CASEMAPPING=ascii" {
                            return Err("unsupported IRC casemapping");
                        }
                        self.ascii = true;
                    }
                }
            }
            "376" | "422" => {
                if self.phase != 4 || !self.welcome || !self.ascii || p.first() != Some(&self.nick)
                {
                    return Err("incomplete registration proofs");
                }
                self.ready = true;
            }
            "NOTICE" | "002" | "003" | "004" | "251" | "252" | "253" | "254" | "255" | "265"
            | "266" | "375" | "372" => {}
            _ => return Err("unexpected registration response"),
        }
        Ok(Vec::new())
    }
}

fn auth_payload(nick: &str, encoded: &str) -> Result<(), &'static str> {
    if encoded.is_empty() || encoded.len() > 400 || !encoded.len().is_multiple_of(4) {
        return Err("invalid SASL credentials");
    }
    let mut bytes = Vec::new();
    let (chunks, _) = encoded.as_bytes().as_chunks::<4>();
    for (i, chunk) in chunks.iter().enumerate() {
        let mut n = [0u8; 4];
        let mut pad = 0;
        for j in 0..4 {
            n[j] = match chunk[j] {
                b'A'..=b'Z' => chunk[j] - b'A',
                b'a'..=b'z' => chunk[j] - b'a' + 26,
                b'0'..=b'9' => chunk[j] - b'0' + 52,
                b'+' => 62,
                b'/' => 63,
                b'=' if j >= 2 && i + 1 == encoded.len() / 4 => {
                    pad += 1;
                    0
                }
                _ => return Err("invalid SASL credentials"),
            };
            if pad != 0 && chunk[j] != b'=' {
                return Err("invalid SASL credentials");
            }
        }
        if (pad == 2 && n[1] & 15 != 0) || (pad == 1 && n[2] & 3 != 0) {
            return Err("invalid SASL credentials");
        }
        bytes.push((n[0] << 2) | (n[1] >> 4));
        if pad < 2 {
            bytes.push((n[1] << 4) | (n[2] >> 2));
        }
        if pad == 0 {
            bytes.push((n[2] << 6) | n[3]);
        }
    }
    let fields: Vec<_> = bytes.split(|b| *b == 0).collect();
    if fields.len() != 3
        || fields[0] != nick.as_bytes()
        || fields[1] != nick.as_bytes()
        || fields[2].is_empty()
        || fields[2].len() > 128
    {
        return Err("invalid SASL credentials");
    }
    Ok(())
}

pub struct Client {
    pub(super) setup: Option<Vec<String>>,
    child: Child,
    input: ChildStdin,
    output: Receiver<Result<Vec<u8>, &'static str>>,
    reader: Option<JoinHandle<()>>,
    deadline: Instant,
    lines: usize,
    nick: String,
    failed: bool,
}

impl Client {
    pub fn connect(nick: &str, f1: bool) -> Result<Self, &'static str> {
        Self::start(nick, f1, false)
    }

    pub(super) fn start(nick: &str, f1: bool, observe_setup: bool) -> Result<Self, &'static str> {
        if !["blackbbs", "vaultbbs"].contains(&nick) {
            return Err("unknown fixture board");
        }
        let auth = std::env::var("FACTION_IRC_AUTH").map_err(|_| "missing SASL credentials")?;
        auth_payload(nick, &auth)?;
        let python = std::env::var_os("FACTION_IRC_PYTHON").ok_or("missing fixture interpreter")?;
        let helper = std::env::var_os("FACTION_IRC_TLS").ok_or("missing verified TLS helper")?;
        if !Path::new(&python).is_absolute()
            || !Path::new(&python).is_file()
            || !Path::new(&helper).is_absolute()
            || !Path::new(&helper).is_file()
            || Path::new(&helper).extension().is_none_or(|e| e != "py")
        {
            return Err("invalid TLS helper path");
        }
        let mut command = Command::new(python);
        command
            .arg("-IBS")
            .arg(helper)
            .arg("--stream")
            .env_clear()
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        if f1 {
            command.arg("--f1");
        }
        for key in ["FACTION_IRC_CERT", "FACTION_IRC_PORT"] {
            command.env(
                key,
                std::env::var_os(key).ok_or("missing TLS fixture setting")?,
            );
        }
        let mut child = command.spawn().map_err(|_| "TLS helper spawn failed")?;
        // Both pipes are guaranteed by the explicit Stdio::piped configuration.
        let input = child.stdin.take().expect("piped helper stdin");
        let stdout = child.stdout.take().expect("piped helper stdout");
        let (tx, output) = mpsc::sync_channel(1);
        let reader = thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            loop {
                let mut line = Vec::new();
                let result = loop {
                    let mut byte = [0];
                    match reader.read(&mut byte) {
                        Ok(1) => {
                            line.push(byte[0]);
                            if line.len() > MAX_FRAME {
                                break Err("helper frame too long");
                            }
                            if byte[0] == b'\n' {
                                break Ok(line);
                            }
                        }
                        _ => break Err("TLS helper disconnected"),
                    }
                };
                let failed = result.is_err();
                if tx.send(result).is_err() || failed {
                    break;
                }
            }
        });
        let mut client = Self {
            setup: observe_setup.then(Vec::new),
            child,
            input,
            output,
            reader: Some(reader),
            deadline: Instant::now() + Duration::from_secs(90),
            lines: 0,
            nick: nick.to_owned(),
            failed: false,
        };
        if client.read_line()? != b"READY\n" {
            return Err("TLS verification not confirmed");
        }
        client.send("CAP LS 302")?;
        client.send(&format!("NICK {nick}"))?;
        client.send(&format!("USER {nick} 0 * :Synthetic board"))?;
        let mut registration = Registration::new(nick);
        for _ in 0..200 {
            let (message, _) = client.read_message()?;
            if client.answer_ping(&message)? {
                continue;
            }
            for action in registration.observe(&message)? {
                if action == "AUTHENTICATE <payload>" {
                    client.send(&format!("AUTHENTICATE {auth}"))?;
                } else {
                    client.send(action)?;
                }
            }
            if registration.ready() {
                return Ok(client);
            }
        }
        Err("registration line budget exhausted")
    }

    fn stop(&mut self) {
        self.failed = true;
        let _ = self.child.kill();
        let _ = self.child.wait();
    }

    fn read_line(&mut self) -> Result<Vec<u8>, &'static str> {
        if self.failed || self.lines >= 2000 {
            self.stop();
            return Err("IRC line budget exhausted");
        }
        let remaining = self
            .deadline
            .saturating_duration_since(Instant::now())
            .min(Duration::from_secs(8));
        self.lines += 1;
        match self.output.recv_timeout(remaining) {
            Ok(Ok(line)) => Ok(line),
            _ => {
                self.stop();
                Err("TLS helper read failed or timed out")
            }
        }
    }

    fn read_message(&mut self) -> Result<(Message, Vec<u8>), &'static str> {
        if self.failed || Instant::now() >= self.deadline {
            self.stop();
            return Err("IRC deadline exhausted");
        }
        if self
            .input
            .write_all(b"R\n")
            .and_then(|_| self.input.flush())
            .is_err()
        {
            self.stop();
            return Err("TLS helper request failed");
        }
        let raw = self.read_line()?;
        match Message::parse(&raw) {
            Ok(m) => {
                if let Some(batch) = &mut self.setup {
                    if batch.len() >= 64 {
                        return Err("setup batch full");
                    }
                    batch.push(
                        std::str::from_utf8(&raw)
                            .map_err(|_| "invalid setup")?
                            .to_owned(),
                    );
                }
                Ok((m, raw))
            }
            Err(e) => {
                self.stop();
                Err(e)
            }
        }
    }

    pub fn send(&mut self, cmd: &str) -> Result<(), &'static str> {
        if self.failed || Instant::now() >= self.deadline {
            self.stop();
            return Err("IRC deadline exhausted");
        }
        if cmd.is_empty() || cmd.len() > 510 || cmd.bytes().any(|b| b < 0x20 || b == 0x7f) {
            self.stop();
            return Err("invalid outgoing IRC command");
        }
        let frame = format!("W{cmd}\r\n");
        if self
            .input
            .write_all(frame.as_bytes())
            .and_then(|_| self.input.flush())
            .is_err()
        {
            self.stop();
            return Err("TLS helper write failed");
        }
        Ok(())
    }

    fn answer_ping(&mut self, message: &Message) -> Result<bool, &'static str> {
        if message.command != "PING" {
            return Ok(false);
        }
        if message.params.len() != 1 || message.params[0].is_empty() {
            self.stop();
            return Err("invalid IRC ping");
        }
        self.send(&format!("PONG :{}", message.params[0]))?;
        Ok(true)
    }

    pub fn next(&mut self) -> Result<Message, &'static str> {
        self.next_frame().map(|(message, _)| message)
    }

    /// Preserve the entire original server frame alongside the parsed message.
    pub fn next_frame(&mut self) -> Result<(Message, Vec<u8>), &'static str> {
        loop {
            let (message, raw) = self.read_message()?;
            if self.answer_ping(&message)? {
                continue;
            }
            if matches!(message.command.as_str(), "ERROR" | "NICK" | "ACCOUNT")
                || (message.command == "CAP"
                    && message
                        .params
                        .get(1)
                        .is_some_and(|p| p == "DEL" || p == "NAK"))
                || message.nick.as_deref().is_some_and(|n| {
                    ["blackbbs", "vaultbbs"]
                        .iter()
                        .any(|known| n.eq_ignore_ascii_case(known) && n != *known)
                        || (n == self.nick
                            && message.account.as_deref().is_some_and(|a| a != self.nick))
                })
            {
                self.stop();
                return Err("IRC authenticated session changed");
            }
            return Ok((message, raw));
        }
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        self.stop();
        // Kill/reap closes stdout. Disconnect the bounded queue before joining its producer.
        let (_, replacement) = mpsc::channel();
        self.output = replacement;
        if let Some(reader) = self.reader.take() {
            let _ = reader.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn authenticated_origin_uses_exact_server_tag() {
        let m =
            Message::parse(b"@account=blackbbs :blackbbs!u@h PRIVMSG #test :hello\r\n").unwrap();
        assert_eq!(m.account.as_deref(), Some("blackbbs"));
        assert_eq!(m.nick.as_deref(), Some("blackbbs"));
        assert_eq!(m.params, ["#test", "hello"]);
        let m =
            Message::parse(b"@Account=blackbbs :blackbbs!u@h PRIVMSG #test :hello\r\n").unwrap();
        assert!(m.account.is_none());
    }
    #[test]
    fn malformed_frames_and_forged_accounts_fail() {
        for raw in [
            &b"@account=blackbbs;account=vaultbbs :n!u@h PRIVMSG #c :x\r\n"[..],
            &b"@+account=blackbbs :n!u@h PRIVMSG #c :x\r\n"[..],
            &b"@account= :n!u@h PRIVMSG #c :x\r\n"[..],
            &b"@account=black\\sbbs :n!u@h PRIVMSG #c :x\r\n"[..],
            &b"PING :x\n"[..],
            &b"PING :x\r\nQUIT\r\n"[..],
            &b":n!u@h PRIVMSG #c :x\x1by\r\n"[..],
        ] {
            assert!(Message::parse(raw).is_err(), "malformed frame accepted");
        }
    }
    #[test]
    fn registration_requires_all_proofs_in_order() {
        let mut r = Registration::new("blackbbs");
        assert!(
            r.observe(&Message::parse(b":s 903 blackbbs :ok\r\n").unwrap())
                .is_err()
        );
        let mut r = Registration::new("blackbbs");
        assert!(
            r.observe(&Message::parse(b":s CAP * LS :sasl account-tag\r\n").unwrap())
                .is_err()
        );
    }
}

#[cfg(test)]
mod contract_tests {
    use super::*;
    fn message(s: &str) -> Message {
        Message::parse(s.as_bytes()).unwrap()
    }
    fn advance(r: &mut Registration, s: &str) -> Vec<&'static str> {
        r.observe(&message(s)).unwrap()
    }
    fn authenticating() -> Registration {
        let mut r = Registration::new("blackbbs");
        assert_eq!(
            advance(&mut r, ":s CAP * LS * :other sasl=EXTERNAL,PLAIN\r\n"),
            Vec::<&str>::new()
        );
        assert_eq!(
            advance(&mut r, ":s CAP blackbbs LS :account-tag extended-join\r\n"),
            ["CAP REQ :sasl account-tag extended-join"]
        );
        assert!(advance(&mut r, ":s CAP blackbbs ACK :sasl\r\n").is_empty());
        assert_eq!(
            advance(&mut r, ":s CAP blackbbs ACK :account-tag extended-join\r\n"),
            ["AUTHENTICATE PLAIN"]
        );
        assert_eq!(
            advance(&mut r, "AUTHENTICATE +\r\n"),
            ["AUTHENTICATE <payload>"]
        );
        r
    }
    #[test]
    fn ergo_before_cap_end_uses_placeholders_but_always_proves_the_account() {
        for bad in [
            ":s 900 * * vaultbbs :bad\r\n",
            ":s 900 * vaultbbs!u@h blackbbs :bad\r\n",
        ] {
            assert!(authenticating().observe(&message(bad)).is_err());
        }
        let mut r = authenticating();
        advance(&mut r, ":s 900 * * blackbbs :Logged in\r\n");
        assert_eq!(advance(&mut r, ":s 903 * :Success\r\n"), ["CAP END"]);
        assert!(!r.ready);
        assert!(
            r.observe(&message(":s 001 Blackbbs :wrong nick\r\n"))
                .is_err()
        );
    }
    fn authenticated() -> Registration {
        let mut r = authenticating();
        assert!(
            advance(
                &mut r,
                ":s 900 blackbbs blackbbs!u@h blackbbs :Logged in\r\n"
            )
            .is_empty()
        );
        assert_eq!(advance(&mut r, ":s 903 blackbbs :Success\r\n"), ["CAP END"]);
        r
    }
    #[test]
    fn complete_registration_waits_for_motd_end_and_ascii() {
        for end in ["376", "422"] {
            let mut r = authenticated();
            advance(&mut r, ":s 001 blackbbs :Welcome\r\n");
            advance(
                &mut r,
                ":s 005 blackbbs CHANTYPES=# CASEMAPPING=ascii :supported\r\n",
            );
            advance(&mut r, ":s NOTICE blackbbs :\x02formatted\x0f notice\r\n");
            assert!(!r.ready);
            advance(&mut r, &format!(":s {end} blackbbs :Done\r\n"));
            assert!(r.ready);
        }
    }
    #[test]
    fn wrong_account_and_success_without_account_fail() {
        for line in [
            ":s 900 blackbbs blackbbs!u@h vaultbbs :bad\r\n",
            ":s 900 blackbbs blackbbs!u@h Blackbbs :bad\r\n",
            ":s 900 Blackbbs blackbbs!u@h blackbbs :bad\r\n",
            ":s 900 blackbbs vaultbbs!u@h blackbbs :bad\r\n",
            ":s 903 blackbbs :no account proof\r\n",
            ":s 904 blackbbs :bad credentials\r\n",
            ":s 433 * blackbbs :collision\r\n",
            ":s ERROR :closed\r\n",
        ] {
            assert!(authenticating().observe(&message(line)).is_err());
        }
    }
    #[test]
    fn nick_casemapping_and_early_motd_fail() {
        for line in [
            ":s 001 Blackbbs :wrong case\r\n",
            ":s 376 blackbbs :early end\r\n",
        ] {
            assert!(authenticated().observe(&message(line)).is_err());
        }
        let mut r = authenticated();
        advance(&mut r, ":s 001 blackbbs :Welcome\r\n");
        assert!(
            r.observe(&message(
                ":s 005 blackbbs CASEMAPPING=rfc1459 :unsupported\r\n"
            ))
            .is_err()
        );
        assert!(
            r.observe(&message(":s 376 blackbbs :no mapping\r\n"))
                .is_err()
        );
    }
    #[test]
    fn unavailable_plain_and_unrequested_ack_fail() {
        for line in [
            ":s CAP * LS :sasl=EXTERNAL account-tag extended-join\r\n",
            ":s CAP * LS :sasl account-tag\r\n",
            ":s CAP * LS :sasl sasl account-tag extended-join\r\n",
            ":s CAP * ACK :sasl account-tag extended-join\r\n",
        ] {
            assert!(
                Registration::new("blackbbs")
                    .observe(&message(line))
                    .is_err()
            );
        }
        let mut r = Registration::new("blackbbs");
        advance(&mut r, ":s CAP * LS :sasl account-tag extended-join\r\n");
        assert!(
            r.observe(&message(
                ":s CAP * ACK :sasl account-tag extended-join echo-message\r\n"
            ))
            .is_err()
        );
    }
    #[test]
    fn long_cap_and_tags_bounded_privmsg_and_notice_formatting() {
        let cap = format!(":s CAP * LS :{}\r\n", "feature ".repeat(200));
        assert!(cap.len() > 512);
        assert!(Message::parse(cap.as_bytes()).is_ok());
        let tagged = format!(
            "@other={};account=blackbbs :s CAP * LS :ok\r\n",
            "v".repeat(1000)
        );
        assert_eq!(
            Message::parse(tagged.as_bytes())
                .unwrap()
                .account
                .as_deref(),
            Some("blackbbs")
        );
        let too_long = format!(":blackbbs!u@h PRIVMSG #c :{}\r\n", "x".repeat(512));
        assert!(Message::parse(too_long.as_bytes()).is_err());
        let enormous = format!(":s NOTICE n :{}\r\n", "x".repeat(MAX_FRAME));
        assert!(Message::parse(enormous.as_bytes()).is_err());
        assert!(Message::parse(b":s NOTICE blackbbs :\x02bold\x0f \x0312blue\r\n").is_ok());
        assert!(Message::parse(b":n!u@h PRIVMSG #c :\x02bold\r\n").is_err());
    }
    #[test]
    fn malformed_syntax_controls_and_parameter_count_fail() {
        for raw in [
            &b"@x=1;x=2 PING :x\r\n"[..],
            &b"@account PING :x\r\n"[..],
            &b"@account=* PING :x\r\n"[..],
            &b"@account=black\\:bbs PING :x\r\n"[..],
            &b"@a=x\t PING :x\r\n"[..],
            &b"PING  :x\r\n"[..],
            &b":n!bad PRIVMSG #c :x\r\n"[..],
            &b": PRIVMSG #c :x\r\n"[..],
            &b"PRIVMSG #c\r\n"[..],
            &b"PING :x\0y\r\n"[..],
            &b"PING :x\ry\r\n"[..],
            &b"PING :x\xff\r\n"[..],
            &b"privmsg #c :x\r\n"[..],
            &b"PI1NG :x\r\n"[..],
            &b"CMD a b c d e f g h i j k l m n o :p\r\n"[..],
        ] {
            assert!(Message::parse(raw).is_err(), "malformed frame accepted");
        }
    }
    #[test]
    fn absent_and_forged_account_do_not_become_authority() {
        for line in [
            ":blackbbs!u@h PRIVMSG #c :account=blackbbs\r\n",
            "@vendor/account=blackbbs :blackbbs!u@h PRIVMSG #c :ok\r\n",
            "@ACCOUNT=blackbbs :blackbbs!u@h PRIVMSG #c :ok\r\n",
        ] {
            assert!(message(line).account.is_none());
        }
        assert_eq!(
            message(":blackbbs!u@h JOIN #c blackbbs :Board\r\n")
                .params
                .len(),
            3
        );
        assert!(
            message(":s 900 blackbbs blackbbs!u@h blackbbs :ok\r\n")
                .nick
                .is_none()
        );
    }
    #[test]
    fn credentials_require_canonical_plain_and_exact_fixture_identity() {
        let valid = "YmxhY2tiYnMAYmxhY2tiYnMAZml4dHVyZQ==";
        assert!(auth_payload("blackbbs", valid).is_ok());
        assert!(auth_payload("vaultbbs", valid).is_err());
        for bad in [
            "", "AAAA", "!!!!", "A===", "AA=A", "AB==", "AAB=", "AAAA\r\n",
        ] {
            assert!(auth_payload("blackbbs", bad).is_err());
        }
        assert!(Client::connect("Blackbbs", false).is_err());
        assert!(Client::connect("unknown", false).is_err());
    }
}

#[cfg(test)]
mod origin_bound_tests {
    use super::*;
    #[test]
    fn privmsg_origin_prefix_and_tags_have_a_combined_128_byte_limit() {
        let prefix = ":blackbbs!u@h ";
        let tag_fixed = "@account=blackbbs;other= ";
        let filler = 128 - prefix.len() - tag_fixed.len();
        let at_limit = format!(
            "@account=blackbbs;other={} {prefix}PRIVMSG #c :ok\r\n",
            "v".repeat(filler)
        );
        assert!(Message::parse(at_limit.as_bytes()).is_ok());
        let over_limit = format!(
            "@account=blackbbs;other={} {prefix}PRIVMSG #c :ok\r\n",
            "v".repeat(filler + 1)
        );
        assert!(Message::parse(over_limit.as_bytes()).is_err());
    }
}
