# Run your first Faction board on NetBSD

The [`v0.1.0-alpha.1` source prerelease](https://github.com/gonz0w/faction-bbs/releases/tag/v0.1.0-alpha.1)
uses the shared Rust backend, SQLite and base OpenSSH. You get locally approved
accounts, ANSI and plain menus, message rooms and local chat.

The [NetBSD 11 ARM64 installation](../dev-docs/evidence/alpha-netbsd-install.md)
used a VM with two virtual CPUs, 2 GiB for compilation and 1 GiB for runtime.
The default is **eight sessions**. The check exercised two simultaneous
chat users. Physical SBCs and other NetBSD ports remain untested. See the
[source build](../dev-docs/evidence/alpha-source-build.md) and
[stopped recovery](../dev-docs/evidence/alpha-netbsd-recovery.md) records.

No HTTP, external database service, experimental admission library, setuid
frontend, NPF profile or host tuning is needed. The two password-work slots and
current Argon2 parameters stay unchanged.

## Build on the target

If you downloaded the release, [verify the source archive](../dev-docs/alpha-source-package.md#verify-the-download) before extraction.

Use a dedicated NetBSD host/VM, Rust 1.96+, Python 3.10+, Git and the native C
compiler. Build as a regular user from the checkout or extracted source root.
If the interpreter is named `python3.13`, use that name in each Python command.

```sh
cargo build --workspace --release --locked
python3 tools/build_terminal_frontend.py --output target/release/faction-tty
python3 tools/build_service_daemon.py --output target/release/faction-daemon
```

The helper below is for a **first installation**. It refuses existing Faction
accounts or deployment paths. For an existing manual installation, keep using
[the service guide](service-lifecycle.md); this helper is not an upgrader.
Keep your administrative SSH session/access separate from the BBS.

## Install without starting a listener

Copy the **public** SSH key of your first invited member/sysop to
`/root/invited.pub`. Use plain OpenSSH `.pub` lines, one per key; do not copy
private keys. More invited public keys can share this file. The installer adds
`restrict,pty` itself and accepts no member-supplied SSH options.

As root, in the built repository, inspect the read-only preflight first:

```sh
python3 tools/install_netbsd.py --authorized-keys /root/invited.pub
python3 tools/install_netbsd.py --authorized-keys /root/invited.pub --install
```

The default listener address is **127.0.0.1**, port **2222**. To host on an intended
private interface, pass the same explicit `--listen-address` and optional `--port`
to both commands. Wildcard addresses are rejected. The helper does not configure
a private network or firewall; use your chosen private interface and host policy.
If the host SSH keys do not exist, generate them first with `ssh-keygen -A`.

The helper installs the owner `factiond`, restricted terminal account
`factionterm`, private state/configuration, the native frontend, shared backend,
worker rollback binaries and opt-in rc.d scripts. Both services stay **disabled**.
It does not edit the administrative SSH daemon. That daemon must not admit the
`factionterm` account through a permissive alternate configuration.

The installed board has these useful paths:

| What | Path |
| --- | --- |
| Private board/database | `/var/db/faction` |
| Editable board name, welcome, palette and menu | `/var/db/faction/themes/base/theme.toml` |
| Service settings (eight-session default) | `/etc/faction/service.toml` |
| Invited SSH public keys | `/etc/ssh/faction/authorized_keys` |
| Dedicated BBS SSH settings | `/etc/ssh/faction/sshd_config` |
| Backend startup diagnostics | `/var/log/faction-broker.log` |

## Create your sysop and start the board

In a real terminal, initialize the first locally approved sysop. Passwords are
hidden and never passed as command arguments or environment variables:

```sh
su - factiond -c '/usr/local/libexec/faction --state-dir /var/db/faction init'
```

As factiond, edit `themes/base/theme.toml` inside `/var/db/faction` to set your
board name and welcome. Add your own licensed/original login art using the
[theme guide](theme-packs.md). Arrows/Enter and displayed hotkeys work together;
manual packs or [annual seasonal calendars and login screens](theme-packs.md#seasonal-calendar-and-login-screens) are optional. No archived scene art
is bundled. Restart the backend after editing its loaded theme.

As root, start the backend and then the dedicated member SSH service:

```sh
/etc/rc.d/faction_broker onestart
/etc/rc.d/faction_sshd onestart
/etc/rc.d/faction_broker onestatus
/etc/rc.d/faction_sshd onestatus
```

On the server itself, connect with your invited key:

```sh
ssh -tt -p 2222 -i ~/.ssh/your_member_key factionterm@127.0.0.1
```

From another machine, use the explicitly configured private address instead.
Verify the host key through your trusted administrative path. SSH admits the
invitation key; the BBS then asks for its **own** handle/password. Log in with the
sysop you initialized. You should see the board identity, welcome and menu.

## Invite a friend and have a conversation

1. Add their public key to the root-owned authorized-keys file using the form
   `restrict,pty ssh-ed25519 BASE64_PUBLIC_KEY`. Keep mode `0644`; no restart is
   needed for key-file edits. Do not reuse this account for host administration.
2. They connect to `factionterm` with their own SSH key and choose **R** to register.
   Their new BBS account remains pending and cannot see community content.
3. Log in as sysop, choose **S**, then **A**, and enter their handle to approve them.
4. They reconnect, choose **L**, and enter their local BBS credentials. Each person
   has a separate handle even though SSH uses the common restricted terminal UID.
5. Choose **R** to find rooms, **P** to post and **N** to read new messages. The
   sysop's **S / C** creates another room. **C** enters local chat; type `/help`,
   talk in `#lobby`, and use `/quit` to return to the menu. **Q** logs out.

Try two terminals in `#lobby`. On a plain terminal, type `/poll` or press
Enter on a blank line to read new chat. Room posts and chat stay on this
board. Base OpenSSH abuse protection can delay rapid reconnects.

### Optional previews

These features require separate setup and were outside the default install check.

- [Files](file-areas.md) uses a separate restricted SFTP listener for transfers.
- [Other BBSes](other-boards.md) lists locally reviewed connection cards.
  Each destination decides whom to admit.
- [Encrypted home mail](online-mail.md) uses the native client and a compatible
  home server. Keys and decryption stay on the member's device. Ordinary SSH
  cannot open the private inbox.
- The [Lua arcade](lua-doors.md) adds a Doors menu, Signal Hunt and Neon Salvage.

The default setup does not provide a sandbox for arbitrary programs.
Federated services, payments and a browser portal are outside this guide.

## Check the installed layout (unreleased)

The alpha.2 development source includes the checker. The published alpha.1
archive does not. See the [NetBSD 11 ARM64 results](../dev-docs/evidence/alpha2-netbsd-rehearsal.md).
From the source tree on NetBSD, run with Python 3.10 or newer.

```sh
python3 -B tools/check_netbsd_install.py
```

The checker compares fixed first-install account, group and durable file metadata
with the installer contract. It covers managed directories, six binaries, service
and dedicated SSH configuration, the invitation file, and rc.d and rc.conf.d
files. It checks the private state directory itself without entering it. It does
not inspect configuration contents, board data, running services, runtime sockets
or optional extensions. Services may be stopped. It does not change the
installation.

Run as an account able to inspect the relevant metadata and look up the service
identities. Insufficient access or failed lookups leave checks incomplete. The
exit status is 0 for matches, 1 for drift or missing items, and 2 for incomplete
observations or an unsupported platform. Status 2 takes precedence. This checks
the layout only and does not establish service health or security.

### Preview maintenance

Add `--preview` to the command to get guidance from fresh observations. The
preview makes no changes and keeps the same exit statuses. A BBS sysop
coordinates members, while the OS administrator reviews host resources.

For a healthy layout, the preview says `No layout changes indicated.` If
`/etc/faction/service.toml` has mode `0600` where `0644` is expected, it reports
`REVIEW` and exit status 1. The mode may be an intentional administrator setting,
so the OS administrator should review it before any separately approved work.
If metadata access is denied, the preview reports `HOLD` and exit status 2.
The OS administrator must investigate the accounts and path metadata locally.
Missing paths can also produce `HOLD` with exit status 1. Do not change resources
with unresolved metadata or follow unsafe links.

Before separately approved maintenance, preserve administrator settings and
verify separate administrative SSH access. Coordinate members, close member SSH
admission and drain sessions, then verify the backend is stopped. Verify a
complete stopped backup and matching recovery files, including binaries, config,
state and schema, with a tested restore procedure. Recheck the layout,
configuration and service health before reopening admission. The preview does
not authorize repairs or establish that an upgrade or revert has been tested.
Optional integrations, configuration contents, runtime health, board content,
backup completeness and restore validity are outside its inspection.

## Move an alpha.1 board while stopped (unreleased)

The [NetBSD rehearsal](../dev-docs/evidence/alpha2-netbsd-rehearsal.md)
covers the default core board with schema 20 on both sides. Keep separate
administrative access throughout. Do not run the first-install helper over
an existing board.

1. Identify both source revisions and verify the corresponding binaries,
   database schema and configuration. Build both native helpers on the
   target. Review the candidate's layout report and preview. Resolve drift
   and incomplete observations before proceeding.
2. Notify members, close dedicated SSH admission, let sessions and local
   consoles exit and stop the backend. Confirm the board is idle. Follow
   the [backup instructions](#keep-it-running-and-keep-a-backup) below.
   Verify counts and rehearse a fresh restore. Protect the original private
   state, old executables, theme, rc files, service settings, SSH configuration
   and invitation keys separately.
3. With services stopped, replace all six programs in `/usr/local/libexec`
   with the verified candidate set. These are `faction`, `faction-member`,
   `faction-broker`, `faction-service`, `faction-tty` and `faction-daemon`.
   Check each file against its build and retain root ownership, group
   `wheel` and mode `0755`. Keep local settings intact.
4. Recheck the layout, dedicated SSH configuration and
   [service configuration](service-lifecycle.md). Before admitting members,
   use the local console to verify an approved login, pending denial and a
   known post. Check the custom theme, start the backend and verify its
   status and socket. Only then start member SSH and confirm the welcome.

**If any check fails, keep admission closed.** Stop the backend and set the
candidate state aside. Use the matching older binaries and verified pre-change
backup to [restore into a fresh path](export-restore.md#restore-and-cutover).
Restore the matching settings and theme. Recheck access and content and
reconcile later revocations and password changes before reopening. Changes
since the backup may be lost. Never downgrade the live database in place.
Switching to the worker backend cannot restore an earlier board version.

## Keep it running and keep a backup

After checking the board, opt into startup at boot:

```sh
printf 'faction_broker=YES\nfaction_broker_backend=shared\n' > /etc/rc.conf.d/faction_broker
printf 'faction_sshd=YES\n' > /etc/rc.conf.d/faction_sshd
```

To stop or reload a theme, stop SSH admission, then the backend. Restart in the
opposite order. A backend restart disconnects members; announce maintenance.
Never delete live pidfiles or credential lock files.

```sh
/etc/rc.d/faction_sshd onestop
/etc/rc.d/faction_broker onestop
```

### Rehearse recovery before you need it

For the default local board, stop both services as shown above and close
all local consoles. Confirm both services report stopped with `onestatus`.
The core exporter supports online snapshots, but this rehearsal uses a stopped
board. If you installed file areas, use the [complete stopped backup](file-areas.md#complete-backup-and-fresh-restore)
and [bundle checks](backup-checks.md) instead. The core export includes the
catalog and leaves file bytes behind.

Run the following commands as root to switch to the board owner. Create the
private backup directory once. Choose a new filename for each export. Stop
if any command fails.

```sh
su - factiond -c 'mkdir -m 700 /home/factiond/backups'
su - factiond -c '/usr/local/libexec/faction --state-dir /var/db/faction export /home/factiond/backups/board-001.sqlite3'
su - factiond -c '/usr/local/libexec/faction verify-export /home/factiond/backups/board-001.sqlite3'
```

Check the reported counts against your board. The SQLite snapshot (mode `0600`)
contains plaintext private content, account approvals, password hashes, room
posts, unread positions and retained local chat. Live sessions do not carry
over. Verification checks structure and integrity. It cannot prove who made
the snapshot. Protect trusted copies in transit and off-host storage.

Restore to a **path that does not exist** under the private directory. Even an
empty destination directory will be refused. Leave the original board intact.
Wait for restore to finish before you open the new board.

```sh
su - factiond -c '/usr/local/libexec/faction --state-dir /home/factiond/backups/rehearsal-001 restore /home/factiond/backups/board-001.sqlite3'
su - factiond -c '/usr/local/libexec/faction --state-dir /home/factiond/backups/rehearsal-001 login --plain'
```

Use your own approved account. Press **R** and Enter to list rooms, then **H**
and Enter to read a known post by room ID. Log out with **Q** and Enter. If you
control a pending test account, repeat the login command and confirm that it
cannot reach the menu.

A failed restore can leave output behind. Inspect it with services stopped
and retry with a fresh name. Never merge histories or copy old WAL files into
the restored board.

Keep protected copies of the matching binaries, theme and art, optional
packs, service and rc settings, SSH configuration and invitation keys
separately. Back up external door saves with their host. Members retain their
own private mail vaults and keys on their devices.

For upgrade rollback, use the matching older binaries and verified pre-upgrade
backup in fresh paths. Reconcile later revocations and password changes before
allowing remote access. Review the [cutover procedure](export-restore.md#restore-and-cutover)
and [service configuration](service-lifecycle.md) before switching boards.
