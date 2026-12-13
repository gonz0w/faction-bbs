# Local-board alpha on NetBSD ARM64

[Issue #440](https://github.com/gonz0w/faction-bbs/issues/440) exercised the
[NetBSD first-install guide](../../docs/quickstart-netbsd.md) on December 13, 2026.
The candidate was the [verified source archive](alpha-source-build.md) of
`bb42c3f1dbbd85b1da2cd76b07e73872de88f165`, SHA-256
`5d7df67d0c4243ef778857ff59357809a7528554495afc4b9b8026daf47917ba`.

## Fixture and build

One disposable NetBSD 11.0 evbarm/aarch64 VM used two virtual CPUs, 2 GiB of
RAM for compilation and 1 GiB for installation and use. The saved board stayed
stopped. QEMU opened its disk read-only beneath a fresh writable overlay.
Restricted networking exposed only a localhost administrative SSH forward.
Member SSH reached guest loopback through that administrative connection.

This was a fresh Faction install on an existing OS image. Before multiuser
startup, the operator moved inherited Faction startup scripts and settings
aside in the overlay. Inherited installation paths and the invitation file
were set aside and the old service accounts and group renamed. The first boot
reported a skipped root check because setup had already mounted root writable.
After an orderly shutdown the runtime boot reported a clean filesystem.

Both transferred archives passed SHA-256 checks. The first setup command
could not find `chown` before compilation. Using `/sbin/chown` allowed the
unprivileged build account to use the extracted source and offline Cargo cache.
With Rust and Cargo 1.96.0, Python 3.13.14 and the native C compiler, the
guide's `cargo build --workspace --release --locked` and both native helper
builds passed. Python commands used `python3.13`.

## Guide checks

| Step | Observed result |
| --- | --- |
| Preflight and install | The default preflight left the state and config directories absent. Installation created both home directories after initial `useradd` warnings. All six installed programs matched the build byte for byte. The administrative SSH configuration hash stayed unchanged. |
| Defaults | Both rc settings were `NO`, both status checks reported stopped, and the terminal socket, database and member listener were absent. The configuration specified eight sessions with experimental capacity off. |
| Startup | Interactive sysop initialization created Lobby. After editing the board name and welcome, the broker and then member SSH started with `onestart`. Both reported running. The only member listener was `127.0.0.1:2222` inside the guest. |
| Invitations and approval | The sysop signed in and a second restricted public key was added. Registration and a pending login withheld board identity and community access. The sysop used **S**, then **A**. The approved member reconnected and saw the custom welcome. |
| Classic and plain | At 80×24 the member used ANSI arrows and Enter to open Rooms and return. At 32×14 the plain menu accepted line commands, listed Lobby and posted message 1. The sysop read its body through **N** in plain mode. The plain menu and post transcript contained no ANSI CSI sequences. |
| Local chat | Two simultaneous SSH clients exchanged messages in `#lobby`. The plain receiver used `/poll` and the ANSI receiver saw the reply without polling. Both used `/quit`, returned to their menus and logged out with terminal echo restored. |

The first chat observation timed out waiting for unsolicited output on the
plain terminal. The [plain chat contract](../../docs/local-chat.md) requires
`/poll` or a blank line. Only the chat exchange was repeated with that input.
The original timeout was retained alongside the successful run.

## Shutdown and scope

SSH admission stopped before the backend. Both reported stopped, with no
Faction processes, terminal socket or member listener left. Both VM shutdowns
completed unmounts. The controllers and admin forwards exited, and both
offline overlay checks reported zero errors. All nine saved inputs matched
their original hashes. The disposable overlay, test credentials and temporary
directory were removed.

The source, six deployed binaries, eight configuration and startup files,
checksums and synthetic observations were retained privately. This checks
two simultaneous users and the configured eight-session default. It makes
no capacity or physical SBC claim. Boot enablement, backup and restore,
optional services, federation and public deployment were outside this run.
