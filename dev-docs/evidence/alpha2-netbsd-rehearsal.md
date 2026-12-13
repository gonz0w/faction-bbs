# Alpha.2 on NetBSD ARM64

[Issue #458](https://github.com/gonz0w/faction-bbs/issues/458) tested the
[quickstart](../../docs/quickstart-netbsd.md) on December 13, 2026. The operator
installed the candidate from scratch, then used a separate alpha.1 board to
test stopped replacement and recovery. Both boards used SQLite schema 20
and service configuration version 1. No schema migration occurred.

## What ran

- **Candidate** — [#457 source](alpha2-source-build.md) at
  `51def7ddfd0eac81eb847eba59601d6b3d49fc3f`, archive SHA-256
  `cb97494a7be783191eb68973030cd7ac4b40bf0d5113aa9acab185e529e18e81`.
  Only prose changed through `bdc76a072eb0c4f5effda7b70a5071e976a76e17`.
- **Baseline** — the six retained [#440 executables](alpha-netbsd-install.md)
  built from `bb42c3f1dbbd85b1da2cd76b07e73872de88f165`. Only prose changed
  through the [alpha.1 tag](https://github.com/gonz0w/faction-bbs/releases/tag/v0.1.0-alpha.1)
  at `e14e511b71d6a5fe5680e3ec8f2bbb628dc78078`. The installer, deployment
  templates and base theme were identical across the two builds.

The disposable #458 NetBSD 11.0 evbarm/aarch64 VM had two virtual CPUs, 2 GiB
for the build and 1 GiB for each runtime boot. QEMU used restricted networking,
one localhost admin SSH forward and read-only backing. Member SSH ran through
the admin connection to guest loopback. In the overlay, the operator set aside
inherited startup files before multiuser boot, isolated inherited board files
and renamed old service identities. The setup boot skipped the root filesystem
check because root was already mounted writable. Both runtime boots started
from the same stopped, pre-install disk image.

The guest verified the candidate archive and cached dependency archive by
SHA-256. An unprivileged account ran the locked release workspace build
offline with two Cargo jobs, then both native helper builds in the quickstart.
Rust and Cargo were 1.96.0, Python 3.13.14 and NetBSD cc 12.5.0.
NetBSD tar reported unsupported macOS provenance attributes on the old
executables. All six extracted files matched the retained deployment hashes
before use. Each installed set matched the corresponding files byte for byte.

### SHA-256 of the NetBSD executables

| Program | Alpha.1 baseline | Alpha.2 candidate |
| --- | --- | --- |
| `faction` | `8549d56154dfb38aa6d581ff4ed4b5bbc76720fc22f69140757bccf6e81dcf6a` | `ac0d4c1c09270207e8288e06ff4c5ba29dd51a1f388378b8ef38108e175b1593` |
| `faction-member` | `3e195ee6d5099c7a80e03c783ffa07924e0fd876ff97081b228e068eb2a61b24` | `2c607629a30614f3813c5786d064ffeb60e9d483feda1c519d7a7861a51cf11a` |
| `faction-broker` | `9af9f03132bca8fbad47d72646abaced551531f2e8037812dd73b633ed44e41e` | `62df595ab8cc2fcbe31b59002f228ddcf80e013a9d1332795cfad5fa7a2e50f6` |
| `faction-service` | `b81398a2a2a2f921a3d19433121df94452c1842654a32aacbdc013bca5cab93d` | `fa72430b2f6d001c0f8b561be381e76d4097c2c4a1501d244bbdb622bf8674fc` |
| `faction-tty` | `d1890c9d4afbd937b541e07629fa95e312c48ed3ee7b553ed4a1aa6a2b322a0c` | `d1890c9d4afbd937b541e07629fa95e312c48ed3ee7b553ed4a1aa6a2b322a0c` |
| `faction-daemon` | `1712227c4637b1cf2ff25ba680f01fcced54cd0fc213ba0696d0bc68b89ccd1d` | `1712227c4637b1cf2ff25ba680f01fcced54cd0fc213ba0696d0bc68b89ccd1d` |

## Fresh install and inspection

Preflight refused an existing configuration directory. After removal of the
empty test directory, normal preflight left state and config absent.
Installation left both rc settings disabled, with no database, terminal socket
or member listener. Administrative SSH configuration stayed unchanged.

| Observation | Report and preview |
| --- | --- |
| Default install | 26 matches, exit 0 |
| Service config deliberately changed from mode 0644 to 0600 | 25 matches, one drift, `REVIEW`, exit 1 |
| Administrator restored mode 0644 | Original report reproduced, exit 0 |

Two previews in each of the first two states were byte-identical within that
state. Before and after each pair, hashes and metadata of the checked binaries,
settings, base theme files and log matched, as did the listening socket list.
No database or backend socket appeared. These comparisons were external to
the metadata checker.

The local sysop initialized Lobby and customized the welcome. With the backend
and dedicated SSH started explicitly, a second invitation key allowed
registration. A pending account could not see the welcome or menu. After
sysop approval the member used arrows and Enter in an 80×24 ANSI session,
then listed Lobby and posted through a 32×14 plain session without ANSI CSI.

## Stopped replacement and recovery

1. On the separate baseline install, the sysop approved one member and left
   another pending. The approved member posted to Lobby. SSH showed the
   customized welcome and denied the pending account. Sessions logged out,
   admission stopped, then the backend stopped. Process, listener and socket
   checks confirmed the board was idle.
2. The owner exported and verified three members, one room, one post and one
   channel. A fresh restore passed approved login, post and pending-denial checks.
   Reusing that destination failed with exit 1. Both database hashes and the
   export hash survived the refusal with no staging residue. The operator saved
   private state, binaries, theme, invitation and service settings separately.
3. The operator replaced all six executables manually while stopped. Settings
   and theme hashes and modes matched. Layout, SSH syntax, service configuration,
   schema, approved login, post subject and body, and pending denial passed
   before admission. After backend startup, SSH showed the custom welcome
   and rooms for the approved member and denied the pending member.
4. After logout and another stop, withholding the terminal frontend gave 25
   matches, one drift, `HOLD` and exit 1. The operator kept admission closed.
   The checker neither enforces that decision nor repairs the installation.
5. The operator set the candidate state aside, installed the matching old
   executables, verified the original export again and restored into another
   absent path. The restored tree moved into the vacant state location. The
   saved theme was restored separately and the unchanged host settings checked
   against their saved identities. The same pre-admission and SSH checks passed
   on the recovered board.

## Limits and cleanup

Recovery returns to backup time. Reconcile later revocations, credential changes
and lost writes before admitting members. Only synthetic core data was tested.
File bytes, external saves, optional services and device-private mail require
separate recovery. This exercise covered neither an in-place downgrade nor
worker fallback, automatic repair, live migration, hardware or capacity.

The eight-session configuration kept experimental capacity off. Admission,
credential slots, helper and drain [limits](../../docs/policy/resources.md)
were unchanged. Each runtime ended without board processes, listener or
terminal socket. Each shutdown closed the VM, controller and admin forward
and passed the offline image check. All nine sealed inputs matched afterward.
The saved board stayed stopped. Temporary disks and credentials were removed.
