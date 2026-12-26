# 0085. Private pull evidence and session loss

The [owner chose this direction](https://github.com/gonz0w/faction-bbs/issues/549#issuecomment-8095068400)
for a future alpha.3 prototype on 2026-12-26. It covers one explicitly
paired set of boards, one invited room and one invitation generation. The
choice builds on [session-only retention](0083-invited-session-retention.md)
and [paired publisher trust](0084-paired-publisher-trust.md). It does not
activate a reader or establish a deployed protocol.

## Decision

Use one private pull response containing the publisher's assertion and the
exact canonical article together. Both boards must authenticate each other
over TLS. Each response must belong to the current authenticated connection
and invitation. Ordinary NNTP readers cannot verify this private evidence.
The command, wire format and compatible implementation remain to be designed
and tested. Until then, member retrieval stays disabled.

The authenticated publisher asserts that it rechecked local authorship,
approval, moderation and the author's deliberate consent for the exact
article and destination. The assertion covers the authenticated publisher and
reader, direction, invited room, bilateral generation, next position, article
ID and complete canonical article bytes. The reader checks every field against
its own configured pair and current session, including its own export and
receipt IDs. A response received over another connection, for another
generation or position, or with missing or conflicting evidence fails closed.
An ID in article text alone is not proof. The reader must also reject old or
reflected articles. If it cannot establish that they are new and exclude
reflection, sharing stays off.

The connection authenticates the paired boards and protects their exchange.
It cannot independently verify a member's identity, authorship or consent.
A dishonest or mistaken publisher may misstate origin or consent. Both
operators must understand that risk, and an author must approve the exact
article and destination before publication. Neither a receiver nor its
operator can be prevented from retaining already disclosed text.

Each direction remains limited to 16 articles of at most 4096 canonical
bytes apiece. Moderation hides and discards affected shared text while the ID
remains reserved until session end. Exhaustion stops new transfers in that
direction. There is no durable checkpoint, automatic recovery or backfill.

## Authority at handoff

The publisher reserves the export ID before any article bytes leave, then
checks the current grant, room, destination, author approval and moderation
immediately before release. During a partial response it must stop further
output when it observes withdrawal or lost authority. An incomplete response
does not authorize display. Bytes already handed to the transport or disclosed
to the peer cannot be recalled, including when the publisher subsequently
withdraws the article. An accepted response cannot promise remote deletion.

The [#545 fixture](../../crates/faction-core/tests/article_session/paired_tls.rs)
first sends an `ARTICLE` response and then separately sends `X545` evidence
which includes the article bytes again. It rechecks the same grant before the
second release. Withdrawal between those releases prevents the proof but the
first article bytes have already crossed the connection. The selected
single-response direction removes that second transfer and its intervening
proof-release window. It cannot make a streamed response atomic or retract
bytes already sent.

## Loss and restore

Each endpoint sends an authenticated heartbeat every five seconds. A fresh
response is required within a hard 15-second deadline. Future implementation
must bind each heartbeat and response to the current peer, connection and
invitation and an outstanding challenge. Start the first deadline at session establishment
plus 15 seconds. Only a verified reply to a challenge newer than the last
one acknowledged can advance the deadline. Set it to that challenge's local
send time plus 15 seconds. Accepting a reply supersedes all earlier challenges.
Sending another challenge alone does not supersede one. For example, if
no later challenge has been acknowledged, a reply at
second 14 to the challenge sent at second 5 gives a deadline of second 20,
never second 29. Duplicate, superseded, unsolicited or old-session responses
cannot refresh the deadline. Use a monotonic clock and
stop when the deadline is reached, including before handling a late response.
Traffic unrelated to a valid fresh response cannot extend it. An endpoint
that cannot schedule or evaluate this deadline must stop sharing.

On local removal, restore or exit, the local endpoint immediately stops both
directions, discards all shared copies, IDs, grants, pending work and positions,
and ends the connection. It should signal termination to the peer while the
connection is usable. A peer that observes termination, an invalid response,
EOF or other connection loss stops and discards its own shared state. If a
partition prevents notification, that peer detects the loss when its heartbeat
deadline expires. It may retain copies until then, and the deadline is a local
detection rule rather than a guarantee that a suspended process can act on
time. A peer can also keep copies outside Faction. Never promise remote recall
or secure erasure.

After either endpoint restores or loses its session, it must not resume the old
connection or accept delayed responses. A connection alone does not prove
that the other board did not restore. Each endpoint must make restore terminate
its own active session and communicate or let the peer detect loss. If that
property, the clock or continuity is uncertain, stop. Both sysops must approve
a fresh invitation and each author must give fresh consent for future posts
only. Restoration of one or both boards does not authorize history or recovery.
Existing local posts and unread state stay local.

## Alternatives and evidence

| Approach | Fit and limit |
| --- | --- |
| Single private response | Selected for a future prototype. Assertion and exact bytes travel together over the authenticated current connection. Requires a custom paired reader and publisher. |
| `ARTICLE` then `X545` | Tested by #545. The separately transmitted proof repeats canonical text and needs a fresh authority check before its own release. The first release cannot be recalled. |
| Article then compact digest assertion | Avoids repeating text but still separates release and evidence, retains a withdrawal window and adds a digest and encoding contract. The reader must bind the digest to the exact canonical bytes and current connection. This is not selected. |
| Ordinary NNTP `ARTICLE` | The private reader experiment can fetch an article, but the response alone does not establish the current invitation, ordered publication or publisher's consent assertion. It is insufficient for member sharing. |
| Local-only reading | Works without a sharing service and remains the current product behavior. |

The [#541 offline streams](../../crates/faction-core/tests/article_session/stream.rs)
compare separately encoded records including both peers, room, generation,
position and canonical bytes. They assume an authenticated carrier. The
[#545 native fixture](../../crates/faction-core/tests/article_session/paired_tls.rs)
uses mutually authenticated TLS and exporter material for the test connection.
Neither proves the selected response, independent restore detection or a
heartbeat policy. The earlier [private reader evidence](../invited-news.md#what-ran)
tested standard reader framing with synthetic data, not the selected evidence
contract. Confidence is high in the owner's policy choice and limited in the
unimplemented carrier. Reversing this design has low code cost now, but an
article already disclosed cannot be recalled.

## Validation and member prerequisites

Before a member reader or separately consented reply can ship, implement and
review the bounded private publisher and reader, authenticate both endpoints,
prove fresh connection and invitation binding, and demonstrate the complete
session export and receipt indexes. Require actual tests for partial response
withdrawal, missing and substituted evidence, mismatched peers and IDs, gaps,
exhaustion, moderation, partitions, deadline expiry, restore of either board,
stale traffic and a fresh invitation. Verify local reading stays usable and
that no remote text reaches local history. A reply is a new local publication
with its own exact destination and author consent. Mapping a reply must not
grant consent or forward an imported article. NetBSD and member-interface
acceptance remain separate. No network run, dependency, service, recovery
mechanism or runtime activation follows from this decision.
