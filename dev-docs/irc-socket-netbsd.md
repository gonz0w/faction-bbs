# One IRC TLS socket alongside local chat on NetBSD

**Decision for [#489](https://github.com/gonz0w/faction-bbs/issues/489)**
on 17 December 2026. Proceed to a separately reviewed adapter experiment.
Keep deployed chat local. A stalled TLS peer left two active local chat
sessions responsive on NetBSD 11.0 ARM64 with two CPUs and 1 GiB. Neither
the eight-session service nor two linked boards ran in this check.

## One stalled connection, two active terminals

The [local adapter](../tools/irc_tls_probe/socket/local.rs) opened a fresh
Board, authenticated two approved members and obtained real chat leases.
Each member had access to their own private channel and a common local
channel. Attempts to join and read the other private channel failed.
The terminal driver erased drafts through the line editor and sent numbered
messages in alternating 250 ms busy and quiet periods for four seconds.
The plain PTY received no escape sequences. The ANSI PTY allowed only the
clear-line sequence. Each private marker appeared only on its owner's PTY.
The client sent no application bytes. Both closed leases rejected reads.

The first PTY run failed the 300–650 sweep requirement with 234 sweeps.
Polling TLS alone made local input wait on a timer. The guest clock was
100 Hz. Twelve idle 10 ms poll requests took 18.68–22.50 ms each.
The corrected poll set included each PTY for input or queued output
alongside the client. The driver, 10 ms timeout and acceptance bounds
stayed unchanged. Results from the untraced run follow.

| Observation | Result |
| --- | ---: |
| Client setup, included in connection deadline | 151 µs |
| Sweeps until the five-second deadline was observed | 362 in 5.021730 s |
| Longest poll / interval between sweep starts | 22.455 / 22.548 ms |
| Longest active sweep including Board work | 829 µs |
| Native handshake calls / longest call | 1 / 141.584 µs |
| Maximum combined socket bytes in one turn | 1,465 |
| Local sends per member, busy + quiet | 32 + 16 |
| Sender receipts, p95 / maximum | 96, 0.790 / 2.569 ms |
| Other member receipts, p95 / maximum | 96, 0.803 / 2.737 ms |

An absolute deadline is checked when the loop runs. It forbids further
TLS progress at expiry. It cannot wake a sleeping kernel on time. Board
opening, authentication and peer setup preceded the client clock. SQLite,
provider initialization, certificate processing, random input and filesystem
work can block. The observed times give no worst-case or capacity guarantee.

A separate `ktrace -i -t c` run of the driver, decoded with `kdump -d -E`,
showed one client socket (fd 9), one in-progress connect and one
`SO_ERROR` check. The disposable peer alone listened (8) and accepted (10).
The highest observed allocated descriptor was 10 under a limit of 64.
The probe started two additional threads, the Rust test worker and the
synthetic peer. There was no client worker, resolver or reconnect.
Python drove both terminals outside the measured process. The trace
included 204 fsync calls. Trace timings are excluded above.

## What the socket tests establish

All ten [non-PTY cases](../tools/irc_tls_probe/socket/tests.rs) passed.
The driver explicitly ran the eleventh with its owned PTYs.

- A numeric IPv4 loopback socket had nonblocking and close-on-exec flags.
  Private trust and DNS checking preceded synthetic registration over TLS
  1.3. Wrong name and wrong root both closed with no application writes,
  even with the correct root in the ambient file.
- The client used one link turn per sweep for connect completion, one TLS
  operation with a combined 4,096-byte wire budget, or one CRLF frame.
  A fragmented exchange delivered registration once. Buffered plaintext
  advanced without another network event. A held frame initially caused a
  busy loop on further readable input. Removing the socket from the poll
  set until consumption or expiry fixed that failure.
- A frame of 8,703 bytes passed. Overflow and a second pending submission
  failed. Controlled time exercised the original five-second connect,
  partial-frame and pending-write deadlines and 30-second held-line limit.
  A one-byte write allowance left ciphertext unfinished. Withdrawing
  authority then closed the link and stopped further calls. Write pressure
  used injected adapter quotas. The stall produced a real would-block
  read. This did not saturate a kernel send buffer.
- Link loss ended the connection without a retry or replay path. The
  experiment injects authority and recognizes framing only. It does not
  connect the [independent endpoint](irc-transport.md#independent-endpoint-proof)
  to an authenticated IRC account or prove delayed-write revalidation.
  Registration uses fixed fixture bytes. Capability, message, rate,
  registration, pairing, consent, idle and explicit retry rules in the
  [transport limits](irc-transport.md#hard-stops-for-a-prototype) still
  apply to an adapter. There is no general command input.

The poll loop models one link unit alongside two local sessions. It does
not exercise the service's entire 16-unit scheduler, admission, SSH,
credential helpers or kernel slots. Host checks covered private history
and regrant, ordinary command parsing and two-terminal consent and
isolation in plain and ANSI modes. Both ordinary service graphs matched
their Linux and NetBSD baselines.

## Reproduce the check

Use fresh owner approval and the [previous input checks](irc-tls-netbsd.md#inputs-and-reproduction)
and [private build recipe](irc-tls-netbsd.md#build-and-run). Start a clean
NetBSD 11.0 ARM64 overlay with two CPUs, 2 GiB for compilation, one
localhost admin forward and restricted networking. Disable inherited board
startup before multiuser boot. Install only the reviewed guest tools. Use
an unprivileged build account, private directories and no real credentials.

The OpenSSL 3.5.10 source, Perl 5.44.0nb2 and GNU make 4.4.1 archives
matched the previous digests. The OpenSSL signature again verified under
the listed primary key. Recheck maintenance and provenance before reuse.
Retain the same native notices and the selected Rust license texts, including
Unicode-3.0. No third-party binaries or inputs ship with this experiment.

Use the root manifest and lock and the `faction-{core,articles,terminal,unix}`
crate directories from `0f69c4b8f3748659eeb4664f3008c4eab2ce9e96`
under `source/`. Copy the [Rust probe](../tools/irc_tls_probe/socket/lib.rs)
and its three sibling Rust modules to `tree/src/`, and the
[terminal driver](../tools/irc_tls_probe/socket/terminals.py) to the private
working directory. Use this independent `tree/Cargo.toml` outside the project.

```toml
[workspace]
[package]
name = "irc-socket-proof"
version = "0.0.0"
rust-version = "1.96"
edition = "2024"
publish = false

[dependencies]
openssl = { version = "=0.10.82", default-features = false }
openssl-sys = { version = "=0.9.118", default-features = false }
rustix = { version = "=1.1.5", default-features = false, features = ["std", "process", "termios", "event", "fs", "net"] }
faction-core = { path = "../source/crates/faction-core" }
faction-terminal = { path = "../source/crates/faction-terminal" }
```

Limit offline resolution to the [TLS source selection](irc-tls-qualification.md#reproducing-the-rust-selection)
and the frozen root lock's archives. With Rust 1.96.0 the independent lock
had SHA-256 `1c0d264d0b83d096f6d12e8194a09f7b173eca50baea4bdbd067cd141e67c1f5`.
Check licenses, prohibited filenames, archive checksums and unpacked sources
before transferring the 50 selected registry archives. Compare the host
and guest normal/build feature trees after replacing the working root.
Reject drift. No product manifest, lock, FFI or service policy changes.

Use the previous recipe's environment, default provider and fresh guest-only
CA, wrong root and `chat.test` leaf. Omit the oversized leaf. Keep the
ambient trust file pointed at the correct CA for both negative cases.
Check the headers, provider and dynamic linkage. The two private library
hashes for this build were
`d2a163ba7f6f25e5af72e6c1f95c6f3b95a008301521c2d5bd8cdf0994c80f0b`
(libssl) and
`5e627412ef01e9442ede3730d29910b1fd4eccded1ab48175c065d94dbb16e47`
(libcrypto). Build in `tree` with
`cargo --config 'profile.release.package.faction-terminal.opt-level=2' test --offline --locked --release --lib --no-run -vv`.
The first standalone build spent over eight CPU minutes optimizing the
terminal crate at level three. We stopped that compile and used the
project's release optimization level for that crate only.
Copy the reported executable to the working directory as `probe`.
Boot the same overlay at 1 GiB, restore the environment and verify hashes
before running the following commands.

```sh
ulimit -n 64
ldd ./probe
/usr/bin/time -l ./probe --test-threads=1 --nocapture
python3.13 -B terminals.py ./probe
```

The final probe SHA-256 was
`24f2853d4fd01ed7cac3ac5fe889b77993e591c8d9597172aafba6fbcefe415a`.
After the failed PTY run, only the probe was rebuilt with one job in the
same 1 GiB guest. Its library paths and the source and driver hashes were
checked again. Both VM phases stopped, the admin forward closed and the
base libraries and nine saved assets matched their input hashes. The
disposable overlay containing the test keys was removed.
