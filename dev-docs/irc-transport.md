# A Rust transport for one invited IRC channel

**Decision for [#479](https://github.com/gonz0w/faction-bbs/issues/479), December 16, 2026.**
Proceed with isolated tests of one outbound Rust client per board, connected
to the owner's private Ergo service. **Do not enable it in the board service.**
The original decision required two proofs. Each process must enforce consent without
access to the other board, and TLS must make bounded progress without delaying
local sessions. Ordinary ANSI and plain [chat](../docs/local-chat.md) stays local.

This is a source review at [d4e5a9a](https://github.com/gonz0w/faction-bbs/tree/d4e5a9ad26998bee7878046d52380a98fafdb9c3).
The limits and protocol below are proposed acceptance conditions. No new wire
test, NetBSD execution, package change or deployment took place.

## What can carry over

- The [verified IRC trial](verified-irc.md) exchanged text between two Rust
  processes on macOS loopback. Keep the private service profile and strict
  [registration checks](../crates/faction-core/tests/verified_irc/transport.rs).
  Its Python TLS process and reader thread cannot run in the
  [owner process envelope](../docs/process-confinement.md). Fork is disabled.
  Descriptor handoff and two credential workers use all three extra threads.
- The [consent API](../crates/faction-core/src/shared_chat.rs) checks real
  leases but `offer` takes both boards. `display` checks both participation
  counters and the sender's high-water mark. The [terminal prompt](../crates/faction-pages/src/shared_chat.rs)
  takes that same object. Serializing its opaque event would preserve the wrong
  trust model. Conversely, the [wire trial](../crates/faction-core/tests/verified_irc/policy.rs)
  hardcodes the remote handle `same`. Neither proves independent member consent.
- Use the existing [service poll loop](../crates/faction-service/src/main.rs)
  and Rust socket facilities. The provider's [TCP connector](../crates/faction-provider/src/tcp_connect.rs)
  illustrates nonblocking connect and checking the socket error, but its own
  wait loop and [deadline-based TLS](../crates/faction-provider/src/tls.rs)
  would occupy the board loop. The [XMPP stack](../crates/faction-xmpp/Cargo.toml)
  already uses native TLS and Tokio. Adding a second scheduler would still
  leave IRC identity, consent and framing to implement. Keep both optional
  products out of the board dependency graph.

## Candidate and evidence limits

Use a narrow Rust IRC state machine over a nonblocking
[`SslStream`](https://docs.rs/openssl/latest/openssl/ssl/struct.SslStream.html) from
rust-openssl and a maintained system OpenSSL 3.5 LTS installation. No general
IRC command passthrough, new application FFI or vendored crypto. The
[upstream changelog](https://raw.githubusercontent.com/rust-openssl/rust-openssl/master/openssl/CHANGELOG.md)
records memory-safety fixes in 0.10.82 on November 1. Use that release as the
review floor for new work. This observation does not establish exposure of
any existing feature.

| Evidence inspected | Consequence |
| --- | --- |
| [Wrapper 0.10.82](https://raw.githubusercontent.com/rust-openssl/rust-openssl/openssl-v0.10.82/openssl/Cargo.toml) and [sys 0.9.118](https://raw.githubusercontent.com/rust-openssl/rust-openssl/openssl-v0.10.82/openssl-sys/Cargo.toml) | Both declare Rust 1.80, below [Faction's 1.96](../Cargo.toml). Check the exact pair with optional features off. The wrapper is Apache-2.0 and sys is MIT. Preserve dependency notices separately from Faction's BSD license. |
| [OpenSSL support](https://openssl-library.org/policies/releasestrat/) and [license](https://openssl-library.org/source/license/) | 3.5 LTS runs through April 8, 2030 under Apache-2.0. Require maintained patches, matching headers, libraries and trusted provider configuration. Verify the actual linked library. |
| [Rust target table](https://doc.rust-lang.org/rustc/platform-support/netbsd.html) and [previous provider trial](evidence/provider-authority-netbsd/README.md) | NetBSD amd64 is tier 2 with host tools. ARM64 is tier 3. The earlier ARM64 VM used Rust 1.96 and base OpenSSL 3.5.7 for a different adapter. Neither that result nor the Ergo cross-build proves this client links or runs. |
| [Unix library discovery](https://docs.rs/openssl/latest/openssl/) | Verify the target sysroot and library selection. A host pkg-config result, unreviewed system fallback, missing supported TLS installation or required new package blocks adoption. |

The [provider lock](../crates/faction-provider/Cargo.lock) selects 0.10.81
and sys 0.9.117. With Cargo 1.96, the following read-only query and its
`x86_64-unknown-netbsd` counterpart showed the same 17 packages including
the wrapper and build dependencies.

```sh
cargo +1.96.0 tree --offline --locked --manifest-path crates/faction-provider/Cargo.toml \
  --target aarch64-unknown-netbsd -p openssl@0.10.81 -e normal,build
```

Alongside those two packages the graph includes bitflags, cfg-if, foreign-types
and foreign-types-shared, libc, openssl-macros, proc-macro2, quote, syn,
unicode-ident, cc, find-msvc-tools, shlex, pkg-config and vcpkg. The declarations
offer MIT or Apache terms with additional Unicode-3.0 terms for unicode-ident.
An offline Cargo metadata walk of these ARM64 source trees found no matches for
the [JS/TS and Node filename rules](../tools/check_rust_dependencies.py).
This covers only the existing graph. The proposed pair raises the sys version
floor. Its exact resolution, source archives, build tooling, feature union and
native inputs still need review. Reject prohibited JS/TS anywhere, unsupported
licenses, unverified build inputs or any need to relax the ordinary graph.

## Identity before text

Provisioning is outside this proposal. A future opt-in profile must bind one
fixed numeric address and port, TLS DNS name, private CA, service accounts,
reserved nicks, board labels, roles and exact channel. No DNS work in the loop
or member-supplied destination. Load trust from a root-controlled path before
polling. Read each board's separate service secret from an owner-only 0600
regular file under a protected directory. Reject unsafe ownership, links,
extra fields and excessive lengths. Keep it out of [service.toml](../docs/service-lifecycle.md),
arguments, environment, terminal frontend, board exports, diagnostics and
status screens. Clear temporary secret and encoded buffers after use. Rotation
requires a new connection and binding. An unavailable profile leaves chat local.

1. Use a fresh [TLS context](https://docs.rs/openssl/latest/openssl/ssl/struct.SslContextBuilder.html)
   with a private-only trust store, peer verification and TLS 1.3. Set SNI and
   independently verify the [configured DNS identity](https://docs.rs/openssl/latest/openssl/x509/verify/struct.X509VerifyParamRef.html),
   chain and validity. Disable early data and session reuse. No plaintext,
   STARTTLS, default root fallback or SASL before verification.
2. Require complete CAP LS 302 and ACK for [SASL](https://ircv3.net/specs/extensions/sasl-3.2),
   [account-tag](https://ircv3.net/specs/extensions/account-tag) and
   [extended-join](https://ircv3.net/specs/extensions/extended-join).
   Require PLAIN over verified TLS, answer the challenge only once and keep the encoded response
   below the [400-byte chunk boundary](https://ircv3.net/specs/extensions/sasl-3.1).
   Require 900 with the exact account, then 903, CAP END, 001 with the expected
   nick, ASCII casemapping and registration completion. Refuse downgrades.
3. Check the [invitation, modes and roster](../crates/faction-core/tests/verified_irc/journey.rs).
   Require the exact `+Cinst` mode set and only the two configured board clients
   before exchanging data. Require a single unescaped server `account` tag,
   matching nick and exact target on every protocol `PRIVMSG`, including
   controls. Reject duplicates, client tags posing as identity, nick changes,
   unexpected participants, lost capabilities and ambiguous state.

## One conversation across two processes

Keep a **local endpoint** per board. Only the trusted transport can submit a
verified peer frame. Only the local endpoint can authorize a new outbound
line or admit a received line to the terminal. Never send a Board, member
record, local ID, lease, preview, join token or permission list.

1. After both sysops authorize the pairing, Blackout offers the subscription with a fresh 128-bit challenge.
   Vault accepts that exact offer with its own fresh 128-bit challenge.
   Pair both values in owner-first order and bind them to the current socket,
   channel and accounts. Each endpoint must see its own outstanding challenge.
   Allow one local join per side for this pair. Retire it when either leaves. Never resume it after restart.
2. On each side, keep the [full preview and exact JOIN](invited-live-chat.md#terminal-consent-fixture).
   Check local board, current lease, approved member epoch, eligibility,
   ban and binding at preview and confirmation. Send a bodyless READY for the
   pair after confirmation. Both must be ready before sending text. This reveals readiness to the
   operators without sending a roster. A private local `/join` cannot do this.
3. Blackout rechecks that authority and participation at deliberate submit
   and before each write attempt. Derive `raven` from its local session.
   Send one `PRIVMSG #shared :F1 TEXT <owner> <subscriber> O 1 raven <body>`.
   The challenge fields are 32 lowercase hex digits each. Use canonical
   positive u64 sequences per direction. Refuse commands, file references,
   invalid handles, empty text, controls and invalid UTF-8.
4. Vault maps the checked `blackbbs` account to Blackout. Check both challenges,
   direction, next sequence, canonical 3–24 byte handle and text locally.
   Recheck Vault's own active join and binding on receipt and immediately
   before display, including after a plain poll. Bind the peer's first valid
   handle to this pair and refuse substitutions. Render inert
   `raven@blackout: …`. A reply uses `S`, Vault's own sequence and an origin
   derived from `vaultbbs`. There is no lookup of Blackout's outgoing counter.
5. Reject reflection, stale or duplicate input without advancing. End the
   exchange on a gap, exhaustion or uncertain ordering. A write confirms
   neither receipt nor display. Never retry an uncertain line or relay it.

Keep the [private service settings](verified-irc.md#reading-the-origin), including
mandatory authentication, no history and no multiclient sessions.
The IRC service can read, retain or misattribute traffic. Each peer sysop
can misrepresent their own members or consent. TLS authenticates the service
and the service identifies boards. There are no member signatures or
end-to-end secrecy. Remote withdrawal takes effect when observed. Already
transmitted bytes cannot be recalled.

## Hard stops for a prototype

These are ceilings to test, not measured headroom.

| Resource | Proposed limit and failure action |
| --- | --- |
| Process | One nonblocking close-on-exec socket, one channel, one participant per side. No listener, helper, resolver thread or new credential permit. Remain within the existing 64 descriptors, eight sessions, 5,000 ms admission, two credential permits and two kernel slots. Disable the link if headroom is unavailable. |
| Scheduling | Charge at most one of the existing 16 units per 10 ms poll sweep. Advance one TLS operation with at most 4 KiB of underlying I/O or process one parsed frame per turn. Bound the underlying I/O adapter too. Yield for local traffic and check pending decrypted bytes without spinning. |
| Input | One 8,703-byte CRLF frame including at most [8,191 bytes of tags](https://ircv3.net/specs/extensions/message-tags). At most 15 parameters, 32 tags, 128 capabilities and 200 registration frames. Reject overflow before allocation. |
| Live line | Reserve 128 bytes for service tags and prefix. Reject larger origins on receive. Command, envelope, UTF-8 body and CRLF must fit the remaining 384 bytes. The example prefix through the space after `raven` costs 101 bytes, leaving 281. Recompute per line and reject excess without splitting or truncation. |
| Queues | One pending write of at most 512 bytes and one checked incoming line. Expire an unpolled line after 30 s and detach. No spool, backlog or history. Preserve the service's 1,152-byte terminal input and 32,768-byte encoded output bounds. On saturation drop the exchange, never local input. |
| Rate | One text per second per direction without bursts. Refuse early local submits. After registration allow at most 16 control frames per rolling second per direction. End on inbound excess. |
| Time | Absolute monotonic limits of 5 s for TCP plus TLS, 8 s for registration, 5 s for an incomplete frame or pending write, 15 s for pairing and 120 s for consent. Probe after 30 s idle, require a matching PONG within 8 s. Partial progress does not restart deadlines. |

Follow [OpenSSL readiness](https://docs.openssl.org/3.0/man3/SSL_get_error/)
in either direction. Preserve the [same pending write](https://docs.openssl.org/3.0/man3/SSL_write/)
across retries. Close on invalidation during a partial write. Socket bounds
alone leave TLS allocations, certificate processing, CPU time and native
blocking unproved. Reject integration until measured under the service limits.

On leave, kick, ban, revoked approval or eligibility, peer withdrawal,
link failure, binding change or timeout,
invalidate first. Discard queued shared data, notify the peer if immediately
possible and close. Keep bans until explicitly lifted. No automatic reconnect. Limit explicit retries to one per 30 seconds.
Require a fresh invitation, exchange and both confirmations. Preserve the
local editor and require explicit `/local` before composing there. Plain polling
and ANSI redraw remain separate. Never forward drafts, histories, Who, mail,
files or presence. Shutdown skips reconnect and network drain, retaining the
existing five-second terminal output deadline.

The [isolated profile](../docs/experimental-isolation.md) blocks IP for both
application users and their group. Leave it unchanged and keep that profile
local-only. For the ordinary owner, [#481](https://github.com/gonz0w/faction-bbs/issues/481)
now demonstrates independent consent with synthetic inputs. The
[original TLS review](irc-tls-qualification.md) found a host library
mismatch. The [NetBSD TLS experiment](irc-tls-netbsd.md) subsequently
passed with a private OpenSSL 3.5.10 build and in-memory streams.
The [NetBSD socket experiment](irc-socket-netbsd.md) kept two approved
local chat sessions responsive on plain and ANSI terminals during a
stalled handshake with a synthetic peer. Service integration and the
[NetBSD rehearsal](https://github.com/gonz0w/faction-bbs/issues/469)
remain unproved. Deployed chat stays local.

## Independent endpoint proof

The [local endpoint](../crates/faction-core/src/shared_chat/independent.rs)
for [#481](https://github.com/gonz0w/faction-bbs/issues/481) implements the
consent and ordering rules above. The [tests](../crates/faction-core/src/shared_chat/independent/tests.rs)
supply synthetic service account, nick and channel assertions. Only the test
module constructs these peer inputs. No IRC connection verifies them here.

Each endpoint fixes its role, channel, board labels and peer account at setup.
It uses the existing local lease and moderation checks with the opposite
participant slot empty. Independent OFFER and ACCEPT challenges bind the pair.
An exact `JOIN` consumes a current local preview and permits a bodyless READY.
Both sides must be ready before text. Use `send` only for immediate
handoff of the channel and [bounded F1 payload](../crates/faction-core/src/shared_chat/frame.rs).
If the writer may need to wait, use the delayed path from the start.

### Delayed outbound text

1. Call `queue_write` with the text the member submitted to this shared
   conversation. The endpoint reserves one sequence and one rate slot,
   builds one bounded `PRIVMSG` line and returns an opaque `WriteKey`.
   Neither another queued line nor an immediate send can bypass it.
2. Call `poll_write` even when the socket is quiet. On readiness call
   `write_pending` with the same key, board and lease. Each attempt checks
   current approval, eligibility, ban, consent, pairing and binding again.
   The key identifies one operation. A stale key or a different login cannot
   advance the write or displace its sender.
3. The trusted writer gets the remaining bytes for one nonblocking attempt.
   Report only accepted plaintext bytes. A short write advances the offset.
   `WouldBlock` retains the same slice for retry. Neither restarts the
   five-second deadline. Completion means the writer accepted the line.
   It says nothing about receipt or display.
4. On authority loss, observed withdrawal, expiry or uncertain progress,
   discard the pending line and end the exchange. Close the transport
   without draining, replaying or redirecting text to local chat.
   Bytes already sent cannot be recalled.

The [endpoint tests](../crates/faction-core/src/shared_chat/independent/tests.rs)
use a deterministic writer. The [socket experiment](irc-socket-netbsd.md)
tested TLS separately. A real adapter must authenticate the service,
verify the peer account, nick, channel and membership, and bind each write
to the same connection. It must follow TLS retry requirements even when
ciphertext moves without accepting more plaintext.

### Incoming IRC lines

The [test parser](../crates/faction-core/src/shared_chat/independent/incoming.rs)
for [#498](https://github.com/gonz0w/faction-bbs/issues/498) checks one complete
synthetic line at a time. For example, Vault receives
an offer from Blackout in this form, followed by CRLF.

```text
@account=blackbbs :blackbbs!u@h PRIVMSG #shared :F1 OFFER 0123456789abcdef0123456789abcdef
```

The fixture accepts only the server's single, unescaped `account` tag and a
`nick!user@host` prefix. The nonempty user and host fields use ASCII letters,
digits, dots, underscores and hyphens. A user may have one leading ASCII
tilde before those characters, as in `nick!~user@host`. The tilde is not
allowed elsewhere. Neither the marker nor user spelling grants authority.
The original prefix remains unchanged and the marker counts toward its limit.
The tag and prefix together can use
128 bytes including both spaces. The command through CRLF can use 384 bytes
even when the prefix is short. The whole line must fit in 512 bytes.

Controls and text require the configured account, reserved nick and invited
channel. The endpoint still checks the F1 exchange, direction and local
authority. A matching local channel name grants no access. The tests pass
both boards' delayed writes through this check. On withdrawal the receiver
discards its unread line and stops any partially written reply.

The fixture assumes an authenticated service connection and a checked
two-board roster. Anyone can type the example above. The [macOS F1 trial](verified-irc.md#independent-f1-trial)
checked these lines through a private service after the grammar change.
A live adapter must
establish [service identity and membership](#identity-before-text) on the
same connection before trusting a line. The parser is confined to tests.
It opens no socket and gives members no way to supply IRC frames.

### Offline connection gate

[Issue #513](https://github.com/gonz0w/faction-bbs/issues/513) adds an
offline [connection fixture](../crates/faction-core/src/shared_chat/independent/tests/service/connection.rs)
around the independent endpoint. Each setup is one complete batch of up to
64 synthetic replies, including up to eight per roster. The fixture supplies
a transport verification result.
The original profile uses the fixed `:s` service prefix for server replies.
The [configured-origin fixture](https://github.com/gonz0w/faction-bbs/issues/520)
also selects `:ergo.test` for a connection before inspecting its replies. It
does not learn the server name from a received line. Both profiles check
registration, capabilities, accounts, reserved nicks, user and channel modes,
creation time and the exact two-client roster. The subscriber also requires an
invitation with the expected account tag. This requirement is stricter than
the earlier live fixture, which permitted a missing account tag on the invitation.
Offline cases accept a correctly addressed initial `331` no-topic reply and
well-formed server `PING` within the setup bound. Wrong origins, malformed
pings and missing roster proof still fail closed.

Only a connection with that complete setup can hand checked F1 control and
text to its local endpoint. The tests exchange text in both directions after
separate local consent. A valid-looking standalone line cannot establish
service authority. Loss of the required service state or connection retires
held input and pending output. A broken pipe also retires that
connection. A temporary `WouldBlock` leaves the pending write in place.
Replacement requires fresh setup and consent. Stale callbacks and replay do
not resume the old exchange.

Run the offline connection cases with this command.

```sh
cargo +1.96.0 test --release --offline --locked -p faction-core --lib service::connection
```

This fixture sends no credentials and opens no socket. A real adapter must still
verify the transport and service identity, authenticate credentials, maintain
the checked roster on the same live connection and schedule bounded I/O. The
member-facing board service does not yet integrate this adapter.

### Offline scheduling and loss

The [#529 scheduling fixture](../crates/faction-core/src/shared_chat/independent/tests/service/connection/gate/sweep.rs)
uses the connection gate and real local board leases with controlled readiness
events. The fixture and the service use the same
[#532 sweep budget](../crates/faction-core/src/shared_chat/sweep.rs). It
allows at most one injected remote operation within the 16-unit sweep. A
local lease submits a message on each sweep while a
shared write makes partial progress and then returns `WouldBlock`. The test
checks that retries use the remaining bytes and that local messages remain
available after loss.

The fixture injects hangup, error and invalid-descriptor events before
withdrawal. It also checks the original five-second write deadline when no
socket is ready and rechecks the lease on a quiet sweep. Loss retires held
shared input and the pending write. Old socket and write callbacks cannot use
the replacement exchange. Fresh setup and consent are required before new
text can be delivered. The idle case uses a controlled clock to model a probe
after 30 seconds and a matching response within eight seconds. It checks late
and stale responses, but does not serialize a PING or PONG.

The [#540 native scheduling experiment](../tools/irc_tls_probe/scheduled.rs)
uses the same sweep budget with an in-memory TLS pair and a local board lease.
The TLS handshake completes before the measured sweeps. A 512-byte pending
write encounters short native I/O and alternating readiness while the local
lease sends and reads messages. A sweep reserves at most one link unit and
at most 4096 underlying bytes. The test checks the original buffer address,
bytes and deadline across retries, then checks one complete delivery.
Saturation prevents a native call. Injected loss, withdrawal and deadline
expiry retire a partial write. Loss and withdrawal observed after the link
slot is used remain pending until the next sweep. A callback from that
exchange cannot advance a replacement connection.

This run used Rust 1.96.0 and OpenSSL 3.6.3 on Darwin arm64. It used the
existing locked `openssl` 0.10.81 crate and synthetic certificates. The
earlier [#489 socket experiment](../tools/irc_tls_probe/socket/tests.rs)
and the [NetBSD TLS observations](irc-tls-netbsd.md) remain separate results.
The in-memory test does not establish live readiness scheduling or a service
connection. The later [#544 loopback trial](verified-irc.md#native-tls-terminal-trial)
combined the same sweep budget with a nonblocking native TLS connection and
the configured terminal fixture. It exercised local lease progress during a
short write, withdrawal, a partial-write shutdown, the write deadline and
fresh consent after reconnect. The subsequent [#548 trial](verified-irc.md#service-poll-loop-trial)
staged the service's poll and dispatch body with the native link and a local
terminal on the same board. It found that waits paused link servicing. The
subsequent [#551 trial](verified-irc.md#scheduling-during-an-unanswered-prompt)
kept the link active during an unanswered shared prompt, including a live
probe and paired-board withdrawal while local chat continued. Controlled
clock advances exercised incomplete-frame and pending-write expiry. Neither
trial exercised the full service `run` loop, eight-session capacity,
admission or NetBSD integration.
The [#554 staged trial](verified-irc.md#member-terminal-and-lease-trial)
uses the service member's terminal and lease for both local and invited chat.
The shipping service keeps the link disabled. Member-facing integration
remains open. Reproduction details for the in-memory experiment are in its
test source.

Run the offline scheduling cases with this command.

```sh
cargo +1.96.0 test --release --offline --locked -p faction-core --lib gate::sweep
cargo +1.96.0 test --release --offline --locked -p faction-service --bin faction-service dispatch_tests
```

### Incoming text and local history

The receiver pins the first accepted handle for the pair, derives the home
from its own mapping and tracks its own next sequence. One test even drops
the sender and removes its temporary database before the receiver admits
the line. Both private channels keep their original local history. The
receiver rechecks its lease before releasing a held line. A gap, full
receive slot or lost authority ends the exchange. Local policy and bans
survive disconnect on the same endpoint. A replacement endpoint starts
without grants. On local moderation or link loss the caller must also signal
withdrawal or close the transport so the other board observes the change.

Run the endpoint and [frame cases](../crates/faction-core/src/shared_chat/frame/tests.rs)
with `cargo test --locked --release -p faction-core --lib shared_chat::`.
They exercise state in one process. Deadlines are checked on use. The
[independent endpoint terminal fixture](invited-live-chat.md#independent-endpoint-terminal-fixture)
now exercises the shared command routing with synthetic F1 input on two plain
and ANSI PTYs. It requires explicit local return. A later [loopback terminal
trial](verified-irc.md#configured-connection-and-terminal-trial) used
authenticated test connections and delivered text in both directions. Native
nonblocking TLS scheduling, idle handling and member-service integration remain
unproved.
