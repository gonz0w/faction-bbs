# Roaming visit with device-private home mail

[Issue #468](https://github.com/gonz0w/faction-bbs/issues/468) joins the
[per-binding roaming proof](../docs/roaming-authentication.md) with the
[foreground mail interaction](../docs/local-mail-inbox.md) in one disposable
software fixture. The observation covers a synthetic visit. It does not establish
production operation or independent physical hosts.

## Observation

A NetBSD 11 ARM64 QEMU guest used two virtual CPUs and restricted loopback
networking. Compilation used 2 GiB and Rust 1.96.0 with locked offline inputs.
The runtime used 1 GiB. The application build used source revision `66fa5e6`.
The uninstalled OpenSSH 10.6p1 test signer matched the binary digest from the
[qualified signer record](evidence/signer-qualification/README.md). Two synthetic
homes used Prosody 13.0.7 and the previously qualified closed-peer modules.
The two native device fixtures ran under the same guest UID. The visit uses the
local per-UID binding and manual owner commands from the earlier roaming proofs.

A pending local member was denied over SSH. After explicit approval and binding,
a valid certificate for a different UID was also denied. The approved member
entered through a restricted transport account. During that same native SSH visit,
the member opened home mail locally, received one addressed text and replied.
The correspondent accepted the reply. Stopping both home services produced an
honest outage result. Locking the mail view returned to the same SSH child and a
usable board menu. Disabling the local binding stopped that roaming access.
Ordinary SSH still explained the native mail boundary and allowed local password
access.

A separate native test submitted identical message bytes to the intended device
and to an independently generated device with the same account and device labels
but different keys. The intended device accepted the text. The other device
rejected it without changing its encrypted store. This control used a separate
message from the live exchange.

The board observation contained 295 I/O records across seven reconstructed
streams, totaling 95,330 bytes. The scan covered six nonempty board files,
including the database and WAL, and three nonempty fixture logs. The selected
synthetic body, reply, identity and credential canaries did not appear in those
observations. After service shutdown, a second audit checked the same trace,
three logs and four remaining files for those markers and representations of
the synthetic member's private SSH key. It also verified the service denial
after admission. The WAL and shared-memory files were gone by then. No private
mail key was exported for inspection. These checks cover the selected markers.

Certificate expiry controls new SSH admission. It does not terminate a session
already admitted. Local member, binding and issuer revocation remain separate
checks. Devices using one binding share a BBS identity. This fixture does not
establish per-device attribution for that binding, automatic enrollment, online
issuance, attachment behavior or physical-host isolation.

## Fixture and checks

The guest-only [board helper](../tools/visit468_board.py),
[mail helper](../tools/visit468_mail.py) and
[visit coordinator](../tools/visit468.py) require the marked disposable guest.
They create synthetic state and credentials for this run. The operator must
prepare the guest, build the current source and qualified signer, stage the two
closed-peer mail modules, and arrange the named executables before running them.
The signer is not installed as a system issuer. Run the coordinator only after
reviewing its fixture paths and obtaining separate authority for the guest.
The guest needs the disposable marker in `/root/owned468` containing `468`,
the source under `/var/tmp/visit468/src` and root-owned binaries under
`/var/tmp/visit468/bin`. Build `faction`, `faction-service`, the C frontend
`faction-tty`, `roaming_owner_fixture`, and the network-mail client with
`home_mail_fixture` and `mail_correspondents_fixture`. Stage the qualified
`ssh-keygen` there. Keep inherited board startup disabled. Use separate
`factiond`, `factionterm`, `factionbuild`, `maila` and `mailb` guest accounts.

Run the offline helper checks from the repository root with Rust 1.96.0.

```sh
python3 -B -m unittest discover -s tools -p 'test_visit468*.py'
cargo test --offline --locked -p faction-client --features network-mail --test visit468_recipient
```

In the prepared guest, run each action as the guest operator. Inspect a failure
before continuing. Keep all captures and credentials in the private fixture.

```sh
cd /var/tmp/visit468/src/tools
umask 077
python3.13 -B visit468_board.py prepare
python3.13 -B visit468_mail.py provision
python3.13 -B visit468_board.py start
python3.13 -B visit468.py pending
python3.13 -B visit468_board.py stop
python3.13 -B visit468_board.py approve
python3.13 -B visit468_board.py start
python3.13 -B visit468_mail.py start
python3.13 -B visit468_board.py renew
python3.13 -B visit468.py visit
python3.13 -B visit468_board.py stop
```

The coordinator stops both homes and disables the binding. Verify that all
guest fixture processes and listeners are gone before powering down. In this
run only the administrative guest listener remained. After shutdown, the VM,
controller and loopback forward were gone. The closed overlay passed its
image check and was removed. The stopped source disk and kernel hashes matched.

The first service start failed because the restrictive creation mask made the
fixture configuration unreadable to the service user. A targeted permissions
correction allowed the pending control to run. The first visit attempt stopped
before tracing because its process lookup did not match the guest's displayed
command name. The corrected lookup checked the service PID and executable before
capturing. Both failures remain distinct from the subsequent observation.
The successful live coordinator had SHA-256
`e9044751469324cd6c0d3c6da57ff22035b28a4f5d8a621053b52f34ce29408a`.
The expanded audit in the current coordinator ran separately on the captured
evidence. All 12 offline Python checks passed on the host and in the guest.
