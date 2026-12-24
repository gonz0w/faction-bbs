# 0084. Paired publisher trust for invited articles

Accepted for alpha.3 in [#533](https://github.com/gonz0w/faction-bbs/issues/533).
The decision covers one explicitly approved board pair, room and invitation
generation.

## Decision

The [owner decided](https://github.com/gonz0w/faction-bbs/issues/533#issuecomment-8033497205)
that a reader may rely on its explicitly paired publisher to attest that it
rechecked local authorship and consent for the exact article, destination,
invitation and position. This trust applies only to that pair. Stop if any
required evidence is missing or history is uncertain. The decision accepts
the risk that a dishonest or mistaken publisher can misstate the article's
origin or the author's consent.

Both sysops independently approve the pair and room. The publishing board
remains responsible for its own members and must recheck the author's
deliberate consent, current approval, moderation and exact article at handoff.
The receiving board remains responsible for its own members. Its reader must
verify the configured peer, room, bilateral generation, direction, next
position and complete canonical bytes. It must check its own session export
and receipt IDs before display. The authenticated connection identifies the
peer and protects the link. It cannot independently prove a member's identity,
authorship or consent on the publishing board.

Both operators need to understand this trust and the session limits before
approval. The author needs to see the exact article and destination, operator
visibility and the limits of withdrawal. Readers need to know that either
operator can see shared text, a dishonest publisher can misattribute it and
shared copies can disappear. Anyone who sees an article may retain a copy
outside Faction. Withdrawal cannot recall one already delivered.

## Uncertainty and retention

If a paired publisher lies or makes a mistake, the receiver may accept a
false claim. Pair approval does not give it a way to detect every such claim.
Known conflicts, missing evidence or uncertain history stop sharing. Reject
old articles even if the peer presents them on a fresh connection. Only new
posts created after the invitation qualify. If the reader cannot exclude old
or reflected traffic, retrieval stays off.

[ADR 0083](0083-invited-session-retention.md) remains in force. Shared copies
are session-only and bounded to 16 articles of at most 4096 canonical wire
bytes per direction. There is no durable checkpoint or automatic recovery.
Removal, exit, restore or uncertain history ends sharing and discards shared
state. A fresh invitation needs both sysops' approval and fresh individual
consent for future posts only. Moderated text is discarded while its ID stays
reserved until session end. Exhaustion stops new transfers in that direction.

## Implementation boundary and evidence

The first boundary to implement is a session-only publisher and reader that
binds authenticated peer, room, bilateral generation, direction, contiguous
position and the exact authorized bytes to the publisher's current assertion.
The publisher must recheck local authority before release. The reader must
maintain its own bounded in-memory export and receipt IDs and reject missing,
stale or conflicting evidence. Loss or restore must be signalled to both
endpoints. The [#530 review](../invited-news.md#publication-evidence-for-a-private-pull)
describes the remaining evidence and failure cases.

The [#473 consent API](../../crates/faction-core/src/article_consent.rs)
rechecks local authorization. The [#526 experiment](../../crates/faction-core/tests/article_session/independent.rs)
uses synthetic assertions between independent test endpoints. Neither provides
an authenticated NNTP publication proof or independent restore detection.
The current reader cannot establish the required facts. **Retrieval remains
disabled** until a separately implemented boundary passes its own verification
and review. This decision selects no protocol extension, cryptographic method,
service, deployment or durable recovery mechanism.

Confidence is high in the recorded owner choice and limited in implementation
feasibility. Changing this document is low cost. An article already delivered
may have been retained elsewhere and cannot be recalled. Reopen the decision
with the owner if the pair-only trust assumption or session policy must change.
