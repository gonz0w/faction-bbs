# Stopped alpha board recovery on NetBSD

[Issue #441](https://github.com/gonz0w/faction-bbs/issues/441) exercised the
[operator rehearsal](../../docs/quickstart-netbsd.md#rehearse-recovery-before-you-need-it)
on December 13, 2026. The non-root board owner used the
[NetBSD installation's](alpha-netbsd-install.md) exact `faction` executable from
[alpha source](alpha-source-build.md) `bb42c3f1dbbd85b1da2cd76b07e73872de88f165`.
The installed and transferred executable shared SHA-256
`8549d56154dfb38aa6d581ff4ed4b5bbc76720fc22f69140757bccf6e81dcf6a`.

## Fixture and commands

One disposable NetBSD 11.0 evbarm/aarch64 VM used two virtual CPUs and 1 GiB
of RAM. The saved board stayed stopped. QEMU opened its backing disk read-only.
The guest used restricted networking with one localhost admin SSH forward.
Before multiuser startup, inherited Faction startup scripts, settings, owner
home, state and CLI were moved aside on the writable overlay. The existing
`factiond` account received fresh private home and state directories. No
Faction service, member listener or live user data participated.

The following commands ran as `factiond` in real terminal sessions. Initialize
the sysop, register two members, use **S**, **A** to approve only the first,
then sign in as that member and use **P** to post a subject and body in Lobby
(room 1). Quit each session before continuing.

```sh
/usr/local/libexec/faction --state-dir /var/db/faction init
/usr/local/libexec/faction --state-dir /var/db/faction register
/usr/local/libexec/faction --state-dir /var/db/faction register
/usr/local/libexec/faction --state-dir /var/db/faction login --plain
/usr/local/libexec/faction --state-dir /var/db/faction login --plain
```

With no Faction processes, backend socket or member listener, the operator
ran the following commands as the same owner. The first login used the
approved account and the second used the pending account. The final command
deliberately targeted the already restored directory and **must fail**.

```sh
mkdir -m 700 /home/factiond/backups
/usr/local/libexec/faction --state-dir /var/db/faction export /home/factiond/backups/board-001.sqlite3
/usr/local/libexec/faction verify-export /home/factiond/backups/board-001.sqlite3
/usr/local/libexec/faction --state-dir /home/factiond/backups/rehearsal-001 restore /home/factiond/backups/board-001.sqlite3
/usr/local/libexec/faction --state-dir /home/factiond/backups/rehearsal-001 login --plain
/usr/local/libexec/faction --state-dir /home/factiond/backups/rehearsal-001 login --plain
/usr/local/libexec/faction --state-dir /home/factiond/backups/rehearsal-001 restore /home/factiond/backups/board-001.sqlite3
```

## Observations

- Export, verification and first restore each reported three members, one
  room, one post and one channel. The export had mode `0600`. Both the backup
  parent and the restored directory had mode `0700`.
- The approved member logged in with the original password, listed Lobby
  and read the original subject and body through **H**. The pending member
  received the approval notice without the community menu or post.
- The repeat restore exited 1 with `Faction: state I/O failed`. The diagnostic
  is generic. The known occupied destination and unchanged SHA-256 hashes
  of both database files and the snapshot confirmed no overwrite. No snapshot
  sidecars or recovery staging directories remained.
- The source database and snapshot kept their hashes through recovery.
  No Faction process, terminal socket or member listener remained. The guest
  unmounted cleanly, the VM and controller exited, the admin forward closed
  and the offline overlay check reported zero errors. All nine sealed inputs
  matched. Private command inputs and synthetic observations were retained.
  The overlay, synthetic databases, credentials and temporary directory were removed.

This tested core recovery and refusal. It did not exercise a live cutover,
version downgrade, optional file bundles, device mail recovery or physical hardware.
