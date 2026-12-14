# Invited IRC on two boards

On December 13, 2026, two independently initialized Faction boards exchanged
live text through **two linked ngIRCd 29 servers** over IPv4 loopback. Each
board had its own SQLite state, sysop, approved member and local `#shared`.
The [driver](../crates/faction-core/tests/invited_chat/wire.rs) ran both
boards in one Rust test process. It could compare each received message to
the exact event in the sender's memory. Independent hosts cannot do that.

**Decision for [#100](https://github.com/gonz0w/faction-bbs/issues/100).**
Keep [local chat](../docs/local-chat.md) as the shipping default. Select a
bounded Rust client per board and one private, channel-owner IRC service as
the next prototype. Reject the tested server-link profile for deployment.
It admits IRC clients but cannot attest their sending accounts on each line.
No software, port or service is added to a Faction installation.

## What crossed the link

The [runner](../tools/check_invited_irc.py) launched two foreground daemons
with different client passwords and reciprocal server passwords. Both bound
only to loopback. Only the subscriber dialed the owner. Each had one ordinary
port and one TLS port. Both required TLS for the server link, with outgoing
certificate verification against the fixture CA. Incoming authentication
used the configured server name and password. This is **not mutual TLS**.
See [server registration][server], [TLS verification][ssl] and the
[upstream TLS guide][tls].

| Observed path | Result |
| --- | --- |
| Python 3.14.7 TLS observer → owner | Verified the owner name and certificate, negotiated TLS 1.3 and received `multi-prefix` alone from `CAP LS 302`. `LINKS` showed both servers. The observed TLS version belongs to this probe. |
| Rust client on each server | Plain loopback only with synthetic `PASS`, `NICK`, `USER`, welcome 001 and `ISON`. The owner saw the remote nick before sharing. Each server could already see network presence. |
| Invite and moderation | Owner created `#shared` and confirmed `+ins` with 324. Uninvited JOIN returned 473. INVITE and JOIN succeeded. KICK blocked immediate rejoin. Rejoining required another invitation. |
| Bidirectional `PRIVMSG` | The two boards' members both used the handle `same`. Deliveries retained distinct model origins. A duplicate frame could not be delivered twice. Revoking the recipient before delivery rejected the in-flight event. |
| Local/private separation | One private and one board-local channel had the same name as the IRC channel. Each local read contained only its own line. The wire checks rejected unexpected PRIVMSGs and used PING/PONG barriers. |
| Loss and recovery | Closing the subscriber TCP socket produced QUIT at the owner. Both boards still sent and read locally. A revoked lease stayed invalid after reapproval. A new local join began with empty history. Reconnect alone failed to rejoin IRC. Fresh consent and joins allowed fresh text without observed backfill. |

The wire format was `PRIVMSG #shared :F100 <nonce> <sequence> <body>`.
An opaque exchange nonce, direction, fixed nick, exact channel and outstanding
payload correlated a frame to a single model event. No session, board secret
or member identity was serialized in the envelope. The nonce provides **no
authentication**. Origin came from the model. The test did not render a shared
terminal, break the inter-server link, test hostile operators, establish a
persistent ban or prove absence of operator logging. Actual member sessions
remained local. Separate [PTY checks](../tools/smoke_local_chat.py) passed
simultaneous ANSI chat, plain polling, draft isolation, grants, kick,
revocation, rejoin floors and cleanup with the adapter absent.

The offline tests reject malformed frames, forged nicks, wrong destinations,
replay across exchanges, reflection, control characters including CTCP,
bad UTF-8 and oversized input. These are controlled parser and model cases.
Wire reads cap frames at 512 bytes including CRLF. Sends reserve another
128 bytes for the server prefix inside that limit. At most one event per
direction is pending. Each client has 4,096 frames, a wait allows 256 messages
in eight seconds and the manual test has a 90-second limit. The servers are
configured for eight connections, six per IP and two joins per client. These
are fixture limits, not a capacity result.

## Why an adapter

| Approach | What a sysop takes on |
| --- | --- |
| Local IRC-style chat | Existing approval, grants, bounded history and classic UI. Zero IRC dependencies and no cross-board traffic. |
| Run a maintained daemon on each board and link servers | Real clients and channel operations. Each operator must maintain compatible server versions, credentials, network-wide nick/state synchronization and split recovery. An invite-only channel does not limit the link to that channel. |
| One dedicated service and a bounded client per board | One owner administers accounts and channel ACLs. Each board authorizes its own sessions and opens only an outbound connection. The service can see content and misattribute speakers. Its outage affects shared chat only. |
| Controlled bridge between existing channels | Requires credentials and consent at both ends, two ACL and identity mappings, echo suppression and partition recovery. Relaying an existing transcript risks exporting private text and history. Reject even when names match. |

[IRCv3](https://ircv3.net/) negotiates client extensions. ngIRCd uses
[IRC 2.10 plus IRC+][protocol] for server links. [InspIRCd spanningtree](https://docs.inspircd.org/4/modules/spanningtree/)
and [UnrealIRCd links](https://www.unrealircd.org/docs/Linking_servers)
also require configured compatible peers. The linked servers form one
administrative trust network. They do not federate arbitrary independent
domains like the [XMPP home model](../docs/online-mail.md).

For a stock terminal profile, [Irssi 1.4.5][irssi] can use verified TLS,
server PASS, NICK/USER and negotiated capabilities. An admitted client can
use ordinary [IRC commands](https://modern.ircdocs.horse/) to list visible
channels, accept an invitation by joining, exchange text and part. A channel
operator can set modes, invite and kick. A client would see the test envelope
literally. Neither a client nor an operator gains a Faction login, join,
role or authenticated member label. This is a source comparison. No stock
client was run. The [ngIRCd CAP implementation][cap] agrees with the live
probe. No SASL, account-tag, msgid, echo-message, server-time or CHATHISTORY
was negotiated. Do not infer any from a daemon's IRCv3 label.

## Required boundaries for an independent client

- Both sysops authorize one exact service, owner, invited board and separate
  shared channel. The owner controls service admission, invitations, bans and
  subscription closure. The subscriber can withdraw. Either board can stop
  local participation immediately. No additional server links, anonymous
  clients, public fallback, or direct stock-client participation in this pair.
- Use verified TLS with explicit service identity and distinct revocable
  [SASL accounts](https://ircv3.net/specs/extensions/sasl-3.2) per board.
  Require [account-tag](https://ircv3.net/specs/extensions/account-tag) from
  the trusted server on each accepted message. Match the provisioned account
  to one board. Missing capabilities, unexpected senders, channel state loss,
  account changes or authentication failure must stop delivery. Never trust
  a nick, mask, body prefix or client-supplied tag as identity. Reserve distinct
  ASCII nicks, honor the negotiated CASEMAPPING and reject folded collisions
  or unsupported mappings. No fallback nick can inherit a binding.
- The [invitation contract](invited-live-chat.md) still governs both sides.
  Derive the local handle from an approved, currently joined session. A peer
  can assert handles only for its bound home. Show scope, operator visibility
  and a label such as `[IRC #shared / Blackout] raven@vault` in plain text
  as well as ANSI. Kick invalidates a join. Ban excludes that identity until
  lifted. A remote sanction never changes a local account.
- Only an explicitly submitted live line can leave. Never forward a received
  line or interpret it as a command. Keep Who, presence lists, drafts, local
  history, file links, rooms, XMPP traffic and device keys out of the adapter.
  Operators and participants can copy shared text. This path has no E2EE.
- Start with one channel, one joined speaker per board, one pending line per
  direction and one line per second per direction without bursts. Include all
  tags, prefix and envelope overhead in a conservative frame budget. Reject
  overflow before transmission. Bind the next sequence to the current exchange
  and direction, suppress echoes and duplicates, and stop on gaps, exhaustion,
  revocation, partition or uncertainty. Discard pending text, require fresh
  acceptance and joins, and never backfill or redirect drafts. These are
  proposed limits for independent clients, separate from the test observations.

## Native service and packaging costs

Reviewed [NetBSD pkgsrc at 1277cfb][pkg] on December 13, 2026. Package
revisions and defaults below are source declarations. They do not establish
target binary availability, the installed dependency closure or memory use.

| Candidate | Package and source obligations | Cost and fit |
| --- | --- | --- |
| [ngIRCd][ngpkg] | 27nb8, pkgsrc gnu-gpl-v2. [Options][ngopts] default to zlib, ident and OpenSSL. GnuTLS, PAM, iconv and TCP wrappers are alternatives or additions. | Native C, separate UID/group and rc service. [Upstream 29][release] uses GPL-2.0-or-later headers. Porting this test version requires distinfo, patch review, rebuild and requalification. |
| [ircd-hybrid][hybrid] | 8.2.47nb4, gnu-gpl-v2, libtool, Jansson and [OpenSSL by default][hyopts], optional GnuTLS or wolfSSL. | Separate service, state, configuration, logs and updates. [Upstream](https://www.ircd-hybrid.org/) profile untested. |
| [UnrealIRCd][unreal] | 6.2.7.1, gnu-gpl-v2, gmake, pkg-config, c-ares, PCRE2, Argon2, libsodium, OpenSSL, Jansson and pthread. Optional curl. | Module, cache, configuration and services maintenance. [Upstream](https://www.unrealircd.org/) already lists 6.2.8. Recheck account services and patches before selection. |
| [InspIRCd](https://docs.inspircd.org/4/installation/source/) | Upstream 4.12.1, GPLv2, C++ toolchain and selected modules. Absent from the pinned [chat index][index]. | Own the port, module and TLS build, service integration and security updates. |
| [miniircd][mini] | 2.0nb4, gnu-gpl-v2, Python interpreter. | [No server linking, operators or required modes](https://github.com/jrosdahl/miniircd/blob/v2.0/README.md). |
| [Irssi][irpkg] | 1.4.5nb8, gnu-gpl-v2, GLib2, curses/terminfo, OpenSSL, Meson and pkg-config. [Defaults][iropts] include Perl, OTR and truecolor. | External reference client only. Even with scripting disabled, [build helpers](https://github.com/irssi/irssi/blob/1.4.5/meson.build) use Perl. |

At the same pin the direct library declarations include zlib 1.3.1 (zlib),
libident 0.32 (license undeclared in its manifest), OpenSSL 3.6.5 (pkgsrc
`openssl` label), c-ares 1.34.9 and Jansson 2.15.1 (MIT), PCRE2 10.49
(modified BSD), Argon2 20190702 (CC0 or Apache-2.0) and libsodium 1.0.22
(ISC). Base libraries may satisfy build dependencies. Before redistributing
any helper, resolve the actual target graph and licenses, audit build scripts,
retain notices, supply corresponding source as required, track upstream fixes
and retest upgrades. No daemon is linked into or bundled with the BSD-licensed
BBS. Run any adopted service under its own unprivileged UID with separate
keys, limits, logs and lifecycle, without board database or mail access.

## Reproducing the bounded observation

The [release asset][release] `ngircd-29.tar.gz` was 577,674 bytes, SHA-256
`f953fcb1278fb49550a846c0514fba2e2c183a57a2202e8fb00c4f4801dfb7c7`.
The inspected native distribution had no JavaScript/TypeScript sources or
Node manifests. The [native release build][install] used C, configure, make
and OpenSSL. Upstream CI was outside this path. No new Cargo dependencies,
JS tooling, custom cryptography or host installation were required.

On arm64 Darwin 27.3.0 the kqueue build used OpenSSL 3.6.3, libssl,
libcrypto and libSystem. The executable was 293,896 bytes, SHA-256
`b251538f7571f239a82a98ff3d59457221d40c3ce00b29a36f0a1147291b62d7`.
One linked, pre-traffic RSS sample was 7,264 KiB for the owner and 7,104 KiB
for the subscriber. These include shared pages and exclude the Rust test and
observer. No peak, NetBSD, SBC or member capacity measurement is implied.

In the verified unpacked source with OpenSSL 3 headers and libraries on the
build paths, run the following without installing.

```sh
./configure --prefix="$PWD/uninstalled" --with-openssl --without-syslog --without-zlib --disable-ipv6
make -j2
```

From the Faction root, use the exact executable Cargo reports. The final
command is manual. Use only trusted binaries on an isolated host with
loopback, Python 3, OpenSSL CLI, lsof and ps. The CLI used for disposable
certificates was OpenSSL 4.1.0. ngIRCd 29 [checks a numeric Host as a DNS
name][ssl], so these one-day test certificates carry both loopback SAN forms.
Do not reuse the keys or this profile for deployment.

```sh
python3 -B -m unittest discover -s tools -p test_check_invited_irc.py
cargo +1.96.0 test --locked --offline --release -p faction-core --test invited_chat --test chat
cargo +1.96.0 test --locked --offline --release -p faction-core --test invited_chat --no-run
python3 -B tools/check_invited_irc.py --daemon "$DAEMON" --test-binary "$INVITED_CHAT_TEST"
```

The runner expects `DAEMON` to identify the built `src/ngircd/ngircd` and
`INVITED_CHAT_TEST` the Rust test executable. It verifies loopback listeners,
requires one passing ignored test, reaps both daemons and checks port closure.
The temporary configuration and credentials are deleted on exit. Normal
Cargo tests exercise the model and parser without starting services.

[release]: https://github.com/ngircd/ngircd/releases/tag/rel-29
[pkg]: https://github.com/NetBSD/pkgsrc/commit/1277cfbb691db24eb6a8a79a8c8e611f0be401b0
[irssi]: https://github.com/irssi/irssi/blob/1.4.5/src/irc/core/irc-cap.c
[server]: https://github.com/ngircd/ngircd/blob/2f76da91cf5b6518444968276b5b88b9c4e4bc8d/src/ngircd/irc-server.c
[ssl]: https://github.com/ngircd/ngircd/blob/2f76da91cf5b6518444968276b5b88b9c4e4bc8d/src/ngircd/conn-ssl.c
[tls]: https://github.com/ngircd/ngircd/blob/2f76da91cf5b6518444968276b5b88b9c4e4bc8d/doc/SSL.md
[protocol]: https://github.com/ngircd/ngircd/blob/2f76da91cf5b6518444968276b5b88b9c4e4bc8d/doc/Protocol.txt
[cap]: https://github.com/ngircd/ngircd/blob/2f76da91cf5b6518444968276b5b88b9c4e4bc8d/src/ngircd/irc-cap.c
[install]: https://github.com/ngircd/ngircd/blob/2f76da91cf5b6518444968276b5b88b9c4e4bc8d/INSTALL.md
[ngpkg]: https://github.com/NetBSD/pkgsrc/blob/1277cfbb691db24eb6a8a79a8c8e611f0be401b0/chat/ngircd/Makefile
[ngopts]: https://github.com/NetBSD/pkgsrc/blob/1277cfbb691db24eb6a8a79a8c8e611f0be401b0/chat/ngircd/options.mk
[hybrid]: https://github.com/NetBSD/pkgsrc/blob/1277cfbb691db24eb6a8a79a8c8e611f0be401b0/chat/ircd-hybrid/Makefile
[hyopts]: https://github.com/NetBSD/pkgsrc/blob/1277cfbb691db24eb6a8a79a8c8e611f0be401b0/chat/ircd-hybrid/options.mk
[unreal]: https://github.com/NetBSD/pkgsrc/blob/1277cfbb691db24eb6a8a79a8c8e611f0be401b0/chat/unrealircd/Makefile
[mini]: https://github.com/NetBSD/pkgsrc/blob/1277cfbb691db24eb6a8a79a8c8e611f0be401b0/chat/miniircd/Makefile
[irpkg]: https://github.com/NetBSD/pkgsrc/blob/1277cfbb691db24eb6a8a79a8c8e611f0be401b0/chat/irssi/Makefile
[iropts]: https://github.com/NetBSD/pkgsrc/blob/1277cfbb691db24eb6a8a79a8c8e611f0be401b0/chat/irssi/options.mk
[index]: https://github.com/NetBSD/pkgsrc/blob/1277cfbb691db24eb6a8a79a8c8e611f0be401b0/chat/Makefile
