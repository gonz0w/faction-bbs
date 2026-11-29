//! Trusted foreground review returns only owned inputs. It never creates a worker.
use super::*;
use faction_client::{
    mail_network::Settings,
    mail_watch::{ReviewedBinding, StartRequest},
};

impl Screen<'_> {
    pub(super) fn fresh_line(
        &mut self,
        label: &str,
        cap: usize,
        secret: bool,
        deadline: Instant,
    ) -> io::Result<Zeroizing<String>> {
        if Instant::now() >= deadline {
            return Err(io::ErrorKind::TimedOut.into());
        }
        if secret {
            rustix::termios::tcflush(&self.term.input, rustix::termios::QueueSelector::IFlush)?;
        }
        self.print(label)?;
        let mut value = Zeroizing::new(String::with_capacity(cap));
        loop {
            if Instant::now() >= deadline {
                return Err(io::ErrorKind::TimedOut.into());
            }
            if !self.term.ready(50)? {
                continue;
            }
            let byte = self.term.byte()?;
            if Instant::now() >= deadline {
                return Err(io::ErrorKind::TimedOut.into());
            }
            self.activity = Instant::now();
            match byte {
                3 | 4 => return Err(io::ErrorKind::Interrupted.into()),
                b'\r' | b'\n' => {
                    self.print("\r\n")?;
                    return Ok(value);
                }
                8 | 127 => {
                    if value.pop().is_some() && !secret {
                        self.print("\x08 \x08")?;
                    }
                }
                b if (32..=126).contains(&b) && value.len() < cap => {
                    value.push(b as char);
                    if !secret {
                        self.print(&(b as char).to_string())?;
                    }
                }
                _ => return Err(invalid()),
            }
        }
    }
    pub(super) fn fresh_request(
        &mut self,
        vault: &CheckpointVault,
        settings: &Settings,
        path: &Path,
        config: &Path,
    ) -> io::Result<Option<StartRequest>> {
        let reviewed = match ReviewedBinding::capture(vault, settings, now()?) {
            Ok(reviewed) => reviewed,
            Err(_) => {
                self.print("Fresh checks unavailable; check current\r\nverified peer and archive state.\r\n")?;
                self.pause()?;
                return Ok(None);
            }
        };
        self.clear()?;
        self.print("[LOCAL / EXPERIMENTAL FRESH CHECKS]\r\n")?;
        self.show("Reviewed home: ", reviewed.home())?;
        self.show("Reviewed peer: ", &reviewed.peer().address)?;
        self.print(&format!(
            "Peer device: {}\r\nPeer identity: ed25519:{}\r\nLocal device: {}\r\n",
            reviewed.peer().device,
            hex(&reviewed.peer().identity),
            reviewed.local_device()
        ))?;
        self.print("120 seconds from final consent.\r\nOne background worker; at most four\r\nserial one-page archive checks.\r\nKeys and home password stay unlocked\r\nin shared process memory. Automatic\r\nencrypted archive cursor advancement.\r\nStop is cooperative; blocked OS/native\r\nwork may delay cleanup beyond expiry.\r\nNo renewal, sends, receipts, presence\r\nor key publication. Results may be\r\nincomplete; no fresh-inbox guarantee.\r\nNotice visibility waits for safe menu\r\nredraws; drafts/games stay untouched.\r\n")?;
        if !self.confirmation_matches("Type start for 120-second fresh checks: ", "start")? {
            return Ok(None);
        }
        let consent_at = Instant::now();
        let deadline = consent_at + Duration::from_secs(120);
        let checkpoint = self.fresh_line(
            "Fresh worker checkpoint passphrase (hidden): ",
            128,
            true,
            deadline,
        )?;
        let mut checkpoint_password = Zeroizing::new(Vec::with_capacity(128));
        checkpoint_password.extend_from_slice(checkpoint.as_bytes());
        drop(checkpoint);
        let home_password =
            self.fresh_line("Fresh home password (hidden): ", 128, true, deadline)?;
        if Instant::now() >= deadline {
            return Err(io::ErrorKind::TimedOut.into());
        }
        Ok(Some(StartRequest {
            consent_at,
            store_path: path.to_owned(),
            config_path: config.to_owned(),
            reviewed,
            checkpoint_password,
            home_password,
        }))
    }
}
