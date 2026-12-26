# Verified IRC between two board processes

On December 16, 2026, two separate Rust processes exchanged live text in both
directions through one private, owner-operated Ergo service on macOS ARM64
loopback. This answers [#471](https://github.com/gonz0w/faction-bbs/issues/471).
Unlike the [two-server experiment](invited-irc.md), neither receiver consulted
a sender's pending event or database. The [local chat product](../docs/local-chat.md)
has no new command, connection, package requirement or listener. The subsequent
[IRC transport qualification](irc-transport.md) considers one outbound Rust client
per board for isolated tests. Adoption depends on proving independent consent
checks and bounded TLS operations in the board process.

## Reading the origin

Both members chose `same`. Each board approved only its own member. The fixture
checked the complete plain text that each receiver would display.

```text
[IRC #shared] same@blackout: live owner
[IRC #shared] same@vault: live subscriber
```

The service authenticates **boards**. The sender derives the handle from its
approved local session. The receiver assigns the home from a fixed service
account mapping. The IRC operator can see, record or misattribute messages,
and each board vouches for its own member. TLS protects the connection to the
service. Members have no end-to-end confidentiality or signatures here.
Neither nickname nor channel status confers any Faction role.

The [runner](../tools/check_verified_irc.py) generates a temporary certificate,
two independent account passwords and an additional random server password.
The latter gates account creation during a separate setup run. The runner
stops that instance and starts the same database with SASL required even on
loopback. Registration, PASS login, multiclient, always-on, history, relay,
operators, web gateways and the HTTP API are disabled. The single TCP listener
is checked before use. The TLS helper for each board trusts only the generated
certificate, verifies `ergo.test` and requires TLS 1.2 or higher.

The [Rust client](../crates/faction-core/tests/verified_irc/transport.rs)
requires [SASL](https://ircv3.net/specs/extensions/sasl-3.2),
[account-tag](https://ircv3.net/specs/extensions/account-tag) and
[extended-join](https://ircv3.net/specs/extensions/extended-join). It sends
PLAIN only after TLS verification. Ergo can use placeholders for the
pre-registration target and mask in 900. The account must still match exactly,
903 must confirm success and 001 must assign the exact nick. The profile
requires ASCII case mapping. Strict reservation and exact comparisons reject
aliases. Ergo's force-nick-equals-account switch requires multiclient, so this
fixture leaves both off. See the [configuration checks][config].

## What was exercised

- The [journey](../crates/faction-core/tests/verified_irc/journey.rs) uses two
  private temporary Board databases. Six empty-file barriers coordinate phases
  only. Both processes run under the same test user. This demonstrates separate
  state and data flow. OS sandboxing and separate machines remain untested.
- An incorrect TLS hostname and one incorrect synthetic SASL proof failed.
  Blackout (`blackbbs`) created the secret, invite-only channel with external
  messages disabled. Vault (`vaultbbs`) could not join before invitation.
  The clients checked exact rosters and authenticated JOINs.
- Only authenticated `PRIVMSG #shared` carries an OFFER, matching ACCEPT or
  live line. Each deliberate exchange starts with a new 128-bit random value.
  A line contains `F471 <generation> <direction> <sequence> <handle> <text>`.
  Origin requires an exact server account tag **and** corresponding nick.
  The [policy](../crates/faction-core/tests/verified_irc/policy.rs) checks
  fresh consent, current local approval, the next sequence and one live line
  per second per direction within an exchange. A gap stops that exchange.
  The cap is 32 generations per node and 512 bytes per live frame including
  CRLF and a 128-byte allowance for service tags and prefix.
- Blackout verified the ban list, kicked Vault and observed a denied rejoin
  while the channel was still invite-only. Removing the ban, inviting again
  and accepting a new generation allowed new text. The test does not attribute
  the denial solely to the ban. Dropping Vault's socket produced QUIT.
  Both boards kept working locally. Reconnection alone left the roster at
  one. Fresh invitation and consent restored live traffic. PART, withdrawal
  and local revocation ended access. There is no spool or backfill path.
- Each board repeatedly sent and read unique markers in its own private
  `#private` and local `#shared` (private on Blackout). Local rows contained
  only local markers. The TLS helper restricts outbound chat to the exact
  synthetic exchange format and bodies. No local transcript, Who data, file
  or mail service, drafts or member keys enter this exchange. Independent
  offline cases cover forged accounts, case collisions, unknown participants,
  replay, reflection, gaps, control characters, file links and rate limits.
- The runner caps board execution at 90 seconds. Both test processes exited,
  the listener closed and temporary state was removed. The separate
  [chat PTYs](../tools/smoke_local_chat.py) passed ANSI and plain local
  operation including private grants, drafts, revocation and cleanup.

## Fixture qualification and reproduction

Use [Ergo v2.19.1][release] at commit
`63c743a70644f0f19109508ade8580bf37f7d23d`. The observed source archive
SHA-256 was `b1514aad4f59e45860881a47b3becf828c49bd5954463d1a6e13390faa5b8350`.
The runner pins the upstream [default configuration][default] separately.
Ergo is [MIT licensed][license]. The two selected builds used 25 vendored
modules in addition to Ergo. The license and notice inspection included MIT,
BSD, ISC, Apache-2.0 and the libyaml notice. No daemon or vendor code is
distributed here. The inspected source archive contained no JavaScript,
TypeScript or Node manifests. Upstream [supports the latest stable
release][security]. Requalify before any deployment or version change.

From the reviewed source tree, use a private build directory and a local
Go toolchain. The [module][mod] requires Go 1.26. Go 1.27.0 built both targets
offline with the same vendored source. The NetBSD ARM64 result is a
**cross-build only**. No NetBSD guest, SBC, real deployment or capacity test
was used.

```sh
export CGO_ENABLED=0 GOTOOLCHAIN=local GOPROXY=off GOSUMDB=off
for os in darwin netbsd; do
  GOOS="$os" GOARCH=arm64 go build -mod=vendor -tags '' -p 2 -trimpath \
    -buildvcs=false -ldflags '-X main.version=v2.19.1' -o "$BUILD/ergo-$os" .
done
```

From Faction, use a private temporary directory, Python 3, OpenSSL with
`req -addext` and `lsof`. Set `ERGO_SOURCE` to the reviewed source directory,
`BUILD` to the build directory and `TEST_BINARY` to the absolute executable
reported by the no-run command. Ordinary tests never start IRC. Only the last
command runs the isolated macOS fixture.

```sh
python3 -B -m unittest discover -s tools -p test_check_verified_irc.py
cargo +1.96.0 test --locked --offline --release -p faction-core --test verified_irc
cargo +1.96.0 test --locked --offline --release -p faction-core --test verified_irc --no-run
python3 -B tools/check_verified_irc.py --daemon "$BUILD/ergo-darwin" \
  --config "$ERGO_SOURCE/default.yaml" --test-binary "$TEST_BINARY"
```

[release]: https://github.com/ergochat/ergo/releases/tag/v2.19.1
[security]: https://github.com/ergochat/ergo/blob/v2.19.1/SECURITY.md
[license]: https://github.com/ergochat/ergo/blob/v2.19.1/LICENSE
[mod]: https://github.com/ergochat/ergo/blob/v2.19.1/go.mod
[default]: https://github.com/ergochat/ergo/blob/v2.19.1/default.yaml
[config]: https://github.com/ergochat/ergo/blob/v2.19.1/irc/config.go

## Independent F1 trial

The separate [#500 trial](https://github.com/gonz0w/faction-bbs/issues/500)
tested the independent F1 consent endpoint against the private Ergo service.
The F471 exchange described above remains a separate observation and does not
establish F1 interoperability.

The opt-in macOS ARM64 trial at revision
`346d0ae201cf6f5dd32bdfe32198d50c2b4ab26b` used Rust 1.96.0, Python
3.14.7 and the retained Ergo daemon. Incorrect TLS hostname and synthetic SASL
proof were rejected. Both board processes reached barrier 3 after registration,
channel mode and exact roster checks. Phase 4 then failed with the
`service.rs:69` tilde-prefix diagnostic. The second diagnostic may reflect
peer departure. Ergo can emit `nick!~user@host`, which the original
receiver rejected. The pinned Ergo
[SetNames implementation](https://github.com/ergochat/ergo/blob/63c743a70644f0f19109508ade8580bf37f7d23d/irc/client.go#L1048-L1067)
prepends the tilde for users without Ident.

That trial was a **no-go** for its original F1 fixture. Live acceptance, READY,
TEXT and withdrawal were not demonstrated. The trial did not rewrite the
server prefix or relax the trust check. The failure path stopped and checked
the listener, reaped the children and removed temporary state. A separate
process lookup found no matching child or daemon. The extracted public default
configuration remained in the dedicated trial parent.

The [offline comparison](../crates/faction-core/src/shared_chat/independent/tests/service.rs)
varies only the leading tilde. The transport parser accepts both synthetic
lines with the same account and nickname. At `d758bc4`, only the unprefixed
example passed the F1 check. Both now pass with the same verified origin. This comparison follows the original 190 lines of the trial
driver (SHA-256 `6c2ecd7a0c1d3c5d4329a3bc9bbceff8c8d3cefb3f9d1c9ab2b23f6e21387f16`).
The [issue record](https://github.com/gonz0w/faction-bbs/issues/500#issuecomment-7933363478)
identifies the executed binary and runner.

Offline fixture checks passed for synthetic authority, denied egress, delay and
replay. Plain and ANSI local chat PTYs covered draft isolation, private grants
and cleanup. These checks do not establish real-service F1 interoperability.
The service integration and authenticated IRC account boundary remain open.

After the username grammar change, the [#504 trial](https://github.com/gonz0w/faction-bbs/issues/504#issuecomment-7934277751)
passed on macOS ARM64 at `f002e40147d914ab33d77a3f5b209ff174a28adc`
using the retained #471 daemon and configuration. The board processes checked
the original server lines from the unchanged runner. Wrong TLS name and synthetic SASL proof were rejected.
Both independent boards passed all six checkpoints, including exact roster and
modes, OFFER and ACCEPT, explicit JOIN consent, both READY frames, a
`WouldBlock` followed by delayed TEXT in each direction, replay refusal and
withdrawal. The checked origins were `raven@blackout` and `raven@vault`.
No private history or draft fallback occurred.

The listener closed, children were reaped and temporary state was removed.
Independent lookup found no matching child or daemon. Only the extracted
public `default.yaml` remained in the dedicated trial parent. This result
does not establish product service integration or NetBSD execution.

To reproduce the opt-in F1 fixture, use the qualified daemon, configuration and
private build inputs described above. Set `TEST_BINARY` to the absolute core
unit-test executable reported by Cargo. The Python command starts a disposable
loopback service and two board processes with synthetic credentials.

```sh
cargo +1.96.0 test --offline --release --locked -p faction-core --lib --no-run
python3 -B tools/check_verified_irc.py --f1 --daemon "$BUILD/ergo-darwin" \
  --config "$ERGO_SOURCE/default.yaml" --test-binary "$TEST_BINARY"
```

## Live setup against the connection gate

The authorized [#517 trial](https://github.com/gonz0w/faction-bbs/issues/517#issuecomment-7961324406)
compared unmodified private Ergo setup events with the offline #513 connection
gate on macOS ARM64 loopback. It used the retained #471 daemon and pinned
configuration with two disposable board processes and fresh synthetic
credentials. Wrong TLS name and invalid SASL proof were refused. Both processes
completed the original registration, invitation, mode and roster checks. The
subscriber's invitation carried the expected account tag.

The unchanged #513 gate refused both setup batches with `unexpected server
origin`. The actual welcome used the configured server prefix, while that
synthetic gate requires `:s`. The trial did not rewrite the service events or
bypass the check. Both endpoints retired before member handoff. This is a
**no-go** for that gate against this live setup. It establishes no live member
text, withdrawal or reconnect result for the gate, and does not change the
separate #504 observation above. The configured-origin fixture below addresses
the observed prefix difference offline.

The runner checked local private histories, closed the listener, reaped both
board processes and removed temporary state. An independent process lookup
found no matching daemon, board or helper. The trial parent was empty. The
[issue record](https://github.com/gonz0w/faction-bbs/issues/517#issuecomment-7961324406)
records the runner, daemon and test executable digests and offline checks.

With separate authorization for a fresh isolated trial, the same qualified
daemon, configuration and release core unit-test executable can be selected
as above. This command runs the setup comparison, not the F1 text journey.

```sh
cargo +1.96.0 test --offline --release --locked -p faction-core --lib --no-run
python3 -B tools/check_verified_irc.py --setup --daemon "$BUILD/ergo-darwin" \
  --config "$ERGO_SOURCE/default.yaml" --test-binary "$TEST_BINARY"
```

## Configured origin in the offline connection fixture

The [#520 connection fixture](irc-transport.md#offline-connection-gate)
selects an exact server origin independently for each connection before
reading setup replies. It retains the original synthetic `:s` profile and
adds the pinned private fixture's `:ergo.test` profile. The setup inputs are
synthetic. A received line cannot select or change its own trusted origin.

The fixture covers setup for both board roles, account-tagged invitation and
the connection-bound handoff. Missing or wrong invitation accounts and
unconfigured server prefixes must fail closed. Loss of identity or withdrawal
retires pending shared input and output. See the fixture and its tests for the
complete checks.

The offline fixture opens no socket and does not integrate a board service.
At #520, the live test client recorded each message before filtering it.
Its initial roster check permitted a `331` no-topic reply and the client
could handle a `PING` during setup. The offline gate expected roster replies
without those extra events. The #517 result did not establish whether either
event occurred. The later cases below cover these forms without changing that
historical observation.

## Configured connection and terminal trial

The separately authorized [#524 trial](https://github.com/gonz0w/faction-bbs/issues/524#issuecomment-8004420651)
ran the pinned private Ergo fixture on macOS ARM64 loopback at source revision
`b1de541`. Both board processes accepted their unmodified setup through the
configured connection gate. The runner rejected a wrong TLS hostname and
invalid synthetic SASL proof. It then drove two real 40-by-18 terminals in
plain mode and repeated the trial in ANSI mode. Each mode completed two rounds
with explicit local `JOIN`, peer readiness and qualified text in both
directions. Each round checked the local private history and a pending write
after withdrawal. The clients disconnected after withdrawal, then completed
fresh setup and consent before the next round. A stale write from the first
round was rejected after reconnection.

The delayed-write case injected a `WouldBlock` result before the fixture sent
the real line. It does not measure native nonblocking TLS scheduling. Offline
cases also exercise initial `331` and `PING` replies, wrong origins, malformed
pings, missing roster proof and the setup bound. They do not show that `331`
or `PING` appeared during the earlier #517 trial.

The runner closed the loopback listener, reaped the board and service
processes, and removed temporary state in both modes. A separate process lookup
found no matching daemon, board or helper, and the trial parent was empty.
The [issue record](https://github.com/gonz0w/faction-bbs/issues/524#issuecomment-8004420651)
gives the environment, checks and executable digests. This test does not
establish a sudden link failure, NetBSD integration or a production service.
The [NetBSD rehearsal](https://github.com/gonz0w/faction-bbs/issues/469)
remains separate work.

With separate authorization for a fresh isolated trial, use the qualified
daemon and configuration above and the release core unit-test executable.
The final commands start disposable board processes and a loopback service.

```sh
cargo +1.96.0 test --offline --release --locked -p faction-core --lib --no-run
python3 -B tools/check_verified_irc.py --terminal plain --daemon "$BUILD/ergo-darwin" \
  --config "$ERGO_SOURCE/default.yaml" --test-binary "$TEST_BINARY"
python3 -B tools/check_verified_irc.py --terminal ansi --daemon "$BUILD/ergo-darwin" \
  --config "$ERGO_SOURCE/default.yaml" --test-binary "$TEST_BINARY"
```

## Native TLS terminal trial

The authorized [#544 trial](https://github.com/gonz0w/faction-bbs/issues/544)
ran the same configured terminal journey with a native Rust TLS socket on
macOS ARM64 loopback. The retained Ergo 2.19.1 daemon and pinned configuration
served two disposable board processes. Both plain and ANSI terminals passed
two rounds of explicit consent and qualified text in each direction. A wrong
TLS hostname and an invalid synthetic SASL proof were rejected. The native
link used the shared service sweep with one link operation and a maximum of
4096 underlying bytes per turn. A separate local board lease in each process
sent and read local text during a forced short native write.

The plain run also exercised a partial write followed by socket shutdown and
the original five-second write deadline. A separate control injected coalesced
`PING` and `NOTICE` lines after decryption on a live socket. The client sent
`PONG` and preserved the following frame. The existing terminal journey checked
withdrawal, fresh setup and consent, and a stale writer after reconnect. Both
listeners closed, the board and service processes were reaped, and temporary
credentials and board state were removed. These are test fixtures. Member-facing
service integration and the [NetBSD rehearsal](https://github.com/gonz0w/faction-bbs/issues/469)
remain open.

The host test used Rust 1.96.0, the locked `openssl` 0.10.81 crate and the
host OpenSSL 3.6.3 libraries. The certificate CLI used OpenSSL 4.1.0. To
prepare the disposable native test executable, set `CARGO_TARGET_DIR` to a
fresh private directory and `OPENSSL_DIR` to the selected host OpenSSL prefix.
Build the existing locked crates and run the staging script from the repository
root.

```sh
cargo +1.96.0 build --offline --locked --release -p faction-core -p faction-terminal
cargo +1.96.0 build --offline --locked --release --manifest-path crates/faction-provider/Cargo.toml -p openssl
python3 -B tools/irc_tls_probe/loopback/build.py
```

The script prints the path of the staged launcher. With authorization for an
isolated loopback service, pass that path as `--test-binary` to the two
`check_verified_irc.py --terminal` commands above. Use the qualified daemon
and pinned configuration described earlier. The runner creates fresh synthetic
credentials and removes them after each run.

## Service poll-loop trial

The authorized [#548 trial](https://github.com/gonz0w/faction-bbs/issues/548)
used the retained Ergo 2.19.1 fixture with synthetic accounts on macOS ARM64
loopback. Plain and ANSI modes each passed two consented rounds in both
directions. Each board process also served a local chat terminal on the same
board database while its native shared-link write was deliberately stalled.
The local and shared terminal transcripts were checked for unintended relay.

The [staging builder](../tools/irc_tls_probe/owner/build.py) copies the current
service sources and extracts the actual poll and owner dispatch body into a
test wrapper. The wrapper adds the link and the separate shared prompt to that
poll set. The existing configured gate checks TLS authentication, account,
channel, roster and consent. The native adapter yields to the owner between
operations, charges at most one link unit per sweep and checks at most 4096
underlying I/O bytes per native turn. The wrapper retains the service's 10 ms
poll wait and existing shared sweep budget. Each board child had a 64-descriptor
limit. The local `Client` is pre-authenticated and the shared prompt uses a
second board handle. Neither represents a complete service startup.

The test injected coalesced `PING` and `NOTICE` after decryption, checked the
following frame after `PONG`, and forced partial native writes. It withdrew one
writer and shut down the other link between attempts. Both refused a stale
writer after replacement and required fresh consent. In ANSI mode the harness
drains each local terminal's final cursor and attribute reset before waiting
for the child. The controller reported the listener closed, processes reaped
and temporary state removed. Earlier ANSI attempts timed out at child exit and
are recorded in the issue. The corrected run retains the same timeout.

In this trial, the script paused native reads and timer checks while waiting
for shared terminal input or a phase barrier. The service still dispatched local
input during these waits with an open link. A slow participant could delay
detection of peer loss. At that point, full service scheduling remained a
no-go until the link could monitor loss and enforce deadlines independently
of those waits. The original fixture is preserved at
[`8d9f2c2`](https://github.com/gonz0w/faction-bbs/tree/8d9f2c24bc7865eac43c3ef5061f9a56076a2595/tools/irc_tls_probe/owner).
This trial exercises the extracted dispatch body. It does not qualify
the full owner `run` loop, eight concurrent sessions, admission,
credential helpers, idle operation or resource headroom. It does not establish
NetBSD behavior or authorize shipping integration. The product remains local
by default. The [NetBSD rehearsal](https://github.com/gonz0w/faction-bbs/issues/469)
and member-facing integration remain open.

To reproduce, first obtain authorization for a fresh isolated loopback trial.
Set `CARGO_TARGET_DIR` to a fresh private directory containing an `OWNED` file,
and set `OPENSSL_DIR` to the selected host OpenSSL prefix. From the repository
root, build the existing locked dependencies and stage the test. The final
line printed by the staging script is the board executable path.

```sh
cargo +1.96.0 build --offline --locked --release -p faction-core -p faction-terminal
cargo +1.96.0 build --offline --locked --release --manifest-path crates/faction-provider/Cargo.toml -p openssl
python3 -B tools/irc_tls_probe/owner/build.py
```

Set `TEST_BINARY` to that path, and use the qualified daemon and configuration
described above. Each command starts a disposable loopback service and board
processes with synthetic credentials.

```sh
python3 -B tools/irc_tls_probe/owner/run.py --terminal plain --daemon "$BUILD/ergo-darwin" \
  --config "$ERGO_SOURCE/default.yaml" --test-binary "$TEST_BINARY"
python3 -B tools/irc_tls_probe/owner/run.py --terminal ansi --daemon "$BUILD/ergo-darwin" \
  --config "$ERGO_SOURCE/default.yaml" --test-binary "$TEST_BINARY"
```

The commands above build the #551 trial described below. To reproduce the
#548 observation itself, use the preserved source revision.

## Scheduling during an unanswered prompt

The authorized [#551 trial](https://github.com/gonz0w/faction-bbs/issues/551)
continued the staged service poll-loop experiment on macOS ARM64. It kept one
subscriber's shared prompt unanswered while the same board's local terminal
sent and displayed a separate local line. The shared link sent an idle probe,
checked the matching PONG and then observed withdrawal by the paired board.
The configured gate checked the withdrawal before retiring the exchange.
The delayed prompt did not need another keystroke for that retirement.

Both plain and ANSI modes passed two consented rounds in each direction. The
controller checked the local and shared terminals for unintended relay. Each
board child used a 64-descriptor limit. The controller reported the listener
closed, child processes reaped and temporary state removed after each run.
An initial plain run reached the slow prompt but did not confirm the PONG.
An offline case reproduced rejection of a valid PONG whose final parameter
omitted the optional colon. The corrected check accepts either spelling while
checking the exact service origin and probe token. The later plain and ANSI
runs passed.

The [controlled tests](../tools/irc_tls_probe/owner/waits.rs) first exposed
the paused deadline and unread socket at an unanswered prompt. The updated
dispatch checks the link on those waits. The live fixture also injected an
incomplete frame and a pending native write, advanced the fixture clock to
their five-second deadlines and checked that each link stopped. The clock
advance also made the live idle probe due. These are controlled time events,
not a measurement of a full 30-second idle interval. The test driver has a
35-second wall-clock bound for each scripted round.

This remains a test-only extraction of the service poll and dispatch body.
The local client is pre-authenticated and the shared prompt uses a second
handle to the same board database. Full service startup, admission, helper
contention, eight-session capacity, host headroom and NetBSD behavior remain
unqualified. The product keeps invited IRC disabled by default. A production
integration and the [NetBSD rehearsal](https://github.com/gonz0w/faction-bbs/issues/469)
need their own checks.

## Member terminal and lease trial

The [#554 staging builder](../tools/irc_tls_probe/owner/member_build.py)
copies the service and core sources into a private target. It builds a
test-only gate into the same core dependency used by the staged service
`Client`. Shared actions borrow that client's board and chat lease. The
[terminal adapter](../tools/irc_tls_probe/owner/member_local.rs) routes local
and shared input through the same client and terminal. The trial checks
whether another local client progresses while the shared prompt waits. The
configured connection gate checks the peer transcript before shared activity.
Each board starts with two pre-authenticated clients.

In plain and ANSI modes, two consented rounds passed on macOS ARM64. The
member sent local text before joining and after deliberately returning to
local chat. The fixture checked the same lease on each sweep, kept a second local client
moving during a stalled shared write, and reported an early poll before the
shared line arrived. Forced native connection loss while a write was pending
retired the shared gate. The fixture rejected the stale continuation, returned
the same member to local chat and used fresh consent in the next round. An
unanswered prompt stayed responsive to the peer's withdrawal and a PONG. The
controller reported closed listeners, reaped children and removed temporary
state. Four offline member cases and a controlled quiet revocation and
transport-cancellation case also passed.

This is a staged service poll and dispatch experiment. It does not qualify
full service startup, normal admission, helper contention, eight-session
capacity or host headroom. The staging retains 10 ms polling. After local
dispatch, the link can use at most one of the 16 sweep units if capacity
remains. Normal eight-session and 5000 ms admission
defaults remain unchanged. The fixture applies a 64-descriptor limit to each
board child and uses the existing native TLS and queue bounds. NetBSD
execution and shipping integration remain separate.

To prepare the test, set `CARGO_TARGET_DIR` to a fresh private directory with
an `OWNED` file and `OPENSSL_DIR` to the selected OpenSSL prefix. Use the
qualified Ergo daemon and configuration described above. The builder prints
the staged member-board executable and source directory after its offline
checks. Set `TEST_BINARY` to the member-board path. Each final command starts
an isolated loopback service and needs authorization for that trial.

```sh
umask 077
mkdir -p "$CARGO_TARGET_DIR"
printf '554\n' > "$CARGO_TARGET_DIR/OWNED"
cargo +1.96.0 build --offline --locked --release --manifest-path crates/faction-provider/Cargo.toml -p openssl
python3 -B tools/irc_tls_probe/owner/member_build.py
```

Set `TEST_BINARY` to the printed member-board path, then run each mode.

```sh
python3 -B tools/irc_tls_probe/owner/member_run.py --terminal plain --daemon "$BUILD/ergo-darwin" \
  --config "$ERGO_SOURCE/default.yaml" --test-binary "$TEST_BINARY"
python3 -B tools/irc_tls_probe/owner/member_run.py --terminal ansi --daemon "$BUILD/ergo-darwin" \
  --config "$ERGO_SOURCE/default.yaml" --test-binary "$TEST_BINARY"
```

The staged source and build products remain in the owned target. Review them
under the project's artifact-retention rules after the trial.

## Admission preflight for a full service trial

The [#562 preflight](https://github.com/gonz0w/faction-bbs/issues/562) checked
whether the single-user macOS fixture could exercise the unchanged admission
path after the pre-authenticated #554 trial. With a private same-owner Unix
listener, real slave PTYs on stdin and stdout, and a synthetic SSH connection
environment, the unchanged `faction-ssh` frontend exited with status 1 in
both plain and xterm modes. No connection was queued, no PTY output appeared,
and terminal attributes stayed unchanged. The unchanged service
`--check-config` accepted the canonical socket path and rejected a private
socket path. Neither check created a socket, PID file or board state. The
command returns before service startup checks the owner and terminal UIDs
or binds the socket. The
fixture closed its descriptors, reaped both processes and removed its
temporary directory. A first sandboxed attempt was denied at Unix bind before
the frontend ran.

The [frontend](../crates/faction-access/src/frontend.rs) rejects an owner UID
that equals its own effective UID before connecting. The
[service configuration](../crates/faction-service/src/config.rs) fixes the
terminal socket path, and [service startup](../crates/faction-service/src/main.rs)
requires a terminal UID distinct from the non-root owner. During handoff, the
service checks the kernel-observed peer UID and the
[received terminal descriptor](../crates/faction-access/src/lib.rs) must be a
TTY owned by that UID. These are source requirements. The failed frontend
trial did not reach the service handoff or exercise those later checks.

The #554 fixture instead created already authenticated clients and leases in
the staged owner. A later full admission trial needs an authorized executor
with distinct owner and terminal identities, a protected
`/var/run/faction/terminal.sock` location and appropriately owned TTYs, while
preserving the existing checks. [#560](https://github.com/gonz0w/faction-bbs/issues/560)
retains the live startup, admission, shared exchange, held-work retirement and
shutdown outcome. This preflight does not establish runtime admission or
NetBSD behavior.
