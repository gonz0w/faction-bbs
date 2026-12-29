# Would a summary save invited article traffic?

**Stop at source review for [#594](https://github.com/gonz0w/faction-bbs/issues/594),
2026-12-29.** Keep the ordered Rust handoff. Within one uninterrupted
invitation it already sends each new article once in the normal case. After
loss, the owner requires a fresh invitation for future posts. A summary
cannot turn the old articles into eligible traffic.

## What would change?

The [Freenet 1.0 announcement](https://freenet.org/about/news/freenet-1-0/)
describes application compatibility. Its [developer tutorial](https://freenet.org/build/manual/tutorial/)
describes summaries of replica state and deltas carrying missing changes.
Applying a change twice or changing arrival order must give the same final
state. These are documented design properties reviewed on 2026-12-29.
We did not run a Freenet node or evaluate a library for adoption.

Consider one direction between two approved boards in one invited room.
A set of article IDs can converge even when the two boards disagree about
which bytes were approved or which article came first. Faction also cares
about the moment of disclosure. Merging a later withdrawal cannot undo an
earlier display. [ADR 0085](../decisions/0085-private-pull-evidence.md)
requires a complete assertion and article on the current connection.

At Faction revision `63ca0ad`, the Rust [publisher fixture](../../crates/faction-core/tests/article_session/publisher.rs)
reserves an export ID and assigns its position from the export count.
The [single response fixture](../../crates/faction-core/tests/article_session/single.rs)
calls [invited_article](../../crates/faction-core/src/article_consent.rs)
before sending each fragment. The [receiver](../../crates/faction-core/tests/article_session/endpoint.rs)
checks the pair, room, generation, position, export IDs and retained copies.
These are test boundaries. They establish no deployed synchronization service.

## Compare the same deliveries

Suppose B holds the first 13 authorized publications from A. Three new
ones become eligible in order. For arithmetic only, assume each canonical
article occupies 1,024 bytes. Count article bytes in this interval, excluding
framing, evidence, TLS and control messages. Let S be extra summary bytes.

| Strategy | Articles sent | Derived bytes |
| --- | ---: | ---: |
| Hypothetical full replay | 16 | 16,384 |
| Ordered handoff | 3 | 3,072 |
| Prefix summary and the same three articles | 3 | 3,072 + S |

The apparent 13,312-byte saving compares against replay, which the design
already avoids. A count is cheap to read but cannot prove a common prefix.
An exact ID list visits up to 16 entries and still cannot establish byte
equality or grant validity. Both viable paths need all three complete
responses and their checks. With equal histories both send zero articles.
At 16 slots of 4,096 bytes each, the per-direction ceiling is 65,536
canonical bytes for distinct articles. This excludes retries and allocations.
These are bounds and examples, with no measured bandwidth or RAM claim.

## Where a peer's hint stops

The following are paper cases checked against the
[endpoint cases](../../crates/faction-core/tests/article_session/independent.rs)
and [recovery analysis](0067-paired-news-recovery.md).

| Observation | Required handling |
| --- | --- |
| A private post falls between publications 13 and 14 | Assign 14 only to the next authorized export. Expose no local ID, private count or gap. |
| B claims 15 while its local receipts end at 13 | No remote claim moves local progress. Stop if 15 arrives before 14. Never fill a gap from private history. |
| Same position, ID and retained bytes arrive twice with valid evidence | Suppress the duplicate without a second slot or display. A hidden copy keeps its ID reserved. |
| Same count but a different generation, or changed bytes at a retained ID | Stop. Equal counts cannot resolve either conflict. |
| A receives its own export back | Exclude the reflection. Never republish an import. Stop if origin is uncertain. |
| Consent ends during output | Stop further release when observed. Discard incomplete input. Previously released bytes may survive. |
| Disconnect, uncertain delivery or restore on either side | End the session and discard shared state. Even identical restored summaries can be stale. Require both sysops and fresh author consent for future posts. |

## When to reconsider

Confidence is high for the normal article count under the current rules.
The frequency and cost of redundant control traffic on real links are
unknown. Reconsider a native Rust probe only if an authorized trace shows
avoidable repeats within a live session. Compare the same synthetic sequence
with and without hints, counting total bytes both ways including hints.
Require fewer bytes, identical ordered displays and reserved IDs, and no
extra release in any failure case above. Reject on a tie or any divergence.

This finding changes no interface, stored data or owner policy. It adds no
dependency or host requirement. NetBSD performance remains unmeasured.
Public replicas with different retention rules need a separate assessment.
