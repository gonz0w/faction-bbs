//! One identical addressed message against independently generated devices.
#![cfg(feature = "native-mail")]
use faction_client::{
    mail_checkpoint::{CheckpointVault, Direction, Wire},
    mail_data::{Data, hex},
    mail_vault::Store,
};
use std::{
    fs,
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
};

const NOW: u64 = 1_798_000_000;
const PASS: &[u8] = b"visit468 synthetic fixture passphrase";

struct Owned(PathBuf);
impl Owned {
    fn new() -> Self {
        let mut nonce = [0; 16];
        getrandom::fill(&mut nonce).unwrap();
        let path = std::env::temp_dir()
            .canonicalize()
            .unwrap()
            .join(format!("visit468-recipient-OWNED-{}", hex(&nonce)));
        fs::DirBuilder::new().mode(0o700).create(&path).unwrap();
        fs::write(path.join("OWNED"), b"468").unwrap();
        Self(path)
    }
    fn vault(&self, name: &str, account: &str, device: u32) -> CheckpointVault {
        CheckpointVault::create(
            Store::at(&self.0.join(name), true).unwrap(),
            Data::new(account.into()).unwrap(),
            PASS,
            device,
            NOW,
        )
        .unwrap()
        .0
    }
}
impl Drop for Owned {
    fn drop(&mut self) {
        assert_eq!(fs::read(self.0.join("OWNED")).unwrap(), b"468");
        fs::remove_dir_all(&self.0).unwrap();
        assert!(!self.0.exists());
    }
}

fn assert_unintended_device_cannot_receive(wrong: &mut CheckpointVault, wire: &Wire, path: &Path) {
    let before = fs::read(path.join("mail.fkv")).unwrap();
    assert!(wrong.history().unwrap().is_empty());
    assert!(wrong.receive(wire, NOW).is_err());
    assert!(wrong.history().unwrap().is_empty());
    assert!(wrong.pending(NOW).unwrap().is_empty());
    assert_eq!(fs::read(path.join("mail.fkv")).unwrap(), before);
}

#[test]
fn identical_wire_requires_the_addressed_device_keys() {
    let owned = Owned::new();
    let mut alice = owned.vault("alice", "alice@homea.test", 101);
    let mut bob = owned.vault("bob", "bob@homeb.test", 202);
    // Even equal address and device labels do not confer the private keys.
    let mut wrong = owned.vault("wrong", "bob@homeb.test", 202);
    let sender_bundle = alice.bundle().unwrap();
    let recipient_bundle = bob.bundle().unwrap();
    assert_ne!(recipient_bundle.identity, wrong.bundle().unwrap().identity);
    for recipient in [&mut bob, &mut wrong] {
        recipient
            .enroll(
                "alice@homea.test",
                101,
                &format!("ed25519:{}", hex(&sender_bundle.identity)),
                NOW,
            )
            .unwrap();
    }
    alice
        .enroll(
            "bob@homeb.test",
            202,
            &format!("ed25519:{}", hex(&recipient_bundle.identity)),
            NOW,
        )
        .unwrap();
    alice.start(&recipient_bundle, NOW).unwrap();
    let wire = alice
        .queue(
            [68; 16],
            "visit468 addressed text",
            "private recipient canary",
            NOW,
            NOW,
        )
        .unwrap();
    let unchanged = wire.clone();
    assert_unintended_device_cannot_receive(&mut wrong, &wire, &owned.0.join("wrong"));
    assert_eq!(wire, unchanged);
    assert!(!bob.receive(&wire, NOW).unwrap().duplicate);
    let records = bob.history().unwrap();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].direction, Direction::Received);
    assert_eq!(records[0].subject.as_str(), "visit468 addressed text");
    assert_eq!(records[0].body.as_str(), "private recipient canary");
    assert_unintended_device_cannot_receive(&mut wrong, &wire, &owned.0.join("wrong"));
    assert!(bob.receive(&wire, NOW).unwrap().duplicate);
    assert_eq!(bob.history().unwrap().len(), 1);
    assert_eq!(wire, unchanged);
}
