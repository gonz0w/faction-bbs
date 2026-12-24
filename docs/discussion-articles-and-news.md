# Discussion articles and optional news connections

The bounded profile v2, metadata migration and independent offline INN checks
are implemented. A [loopback peer fixture](../dev-docs/invited-news.md) tested
invited discussion sharing. Network adapters remain planned. Discussion-room
posts should use a Netnews-compatible article representation. Live IRC channels
and encrypted XMPP private chat/mail keep their respective formats. Keep the
Citadel experience: enter a room, read new posts in order, post and reply.

| Work | Issue |
| --- | --- |
| Local article model, codec and old-post migration | [#103](https://github.com/gonz0w/faction-bbs/issues/103) |
| NNTP-first policy and independent peer interoperability | [#101](https://github.com/gonz0w/faction-bbs/issues/101) |
| Optional provider subscriptions, read-only first | [#104](https://github.com/gonz0w/faction-bbs/issues/104) |

## Available offline foundation

The core also provides a local consent API for one invited room and peer.
An author can inspect the destination, disclosure warning and exact article
before granting permission for that post. A sysop can hold a post or remove the
invitation. Withdrawal stops future authorized copies, but cannot recall a copy
already received by another operator. An opt-in synthetic terminal fixture
exercises a preview and confirmation. The shipping interface has no sharing
prompt or network service yet. See the [technical boundaries](../dev-docs/invited-news.md#local-consent-api).

## Selected rules for alpha.3

The [paired publisher decision](../dev-docs/decisions/0084-paired-publisher-trust.md)
allows a reader to rely on one explicitly approved peer. That peer must
confirm it rechecked local authorship and consent for the exact article,
destination, invitation and position. A dishonest or mistaken peer can
misstate that claim. Stop sharing if any evidence is missing or history
is uncertain. Retrieval remains disabled until the publisher and reader
can enforce these rules and pass verification.

The owner selected session-only invited sharing for alpha.3. Before an author
agrees to share a post, the preview must show the destination, the exact text
and disclosed headers, and explain that both operators can read it. Recipients
can keep copies even after the author withdraws permission. A new sharing
session requires fresh consent.

Each direction is limited to 16 articles of at most 4 KiB each. Sharing stops
when that limit is reached. Moderation hides and discards the affected text,
while its ID stays until the session ends to help prevent replay. Removing an
invitation or exiting discards the shared session state. Copies already kept
elsewhere cannot be recalled.

If history is uncertain or either board is restored, sharing stops. Both
sysops must approve a fresh invitation for future posts only. There is no
durable checkpoint or automatic recovery. The adapter remains planned. See the
[retention decision](../dev-docs/decisions/0083-invited-session-retention.md).

## Local codec and limits

`faction-articles` is a small Rust library using the existing reviewed base64 crate with validated construction,
parse and deterministic serialization for a bounded text-only profile. It accepts
explicit identity/date/group/path metadata; it does not generate missing historical
facts, read a database or open a connection. There is a hand-authored article
fixture and an offline validation example:

```sh
cargo run -p faction-articles --example check_article -- \
  < crates/faction-articles/tests/fixtures/plain.article
```

[Profile v2](article-profile.md) supports ASCII wire headers with decoded UTF-8
subjects (B/Q encoded words), common numeric-zone dates and single text/plain MIME
7bit/8bit/quoted-printable/base64. Canonical output uses UTF-8 encoded subjects and
quoted-printable bodies with exact trailing whitespace/newline preservation.
Unsupported headers/parts/charsets, HTML, binary attachments and decoded terminal
controls fail explicitly. This is a bounded text profile, not a universal provider
parser. No file/URL is opened by parsing an article.

The general codec allows 24 KiB wire, 4 KiB headers, 16 KiB decoded body, 998 physical input
bytes per line, four groups and sixteen emitted references. Local projection scans
at most 128 ancestors, keeping root plus nearest fifteen. Header injection,
duplicates, invalid IDs/calendar/weekday/time values and self/duplicate references
fail. Strict normalized comparison distinguishes duplicate from conflicting IDs.
The invited peer fixture tested in-memory replicas and deduplication. Persistent
import, production relay Path equivalence and provider behavior remain open.

[Post metadata](post-metadata.md) stores stable local IDs, authored/default subjects
and new-post UTC times in schema 6. The reader shows them. [Local article
projection](room-articles.md) supplies reserved author/group/Path aliases and bounded
References without publishing codec output. Legacy dates remain unknown. The
[Unicode subject support](unicode-subjects.md) is available in the composer.
[Original INN software checks](../dev-docs/research/0048-offline-inn-article-validation.md)
now pass on macOS and native NetBSD. The invited peer fixture is research and
provider integration remains #104. ADRs 0036–0039 record the successive bounded
increments.

## Article formatting before network transport

Use the [Netnews article format](https://www.rfc-editor.org/rfc/rfc5536) as the
interchange direction; [NNTP](https://www.rfc-editor.org/rfc/rfc3977) is the
separate network transport. Formatting a post does not publish it, open a listener
or require a news provider. SQLite remains the current store. Define a versioned,
bounded Rust model/codec and a migration before changing storage or wire behavior.
A local record/proto-article and a fully injected wire article have different
requirements; [RFC 5537](https://www.rfc-editor.org/rfc/rfc5537) covers processing.

The profile needs stable article identity, author/date/subject/group/path mapping
and reply references. Separate global Message-ID from local post IDs, per-server
article numbers, room membership and member unread positions. Preserve chronological
reading and scoped local file links. A remote From or Approved header is data,
never proof of local membership or an imported sysop role.

Legacy schema-5 posts have bodies, authors and reply links, but no original
posting timestamp or subject. Schema 6 preserves their contents, order and read cursors, labels derived
metadata and retains unknown historical posting dates. New posts collect an optional
subject; blank replies inherit one Re: prefix with a visible default. Validate old exports, restored boards, stable IDs
and interrupted migration/rollback before adoption. Do not use private rotating
session identity, real email addresses or network addresses as article identity.

Start with bounded text discussions. Specify UTF-8 body/MIME and header encoding,
line folding, CRLF, duplicate/malformed fields, reference depth and encoded-size
limits. Imported content cannot supply trusted terminal escapes, graphics, HTML
execution, local paths or automatic resource fetching. Themes render the ANSI
experience; archive/wire bodies must remain safely readable as text. Defer or
reject unsupported multipart/binary articles explicitly.

## Independent peers and external news providers

The [invited news fixture](../dev-docs/invited-news.md) tested two independent
Rust board processes with separate SQLite databases on loopback. A consented post
and referenced reply crossed the boards. A private group stayed on its board.
The test covered reconnect, deduplication and denied POST. A Python harness served
a restricted NNTP subset over mutual TLS to the independent standard-library
`nntplib` reader. Local chronological readers passed plain and ANSI PTY checks.
Private describes where the group stays and does not add a local reader ACL.
This research fixture has no deployment or member adapter. XMPP PubSub, Matrix
and ActivityPub remain alternatives if a named NNTP requirement fails. See
[research 0047](../dev-docs/research/0047-modern-terminal-and-federation-options.md).

An invited Faction peer and a provider reader account are different relationships.
A provider may allow reading or posting to selected groups without accepting a
server feed. Begin provider work with explicitly configured read-only subscriptions
into labeled imported-room views. No automatic mapping of a private room, old
history export or public discovery. Posting is a later disabled-by-default step
with explicit author/sysop destination consent and current local authorization.
Remote control/cancel messages cannot become privileged local operations.

Require authenticated TLS, verified server identity, protected provider credentials,
endpoint/group policy and bounded network work. Specify reconnect/backoff, expired
article gaps, deduplication/conflicting copies, cache retention and text/disk/
bandwidth quotas. A disconnected provider must not block the local board. A
subscription does not authorize contacting a vendor, buying service or publishing
content as part of research. Validate provider capabilities and policies separately
from the selected protocol.

## Local by default, explicit sharing

Each sysop retains local approval and local/private rooms. Shared rooms require
room/author/peer policy, clear destination/history/new-subscriber rules and honest
retained-copy limits. TLS protects a connection; it does not make discussion
replicas server-blind or make public articles retractable. Do not promise permanent
storage from a provider. Keep #42's deliberate permanent/public publishing separate.

Minimize metadata: author identity, group names and path/injection fields can
reveal relationships or infrastructure. Define safe local identities and the
approved outbound metadata profile before peering. No account database, password,
private file, XMPP key/plaintext or IRC channel is exported by an article adapter.
Encrypted mail/attachments remain [member-device work](private-mail.md).

## Build gates

The local profile and invited peer fixture provide bounded evidence for the
article and sharing direction. A member adapter needs its own implementation
and validation. Provider behavior remains separate in #104. Measure complete
adapter memory, CPU, disk and bandwidth on NetBSD before adoption. No physical
SBC prerequisite or new 250-user claim.
