# Invited discussion rooms over NNTP

**Decision for [#101](https://github.com/gonz0w/faction-bbs/issues/101), December 13, 2026.**
Continue with read-only pulls between explicitly paired boards. Keep each
board authoritative for its own posts. A reply is a new local publication
that the other board pulls. Neither side needs write access to its peer.
The shipping [room reader](../docs/room-reading.md) stays local.

Confidence is **moderate** for this design and high for the narrow exchange
below. Faction has no deployed news service or member peering interface.
Dropping the experiment costs no schema change. Once real posts replicate,
turning off a subscription cannot recall copies. That is the expensive
decision. Require sysop and author consent before crossing that boundary.

## Alpha.3 retention decision

The [owner's session-only policy](decisions/0083-invited-session-retention.md)
governs future implementation. Shared copies last only for the current
session, with at most 16 articles of 4096 bytes each per direction.
Discard moderated text and reserve its ID until session end. Never recover
automatically. The session experiment below tests this policy with synthetic
session authority. The earlier receipt experiment retains different evidence
and is excluded from the alpha.3 member path.

## Session-only receipt experiment

The [#522 tests](../crates/faction-core/tests/article_session.rs) exercise
two disposable boards using the local invitation and author-consent API.
The [in-memory adapter](../crates/faction-core/tests/article_session/model.rs)
uses one trusted synthetic session for both boards. It records each export
ID before handoff, checks the canonical wire size and asks the publisher to
revalidate consent before accepting the article. Each direction has 16 slots.
An exact retry does not create another display, and returning local export IDs
are rejected. The adapter refuses an unknown position before testing for a
reflection, and rejects old wire bytes offered at a new position. The test
removes shared text on suppression or expiry but reserves the ID until the
session ends. Expiry is an explicit test event, not a timer measurement.
The local hold and withdrawal APIs stop pending publication. A copy already
delivered cannot be recalled by the sender.

The tests exercise missing and unexpected positions, changed bytes, the
seventeenth export, interruption, and removal from either side. They use local
board snapshots to restore one board or both after ending the session. A new
session requires both approvals and fresh author consent for later posts.
Old-session frames are refused. Local posts and unread state stay separate
from the shared copies in the checked case. The owned temporary fixture is
removed at the end of each test.

These checks depend on a single in-process controller that knows both sides'
complete export index, sender, generation and ordering. A real authenticated
reader and publisher must establish those facts independently and rule out
stale or reflected traffic before sharing. An article alias alone cannot do
that. The fixture does not establish authenticated NNTP, durable recovery,
member screens, reply mapping or deployment readiness. Removal and exit drop
session state, but cannot erase copies outside the session.

Run the offline cases with this command.

```sh
cargo +1.96.0 test --release --offline --locked -p faction-core --test article_session
```

## Independent endpoint experiment

The [#526 cases](../crates/faction-core/tests/article_session/independent.rs)
use two disposable boards with separate endpoint state. Each endpoint keeps
its own export and receipt IDs. The driver passes values between them.
Each endpoint has access only to its own board, grants and export index. The
[test endpoint](../crates/faction-core/tests/article_session/endpoint.rs)
uses the local invitation and author-consent API before releasing each article.

The original #526 handoff included synthetic assertions for the authenticated
transport and for the original publication. The assertions covered the sender,
recipient, room, bilateral invitation generation, position and complete
canonical article.
The receiver checked the next position and its own complete export index
before display. A changed article under a fresh transport assertion was
refused when the original-publication assertion still described the previous
article. Both assertions were supplied by the test. The subsequent #535
handoff replaces the synthetic publication assertion as described below.

The cases exercise all 16 exports in each direction, duplicate suppression,
reflection, hidden copies, conflicts, a seventeenth export, delayed authority
checks and interrupted work. They also reject a reused sysop approval and old
traffic after a new invitation, including histories with equal positions.
The restore case ends the restored endpoint's session and explicitly signals
link loss to the peer. It does not establish independent restore detection.
An already delivered copy remains outside the sender's control.

**Retrieval remains off for the current paired NNTP reader.** Its article
alias and group position cannot establish the current bilateral generation,
exact authorized publication and contiguous session position. A reader that
cannot exclude stale or reflected traffic must stop. The test does not select
an authenticated service, recovery mechanism or member interface, and it does
not establish NetBSD integration.

Run the independent offline cases with this command.

```sh
cargo +1.96.0 test --release --offline --locked -p faction-core --test article_session model::independent::
```

## Publisher handoff experiment

The [#535 offline publisher](../crates/faction-core/tests/article_session/publisher.rs)
constructs an immutable publication only after the local
[`invited_article`](../crates/faction-core/src/article_consent.rs) check
revalidates authorization. It records the export ID before handing off the
canonical article and its pair, room, direction, generation and position.
The independent [reader endpoint](../crates/faction-core/tests/article_session/endpoint.rs)
compares that publication with the received record, synthetic transport facts,
its independently approved generation and its own export and receipt indexes.
The [cases](../crates/faction-core/tests/article_session/independent.rs)
include prior-session article substitution after removal, delayed authority loss,
replay and equal-position histories.

The experiment supplies peer authentication and loss notification as test
events. It does not implement authenticated transport, independent restore
detection or member retrieval. A dishonest or mistaken paired publisher can
misstate the article's origin or consent. The owner accepted that risk for
the approved pair under [ADR 0084](decisions/0084-paired-publisher-trust.md).
Keep retrieval off if the current evidence or history is uncertain.

## Independent byte-stream experiment

The [#541 offline adapter](../crates/faction-core/tests/article_session/stream.rs)
encodes the article and the publisher assertion as separate bounded byte
streams. Each test frame holds at most 4096 canonical article bytes and
111 bytes of framing. The reader decodes both streams independently,
compares the complete records and checks the current pair, room, direction,
generation, position and its own indexes before display. It does not receive
the publisher's board, grant or shared mutable index. The
[stream cases](../crates/faction-core/tests/article_session/stream_tests.rs)
exercise fragmented input, malformed and interrupted streams, missing
positions and stale history after removal. An incomplete or conflicting
handoff stops the session.

The test carrier supplies a publisher identity from the approved pair as
separate context. This is a fixture assumption. The framing and article
cannot authenticate their own source. A real carrier must authenticate the
publisher and bind its assertion bytes to that connection. A dishonest or
mistaken paired publisher can still misstate origin or consent under
[ADR 0084](decisions/0084-paired-publisher-trust.md). Loss or restore still
needs a signal to both boards. No member reader or recovery mechanism is
enabled.

## Authenticated private pull experiment

The [#545 native fixture](../crates/faction-core/tests/article_session/paired_tls.rs)
tested one paired publisher and reader at a time over private loopback TLS 1.3.
Each endpoint checked the other endpoint's synthetic certificate. The publisher
rechecked local authority at `ARTICLE` release and checked the same grant again
immediately before `X545` sent the publication evidence. The reader compared
the canonical article bytes with that separately transmitted evidence.
The test bound that evidence to the connection using TLS exporter material.
The exporter identifies the test connection. It does not establish a member's
authorship or consent independently of the paired publisher.

The live cases pulled a future consented article in each direction, suppressed
a duplicate at the reader and kept local reading unchanged. Each publisher
made one authorized network handoff. A second `ARTICLE` request was refused
before the proof request. Withdrawal or moderation between article release and
proof stopped that proof. A withdrawal after release prevented serving a cached
copy again. The reader stopped for substituted
text, a mismatched `220` response identifier, missing proof, a gap, lost
connection, source restore, withdrawal and evidence from another connection.
Incorrect client credentials and server trust were rejected. The synchronous
fixture used two-second connection and I/O limits. Its listeners closed, and
the disposable certificates and board state were removed.

The `X545` proof command and its framing exist only in this test. They do not
enable member retrieval. The owner has since selected one private response
carrying the assertion and exact bytes together for a future prototype, with
authenticated heartbeats and bounded loss detection. [ADR 0085](decisions/0085-private-pull-evidence.md)
records the choice, interoperability limits and remaining tests. No carrier
or heartbeat is implemented by that decision. A dishonest or mistaken paired
publisher can misstate origin or consent under [ADR 0084](decisions/0084-paired-publisher-trust.md).

To reproduce the private test, select a fresh private `CARGO_TARGET_DIR` and
the host `OPENSSL_DIR`, then build the existing locked crates offline. Create
the ownership marker before running the test. The final command opens
loopback listeners and needs authorization for an isolated trial.

```sh
umask 077
mkdir -p "$CARGO_TARGET_DIR/tmp"
printf '545\n' > "$CARGO_TARGET_DIR/tmp/OWNED"
cargo +1.96.0 build --release --locked --offline -p faction-core -p faction-articles
cargo +1.96.0 build --release --locked --offline --manifest-path crates/faction-provider/Cargo.toml -p openssl
python3 -B tools/check_paired_pull.py --target "$CARGO_TARGET_DIR"
```

The [runner](../tools/check_paired_pull.py) uses fresh synthetic certificates
and a disposable board directory under the owned target. It checks that the
private fixture directory is removed after the tests. The staged build output
remains under the target and follows the project's artifact retention rules.

## Offline single-response experiment

The [#552 adapter](../crates/faction-core/tests/article_session/single.rs)
models the single private response chosen in
[ADR 0085](decisions/0085-private-pull-evidence.md). It puts the publisher's
assertion and one copy of the canonical article in one bounded response. Each
endpoint has its own board and session state. The publisher reserves the export
ID and rechecks the exact local grant and encoded response before handing off
each fragment. A partial response cannot authorize display. Withdrawal or
moderation stops further output, but cannot recall bytes already handed off.

The test carrier injects the approved peer and connection identity and an
integrity fact for each fragment, including its transfer and offset. Those
facts are outside the encoded response. The test checks missing, altered,
reordered and stale data against them. It does not negotiate TLS or establish
that a deployed connection provides those facts. A dishonest or mistaken
paired publisher may still misstate authorship or consent under
[ADR 0084](decisions/0084-paired-publisher-trust.md).

The [cases](../crates/faction-core/tests/article_session/single_tests.rs)
exercise the 16-article limit in each direction, canonical wire-size bounds,
reserved IDs after hiding text, duplicate and reflected articles, and local
reading. They also use a controlled clock for five-second challenges and the
15-second deadline from an acknowledged challenge's send time. The cases
cover late or superseded replies, a partition, removal, restore and stale
traffic after a fresh invitation. A peer cannot detect a partition until its
own deadline, and a stopped process cannot act until it runs again.

Run the offline cases with this command.

```sh
cargo +1.96.0 test --release --offline --locked -p faction-core --test article_session model::independent::endpoint::single::tests
```

The framing and heartbeat are test-only. A member reader still needs a
reviewed authenticated carrier, actual loss and restore handling and a
member interface. A reply must be a new local publication with separate
consent for its exact destination. This experiment enables no service,
durable checkpoint or automatic recovery.

## Single-response pull over mutual TLS

The [#555 fixture](../crates/faction-core/tests/article_session/single_tls.rs)
connects the single-response model to a private loopback TLS 1.3 connection.
Both endpoints pin the paired synthetic certificate and bind the invitation and
response to TLS exporter material. The reader sends the test-only `X555 PULL`
command and a bound request. The publisher returns a correlated `290` status
with the response length, then sends one assertion and canonical article in
fragments of at most 64 bytes. The fixture sends the article text once. Its
private framing requires a matching paired implementation. It does not
establish interoperability with an ordinary NNTP reader or server.

The native cases passed on macOS ARM64 with Rust 1.96.0, OpenSSL 3.6.3
libraries and the OpenSSL 4.1.0 certificate command. They exercised a
consented pull in each direction, missing or mismatched credentials, malformed
or uncorrelated responses, incorrect evidence and withdrawal during a partial
response. The reader did not display a partial response. The cases also
checked stale traffic, one-way loss, session termination and restore. The
earlier offline suite passed 45 cases covering the session caps, export and
receipt indexes, hidden IDs and fresh-approval rules.

Authenticated challenges use five-second intervals and a deadline based on
the challenge's send time. Most timing cases advance a controlled clock. One
case waits across the original deadline during a blocked read and rejects the
late response. These observations do not establish a full 15-second live
timeout or scheduling guarantee for a deployed service. A partitioned peer
can retain already received text until it detects loss, and disclosed text
cannot be recalled.

The endpoints have separate board and session state but run under one test
controller. The handshake worker joined and the listener closed before the
data phase. The runner removed its disposable board state and synthetic
credentials after the cases. The trial does not qualify a member reader, a
service integration or NetBSD execution. Both sysops must approve a fresh
invitation after loss or restore. Each future article needs new author consent,
and a reply needs its own consent for the exact destination.

To repeat the isolated test, select a fresh private `CARGO_TARGET_DIR` and the
host `OPENSSL_DIR`. The final command opens loopback listeners and requires
authorization for the isolated trial.

```sh
umask 077
mkdir -p "$CARGO_TARGET_DIR/tmp"
printf '555\n' > "$CARGO_TARGET_DIR/tmp/OWNED"
cargo +1.96.0 build --release --locked --offline -p faction-core -p faction-articles
cargo +1.96.0 build --release --locked --offline --manifest-path crates/faction-provider/Cargo.toml -p openssl
python3 -B tools/check_single_pull.py --target "$CARGO_TARGET_DIR"
```

The [runner](../tools/check_single_pull.py) verifies its ownership marker and
test count. It leaves staged build output in the owned target for disposition
under the project's artifact-retention rules.

## Controlled session-only reader

The [#561 view fixture](../crates/faction-core/tests/article_session/receipt_view.rs)
opens a complete receipt from the single-response model and pages it through
the existing terminal renderer. Before each page, it checks the current
session, member access, room existence, invitation generation and receipt ID.
This board API does not provide a separate room-specific ACL. The fixture
maps the verified peer to an anonymous paired-board origin. It shows a trust
and lifetime notice because the paired publisher can make an incorrect
assertion and anyone who sees the text can retain it.

On macOS ARM64, five contract cases and twelve real PTY journeys passed.
The plain and ANSI journeys used 40-by-18 terminals and exercised complete
reading, moderation, revoked membership, expiry, removal and restore. An
independent controlled event ended a waiting view without a member keystroke.
The cases checked wrapping, stale input and local return. They preserved two
local posts and the nonzero unread cursor. A revoked member was denied local
access. PTY children were reaped and disposable fixture directories removed.

The [runner](../tools/check_receipt_view.py) exercises the view on real plain
and ANSI PTYs with controlled session events. It does not open a network
connection or connect the reader to the #555 TLS carrier. Receipt integrity
is supplied by the offline model. Page output is synchronous, so the test
does not qualify service scheduling or a stalled output queue. This test-only
view does not enable member retrieval or replies. A reply still requires a
new local publication and separate author consent for its exact destination.
The 16-article and 4096-byte session limits, fresh bilateral invitation and
future-post consent rules remain in
[ADR 0083](decisions/0083-invited-session-retention.md).

To build and run the controlled fixture, select a fresh private
`CARGO_TARGET_DIR` from the repository root. The marker identifies its owned
test output. The runner leaves staged build output in that target for review
under the artifact-retention rules.

```sh
umask 077
mkdir -p "$CARGO_TARGET_DIR/tmp"
printf '561\n' > "$CARGO_TARGET_DIR/tmp/OWNED"
cargo +1.96.0 build --release --offline --locked -p faction-core -p faction-articles -p faction-terminal -p rustix
python3 -B tools/check_receipt_view.py --target "$CARGO_TARGET_DIR"
```

## Offline reply consent experiment

The [#564 fixture](../crates/faction-core/tests/article_session/reply_consent.rs)
examines a member's reply to a verified session receipt. A reply is a new
local publication, and sharing it requires a separate author decision for
the exact article and destination. The source association is held only in
the session. The existing publisher accepts standalone local posts, so this
experiment does not create remote thread mapping or copy imported text into
the reply. Reading or posting locally does not itself authorize an offer.

The experiment uses the offline receipt and publisher models. It rechecks
current membership, room, receipt, invitation generation and the exact
publication and destination at handoff. The 16-article limit per direction,
4096-byte canonical article limit and fresh future-only invitation and consent
rules remain in [ADR 0083](decisions/0083-invited-session-retention.md).
Service scheduling, live transport, member-facing reply composition and
deployed retrieval remain separate work. This fixture enables no service.

Seven offline tests passed on macOS ARM64. The first implementation let the
author offer the same post again after withdrawal because a new preview
generated a new article ID. The fixture now checks the local post ID in the
session export list before it grants consent. The regression confirmed that
withdrawal leaves the original export reserved. The receiving endpoint also
classified a repeat delivery as a duplicate and kept one visible copy.

To build and run the offline fixture from the repository root, create a fresh
private target and its ownership markers. The runner retains its staged source
and build output there under the artifact-retention rules.

```sh
umask 077
REPLY_TARGET=$(mktemp -d "${TMPDIR:-/tmp}/faction-reply564.XXXXXX")
printf '564\n' > "$REPLY_TARGET/OWNED"
mkdir -p "$REPLY_TARGET/reader/tmp"
printf '561\n' > "$REPLY_TARGET/reader/tmp/OWNED"
export CARGO_TARGET_DIR="$REPLY_TARGET/reader"
cargo +1.96.0 build --release --offline --locked -j 2 -p faction-core -p faction-articles -p faction-terminal -p rustix
python3 -B tools/check_reply_consent.py --target "$REPLY_TARGET"
```

The runner reports the contract test results and exits with an error if the
build or tests fail. Keep a failed stage for diagnosis under the project's
evidence rules.

## Staged reply handoff

The [#566 fixture](../crates/faction-core/tests/article_session/reply_handoff.rs)
connects the separate reply consent model to the single-response handoff. It
uses a verified session receipt as the source and a separately approved
standalone local post as the reply. The staged sender checks the source and
the local grant while it sends fragments. The receiver must have a complete
response before it can display the article. The source association stays in
the session and does not create remote thread mapping.

The [runner](../tools/check_reply_handoff.py) stages the existing models in a
private target. Its default run is offline. The optional native cases use a
private mutual-TLS connection and temporary synthetic credentials. This
experiment does not enable member reply composition, service scheduling or
deployed retrieval. The paired publisher can make a false assertion, and
anyone who receives text can retain it. Withdrawal cannot recall bytes
already disclosed.

On macOS ARM64 with Rust 1.96 and OpenSSL 3.6.3, 12 consent and handoff
cases, 14 single-response cases and 14 [native cases](../crates/faction-core/tests/article_session/single_tls.rs)
passed. The [reply tests](../crates/faction-core/tests/article_session/reply_handoff_tls.rs)
pulled a source article and sent the approved reply in the opposite direction
over the same connection. The receiver saw one exact copy after the last
fragment. Local posts and the nonzero read cursor stayed unchanged. Hiding
the source or withdrawing the reply after the first fragment stopped further
output. Neither partial reply became visible. Workers joined and the runner
removed temporary boards and credentials.

The offline cases also stopped a reply when the source disappeared just
before the last byte. The controller must retire the matching endpoint state
when the board removes an invitation. Without that notification the original
fixture tried to remove it again and failed during shutdown. This experiment
uses one controller and synchronous writes. It does not establish that a
deployed service can observe changes while a write blocks.

To build and run the offline cases from the repository root, select a host
OpenSSL 3 installation and create a fresh private target. The staged source
and build output remain in that target for disposition under the project's
artifact-retention rules.

```sh
umask 077
HANDOFF_TARGET=$(mktemp -d "${TMPDIR:-/tmp}/faction-reply566.XXXXXX")
printf '566\n' > "$HANDOFF_TARGET/OWNED"
export CARGO_TARGET_DIR="$HANDOFF_TARGET/work/reader"
export OPENSSL_DIR=/path/to/openssl3
export PATH="$OPENSSL_DIR/bin:$PATH"
cargo +1.96.0 build --release --locked --offline -j 2 -p faction-core -p faction-articles -p faction-terminal -p rustix
cargo +1.96.0 build --release --locked --offline -j 2 --manifest-path crates/faction-provider/Cargo.toml -p openssl
python3 -B tools/check_reply_handoff.py --target "$HANDOFF_TARGET"
```

The following command opens loopback listeners. Obtain fresh authorization for
the isolated local trial before running it.

```sh
python3 -B tools/check_reply_handoff.py --target "$HANDOFF_TARGET" --live
```

## Publication evidence for a private pull

The later [paired publisher decision](decisions/0084-paired-publisher-trust.md)
accepts reliance on the explicitly paired publisher for the current pair.
It preserves the evidence and stop rules below. The current reader still
cannot provide them, so retrieval remains disabled pending verified work.

The [#530 review](https://github.com/gonz0w/faction-bbs/issues/530) finds
that the current paired-reader fixture cannot establish the evidence required
by the [session policy](decisions/0083-invited-session-retention.md). Keep
retrieval off. The fixture proves a bounded read-only exchange over mutually
authenticated TLS, but its `GROUP` and `ARTICLE` responses do not carry the
current bilateral invitation, a session sequence or evidence that the
publisher released those exact bytes for that sequence. The [#526 endpoint
tests](../crates/faction-core/tests/article_session/independent.rs) originally
supplied those facts as synthetic assertions. The later offline handoff
rechecks local authority, but does not provide an NNTP mechanism.

### Sources of authority

| Fact | Actual source and remaining gap |
| --- | --- |
| Board pair and direction | Each sysop selects a peer. The [fixture TLS setup](../tools/check_invited_news.py) authenticates the two test certificates. A real connection must bind the authenticated peer and the configured direction to the current pair. The peer certificate supplies no evidence of the author's consent to a particular article. |
| Room and invitation | Each local [invitation](../crates/faction-core/src/article_consent.rs) binds one room and peer and takes a floor for future posts. The local API holds its own opaque generation. The fixture does not establish a bilateral generation agreed by both sysops or bind that generation to a pull. |
| Publication and exact bytes | The publisher's `preview_article`, `consent_article` and `invited_article` recheck the author, destination, local approval, moderation, generation and exact preview before handing off bytes. A remote reader cannot inspect that private grant. The fixture serves an article without a receiver-verifiable assertion that this recheck authorized the current handoff. |
| Next session position | The [test endpoint](../crates/faction-core/tests/article_session/endpoint.rs) assigns a bounded sequence and checks it against the publisher handoff. The current NNTP fixture has no such session sequence or independent receipt continuity. |
| Article identity and canonical bytes | The codec checks the canonical article, while Message-ID identifies an article for matching. Neither proves the present author's approval, destination, invitation or original publication. The receiver must check the complete bytes, size and its own export IDs before display. |

[RFC 3977 section 6.1.1](https://www.rfc-editor.org/rfc/rfc3977.html#section-6.1.1)
defines `GROUP` results as water marks and an estimated count. Articles may be
removed and the group may change after selection. Its
[section 6.2.1](https://www.rfc-editor.org/rfc/rfc3977.html#section-6.2.1)
defines retrieval by number or Message-ID. Those responses do not establish
Faction's session continuity. [RFC 5536 section 3.1.3](https://www.rfc-editor.org/rfc/rfc5536.html#section-3.1.3)
defines Message-ID as an identifier. [RFC 4642 section 1](https://www.rfc-editor.org/rfc/rfc4642.html#section-1)
describes link protection and the distinction between immediate TLS and
STARTTLS. The fixture uses immediate TLS with mutual authentication. None of these facts alone supplies the
publication assertion required here.

### Required handling of uncertainty

A future reader must handle these events as shown below. The [paired-reader analysis](research/0067-paired-news-recovery.md)
and #526 cases describe the observed gaps and synthetic checks.

| Event | Required result |
| --- | --- |
| Fresh pull | Accept only after both sysops approve the current pair, room and invitation. Verify the authenticated direction, exact next session position, complete original-publication assertion and canonical bytes. Record the local export ID before release and check the receiver's complete local export index before display. If the publisher cannot establish original publication, stop sharing. |
| Old article on a new connection | A newly authenticated channel cannot turn old bytes into a fresh publication. Refuse bytes without an assertion bound to this invitation and exact position, and stop on uncertain origin or history. |
| Missing position | Stop on a gap. Do not infer a private post, skip ahead, backfill or advance a local position from a group range. |
| Duplicate or conflict | Suppress an exact retry without another display or slot. Reject conflicting bytes under an existing ID. After a copy is hidden, retain its ID until session end and refuse reuse. |
| Reflection after removal | Removal clears the old session's IDs and copies. A later invitation needs independently established fresh origin and generation. If the reader cannot exclude an old or reflected article after that deletion, keep retrieval off. |
| Interrupted handoff | Discard pending work when continuity or delivery is uncertain. Do not guess whether a partially sent article was accepted. Both sysops must approve a fresh invitation for future posts and the author must give fresh consent. |
| Withdrawal or moderation | Recheck the grant at handoff and stop further serving after withdrawal. Discard locally moderated shared text and keep the ID reserved for the session. A publisher cannot recall a copy already delivered. |
| Restore | End the session on either board's restore or uncertain history. Discard shared state and reject old traffic. Require fresh bilateral approval and author consent for future posts only. A peer needs a reliable loss signal because restoring both histories cannot prove continuity. |

The distinction is visible in the [reader fixture](../tools/check_invited_news.py).
Both the initial transfer and the replay select the same one-article group
and retrieve article 1 on separate connections. The harness compares the
result with the sender's known bytes. An independent reader has no such
reference. Two histories can have the same response even if one publisher
has since withdrawn consent.

The [independent cases](../crates/faction-core/tests/article_session/independent.rs)
isolate the missing evidence. `identical_positions_do_not_establish_history`
changes the generation at the same position. The substitution case
`original_publication_proof_cannot_follow_substituted_bytes` changes the
transport assertion while retaining the original publication evidence.
`local_authority_is_rechecked_after_a_delay` removes approval before release.
The restore case supplies a loss notification that the reader cannot infer
from the group count.

The offline publisher and reader exercise this boundary with a trusted
publisher. The later private pull experiment binds test evidence to one
authenticated connection. Its framing is test-only. A service still needs
to bind publication to its configured peer and report loss to both endpoints.
Independent loss signalling and network behavior after deletion of
prior-session IDs remain unproved. The later [private response decision](decisions/0085-private-pull-evidence.md)
chooses a direction for a future prototype, with no implemented extension,
service or durable checkpoint.

## What ran

Two [Rust test processes](../crates/faction-core/tests/invited_news.rs)
each opened their own disposable SQLite board, bootstrapped their own sysop,
approved a member, created two rooms and projected an authored post through
[the existing codec](../docs/article-profile.md). The board processes never
read each other's databases. A single [test harness](../tools/check_invited_news.py)
had access to both directories. It served each board's one authorized article
in turn and used CPython's independent [NNTP client][client] to retrieve it
over loopback. Only the bytes returned by the client went into the other
process's input file. This tests independent board state and real protocol
framing. It provides no OS isolation between operators.

| Control | Observed outcome |
| --- | --- |
| TLS before greeting | Two one-day synthetic certificates, each trusted by the other side, with server loopback IP verification and mandatory client certificate. Both directions negotiated TLS 1.2. No client certificate and an incorrect server trust anchor failed at both ends. |
| Read-only access | 201 greeting, CAPABILITIES, GROUP and numbered ARTICLE. Private group returned 411, no group 412, missing number 423 and POST 440. No listing, lookup by Message-ID, authenticated posting or transit feed. |
| Post and reply | The subscriber pulled the owner's 384-byte article. The owner pulled a 467-byte reply with the original Message-ID in References. The reader reversed dot stuffing and preserved the exact canonical bytes including trailing LF semantics. |
| Reconnect and withdrawal | Each side fetched the same article through a fresh TLS connection. Exactly one replica survived. Removing reader access on the open connection refused the next ARTICLE with 400. Both listeners closed. |
| Local-only control | Each board authored a marked post in an unshared room. Publication consent failed for that post. Only the two expected shared texts crossed. Local post counts and unread cursors were unchanged by import and replay. |

The word *private* here describes **which board may export the room**.
It adds no per-room restriction between locally approved readers.
The TLS endpoints and both operators can read shared text. There is no
end-to-end encryption. The harness uses fixed roles and pinned test trust,
without discovery, a real provider, a public listener or a full news server.

## Local consent API

The local core provides a transient publication boundary for one room and one
configured peer per board instance. The sysop binds a peer label and nonzero
16-byte public identity to the room. The indexed current post floor excludes
earlier history. Removing and recreating an invitation creates a new generation.
The same name does not restore earlier grants.

An approved author previews the peer identity, operator visibility and retained
copy warning, along with the decoded headers and exact body. Affirmative consent
consumes that preview. The API checks the author, the sysop's current approval
and session epoch, the invitation and the projected content before consent and
again before it returns bytes on each attempt. Withdrawal stops retries.
A sysop hold prevents publication until the invitation is removed. Removing the
invitation or reopening the board clears transient authority. Existing remote
copies can remain after withdrawal, removal or interruption.

If the author declines or leaves before confirmation, discard the preview.
Dropping it grants nothing. End an interrupted visit by discarding its consent
handle. The core has no background delivery. A dropped handle cannot be
recovered. Withdraw the grant or wait for expiry before granting it again.

Each instance allows at most 16 grants and 16 holds. At the hold limit, remove
the invitation to stop all sharing. A preview and its grant expire five minutes
after preview creation. A wire article is limited to 4096 bytes.
It uses `faction.invited`, a random per-preview Message-ID and author alias at
`origin.invalid`. Exact retries retain the same article identity. The API
rejects file markers in decoded text, replies with unresolved references and
generated `Message #ID` subjects that disclose local post numbers.

The [core API](../crates/faction-core/src/article_consent.rs) does not serve a reader or send an article. A future service must bind
authenticated peer credentials to the invitation generation and recheck
authority when serving and during delayed writes. It must stop if that authority
is lost. It needs its own recovery and retention design before durable service.

### Synthetic terminal consent

The opt-in [terminal fixture](../crates/faction-cli/tests/article_terminal.rs)
uses a disposable board and the real local consent API. The sysop creates a
synthetic invitation, then the author reviews the peer label and public ID,
operator visibility and retained-copy warning, article headers and decoded
text. Subject and body use reversible ASCII escapes for spaces, newlines,
backslashes and Unicode. Join the displayed content rows without their `| `
prefix to recover each field. The fixture supports plain and ANSI terminals
at a minimum of 40 columns by 18 rows.

Type `NEXT` after each displayed page. After the final page, type `SHARE`
to grant local permission, or press Enter to decline. Early confirmation,
interruption, timeout, failed output or insufficient geometry grants nothing.
The core rechecks authority after confirmation. The fixture can then exercise
withdrawal with `WITHDRAW`. Local authorization does not deliver an article.
This is a test adapter with synthetic state, not a shipping terminal route or
NNTP service.

From the repository root, build the ignored integration-test executable and
set `ARTICLE_TEST` to the absolute executable path reported by Cargo. The
runner uses private temporary directories and PTYs, tests both terminal modes
and removes its owned fixture state.

```sh
cargo +1.96.0 test --offline --release --locked -p faction-cli --test article_terminal --no-run
python3 -B tools/smoke_article_consent.py "$ARTICLE_TEST"
```

## Boundaries for sharing

The [model](../crates/faction-core/tests/invited_news/model.rs) and offline
tests exercise these rules separately from the wire. They do not implement
a durable subscription or continuous live approval checks in a server.

1. Each local sysop selects one room and the configured peer. Only this pair
   maps to `faction.invited`. A board's private room name, number and ordinary
   local group alias are never routing instructions. A new subscription
   starts after the current last post. Sharing older text also needs explicit
   history permission and the author's exact post grant. Removal clears grants.
2. Recheck the current approved author, room, post, sysop moderation and
   consent before projection. Refuse pending or stale sessions. Preserve the
   date, subject and body. Replace local routing metadata with one test group,
   a reserved peer alias and a stable test Message-ID. Keep only known shared
   parent references. A header conveys no account, role or approval.
3. Accept only canonical profile v2 with the configured origin, exact Path,
   one group and known references. Reject cross-posts, reflected or additional
   hops, foreign IDs, control or authority headers and conflicting copies.
   Inspect decoded text too. Encoded subjects and quoted-printable folding can
   conceal local file markers in raw bytes. The fixture's sentinel checks
   cannot prevent a human typing sensitive information.
4. Order replicas by arrival, with a separate read cursor. A remote Date or
   server article number never sets local ordering or unread state. The model
   exposes at most four replica entries. It keeps up to 16 complete received
   articles for conflict and replay checks, even after moderation or eviction.
   Entry 17 fails closed. Outbound articles, grants and denials each cap at 16.
   The model caps each wire article at 4 KiB. The outer client sink caps it
   at the codec's 24 KiB. None of these maps survive restart.
5. Either sysop may stop sharing. A moderator can suppress an export or
   remove an imported entry locally. Never forward an import, execute remote
   cancel/control commands, or redirect a failed publication. No account store,
   file, IRC traffic, XMPP content, key or approval data belongs in this path.
   Permanent publication and external provider access require separate consent.

For a real service, bind peer credentials to a subscription generation.
Revalidate before serving each article, including a retry from an existing
connection. The fixture stages an authorized snapshot and simulates service
withdrawal separately. Its Python reader cannot observe a later Rust account
revocation. Require a durable ID/conflict index and explicit retention limits
before reopening after a crash. Show missing ranges, stop on renumbering or
uncertain state and require a fresh authorized starting point. Never infer
backfill permission from a reconnect. Use bounded retries with backoff outside
the local session. A peer outage must leave reading and writing locally usable.

## Receipt recovery experiment

[Issue #509](https://github.com/gonz0w/faction-bbs/issues/509) tests a
separate [SQLite receipt ledger](../crates/faction-core/tests/article_recovery/ledger.rs)
with actual authorized v2 bytes from the local consent API. The test binds one
synthetic peer, one local board and room, one subscription generation and an
explicit starting position. This binding is separate from the opaque invitation
used to produce the article. The article alias does not authenticate its source.
The experiment recognizes one known local export to reject its reflection.

The [test reader](../crates/faction-core/tests/article_recovery.rs) uses 16-byte
identifiers filled with hexadecimal CD for the peer, AB for the local board and
77 for the generation. It expects room 1 and contiguous positions starting at
41 after an explicit floor of 40. No NNTP number, date or header sets this order.
The random 32-digit hexadecimal Message-ID prefix must also appear in the
corresponding author alias at `origin.invalid`. The only group is
`faction.invited` and the exact Path is `origin.invalid!not-for-mail`.
A duplicate must match the original position and exact wire bytes.

The ledger retains up to 16 exact articles of at most 4096 bytes and exposes a
window of four. Reopening preserves duplicate and same-ID conflict decisions.
Suppressing an entry hides it while retaining its bytes and ID for replay checks.
Retirement deletes ledger rows. Neither operation guarantees secure erasure.
Entry 17 is refused. The test keeps the local
post list and unread state unchanged. It rejects changed bindings, unexpected
positions, malformed or unsupported articles, unresolved references and file
markers. It does not exercise reply publication.

Recovery requires a caller-held current checkpoint with the receipt count,
suppression mask and a fresh revision for each committed change. Count and mask
alone accepted a different history in an earlier test. The revision catches that
case only when the caller has an independently current checkpoint. A missing,
stale or uncertain checkpoint stops recovery. The experiment does not recreate
the subscription or infer backfill. A subprocess exits after flushing an
uncommitted page with a rollback journal present. Reopening restores the last
committed receipt before accepting the next one.

On the host, all five cases passed. A 16-receipt sample held 54,096 wire bytes
in an 81,920-byte database. The configured page budget is 32 pages of 4096
bytes, excluding the rollback journal. The measurement covers this sample only.

```sh
cargo +1.96.0 test --release --offline --locked -p faction-core --test article_recovery -- --nocapture
```

Keep the design confined to isolated tests. Do not adopt this store for
member data. An independently durable checkpoint
source and authenticated contiguous sequencing remain unproved. The integrated
rehearsal in [#469](https://github.com/gonz0w/faction-bbs/issues/469) also
needs a qualified authenticated reader, handling of all own exported IDs,
reply mapping and a member interface.

The [paired-reader recovery decision](research/0067-paired-news-recovery.md)
finds that the #101 `GROUP` and `ARTICLE 1` fixture cannot authorize a
contiguous position for a subscription. The #473 aliases do not authenticate
its generation. The #509 ledger also depends on an independently current
checkpoint and recognizes only one known local export. Automatic restart with
the existing paired reader is therefore a no-go. This decision selects no
replacement protocol or durable store.

## Protocol and reuse decision

[Article syntax](https://www.rfc-editor.org/rfc/rfc5536) is separate from
[NNTP commands](https://www.rfc-editor.org/rfc/rfc3977) and
[injection and relay duties](https://www.rfc-editor.org/rfc/rfc5537).
This narrow reader subset uses [implicit TLS](https://www.rfc-editor.org/rfc/rfc8143).
It makes no general RFC conformance claim. Independently injected articles
can add Xref or Injection fields or change Path. The v2 allowlist rejects
them. Do not silently strip headers or conflate changed articles.

| Choice | Fit and cost |
| --- | --- |
| Local only | Existing default with no network cost. Preserves the classic fallback. |
| Paired private reader pulls | Narrowest tested path for discussion. Operator-controlled endpoints and reciprocal read-only permissions. Neither a sender signature nor universal federation. |
| Full INN service | [nnrpd](https://www.eyrie.org/~eagle/software/inn/docs-2.7/nnrpd.html) supports [reader ACLs](https://www.eyrie.org/~eagle/software/inn/docs-2.7/readers.conf.html). Static configuration changes alone cannot revoke an established reader on every action. [innfeed](https://www.eyrie.org/~eagle/software/inn/docs/innfeed.html) has distinct transit permissions, queues and retry costs. |
| External provider | A reader account may permit reading or posting. It grants no feed rights. Keep [provider subscriptions](https://github.com/gonz0w/faction-bbs/issues/104) separate and initially read-only. |

NetBSD pkgsrc [INN 2.7.3nb4][pkg] declares modified BSD and GPLv2 terms.
The [distfile][dist] is 2,832,795 bytes with eight listed patches. Its C build
uses libtool, OpenSSL, SQLite, Perl and system build tools. [Suggested hooks][opts]
include Perl with MIME-tools, GD and DBD-SQLite, GnuPG 2 and canlock.
Disabling GnuPG 2 selects GnuPG. Packaging adds a news user, spool, service,
setuid innbind and setgid inews. Administration includes patching, certificate
rotation, ACLs, expiry, spool quotas and recovery. The prior
[INN 2.7.4 offline checks](research/0048-offline-inn-article-validation.md)
did not run this package or prove live server compatibility.

**Adoption remains blocked.** The tested reader is a reference only.
[Python removed nntplib in 3.13](https://docs.python.org/3/library/nntplib.html).
No new crate or package entered Faction. The locked source and license
[inventory](dependencies/README.md) check passed for 51 NetBSD ARM64 and
52 Linux x86-64 registry packages. The isolated Python run used the standard
library, with 98 file-backed module origins inspected, plus interpreter
built-ins and native system libraries. No JS/TS or Node dependency was added.
The [Python license](https://docs.python.org/3.9/license.html) and native
library terms remain separate. No interpreter or news package is redistributed.

The [decision gates](research/decision-framework.md) for local independence
and classic access pass for the unchanged product. Approval, isolation,
privacy and resource controls have fixture evidence only. Full transitive
source, build and redistribution review for a maintained service, independent
server compatibility, persistent recovery and complete NetBSD measurements
remain unknown. Do not rank or adopt a runtime on these results. Revisit
[PubSub, Matrix or ActivityPub](research/0047-modern-terminal-and-federation-options.md)
only if private access, independent interoperability or small-host costs rule
out the NNTP path.

## Reproduce the observation

Tested on arm64 macOS with Rust 1.96.0, CPython 3.9.6, LibreSSL 2.8.3 and
OpenSSL CLI 4.1.0 for temporary keys. The host nntplib.py SHA-256 was
`4ff3d30528c355d965d93ccc123d31284905c0922befa08ad36387d2a8bbe84e`.
The client explicitly verifies the peer and disables netrc. Use a private
temporary directory, a trusted test executable and synthetic data only.
Default tests launch no network services.

```sh
python3 -B -m unittest discover -s tools -p test_check_invited_news.py
cargo +1.96.0 test --locked --offline --release -p faction-core --test invited_news
cargo +1.96.0 test --locked --offline --release -p faction-core --test invited_news --no-run
# Set NEWS_TEST to the exact invited_news executable reported by Cargo.
/usr/bin/python3 -IBS -X importtime tools/check_invited_news.py --test-binary "$NEWS_TEST"
```

The final run took 2.92 seconds wall time and 2.12 CPU seconds including
fixture setup. Harness peak RSS was 25,935,872 bytes and the largest child
reported 25,542,656 bytes. Counting two simultaneous children at that
high-water mark gives a conservative three-process estimate of 77,021,184
bytes, not a measured simultaneous peak. The test executable was 2,707,632
bytes. Temporary file lengths totaled 983,031 bytes just before removal.
The harness counted 3,092 NNTP application bytes including reconnects,
excluding TLS and TCP overhead. No NetBSD, physical SBC, sustained traffic
or capacity inference follows.

Each direction exercised two rejected and two authenticated connections.
The fixture limited requests to 512 bytes, 12 commands per connection,
three-second socket timeouts and a 30-second offer deadline. It reaped both
children and removed the private state and certificates. Separate
[room PTYs](../tools/smoke_room_reader.py) verified 40×18 plain and ANSI
reading, wrapping, order, partial reads and complete-message acknowledgment.
No terminal displayed a remote article in this experiment.

[client]: https://docs.python.org/3.9/library/nntplib.html
[pkg]: https://github.com/NetBSD/pkgsrc/blob/e958a414ec54d78df96bad2f53019a1ef0f6b261/news/inn/Makefile
[dist]: https://github.com/NetBSD/pkgsrc/blob/e958a414ec54d78df96bad2f53019a1ef0f6b261/news/inn/distinfo
[opts]: https://github.com/NetBSD/pkgsrc/blob/e958a414ec54d78df96bad2f53019a1ef0f6b261/news/inn/options.mk
