# 0083. Session-only invited discussion copies

The [project owner chose this policy](https://github.com/gonz0w/faction-bbs/issues/518#issuecomment-7961608502)
for alpha.3 on 2026-12-22. It covers one private board pair, one room and
one invitation generation. It does not enable a reader or change local storage.
The [article profile](0039-broader-articles-and-inn-validation.md) remains unchanged.

## Decision

Keep copies only during the current invited sharing session. Each direction
may carry at most 16 distinct articles of at most 4096 bytes each, measured
on the complete canonical wire article. That permits up to 64 KiB of article
bytes per direction before metadata and working buffers. Never use the
codec's larger input limit as the sharing limit.

Both sysops must approve a fresh invitation for future posts only. Each
publisher starts after its current last local post. Recheck local approval,
the current room and destination, moderation and the author's deliberate
consent to the exact article before every handoff. A new session requires
fresh consent. Never send old history to fill a gap.

No board, operator or third party may keep or advance a durable recovery
checkpoint for alpha.3. Each receiver may track only its own verified progress
in memory while the same session remains current. Neither a group range nor
the peer's assertion of delivery proves that progress. Stop on uncertain
history, a missing position, lost authority or restore. Do not automatically
resume. If either side exits or removes the invitation, discard all shared
state, including copies, identifiers, grants, pending work and positions.
Leave original local posts, permissions and unread cursors alone.

## What survives within a session

| Event | Required result |
| --- | --- |
| New article | Check the authenticated pair, generation, order, complete local export index and receipt IDs before display. Record each local export ID before releasing its bytes. Never forward an import. |
| Duplicate, conflict or reflection | Suppress an exact retry without another slot or display. Reject a conflicting ID or any returning local export. Keep the original ID reserved. Do not save a second body. Stop if the order or identity cannot be established. |
| Moderation or expiry | Hide and discard affected shared text and pending copies locally. Retain the ID through session end. Refuse all later uses of that ID even when the original bytes are gone. |
| Withdrawal | Stop further serving and discard affected outbound shared text. Keep the export ID reserved. A sender cannot recall a copy already delivered. |
| Exhaustion | Stop new transfers in that direction. No eviction, silent rotation, replay or automatic reinvitation. A hidden article still occupies its slot. |
| Removal, exit or lost session | Discard both directions' shared state. Reject old traffic. Require both sysops to authorize a new generation before sharing future posts. |

The complete export index must cover all locally released articles during
the session, including held or withdrawn ones. After deletion of that index,
a new session must establish fresh origin and generation independently of
the alias. If it cannot exclude old or reflected traffic, leave retrieval off.
A session ID by itself cannot prove the history of a republished article.

Before approval, show both sysops the peer, room, limits, termination rules
and absence of recovery. Tell the author the exact destination, article,
operator visibility, lifetime and limits of withdrawal. Make clear to readers
that shared text can disappear. Anyone who sees text could retain it outside
Faction. Never promise secure erasure or remote recall.

## Why recovery stays off

The [paired-reader review](../research/0067-paired-news-recovery.md) found
that the current reader cannot prove continuity. The owner accepts loss of
shared copies to preserve local control. Only a later explicit owner decision
can permit durable recovery. Neither sysop can authorize it by reinviting.

| Evidence or failure | Consequence for alpha.3 |
| --- | --- |
| [Receipt experiment](../invited-news.md#receipt-recovery-experiment) recovered a pre-commit crash with an external checkpoint. | A crash ends the session here. Discard partial work, even if the old database could be reopened. |
| A committed receipt lost its confirmation, or different histories have equal counts. | Do not guess, skip or retry when continuity is unclear. Restoring one board or both never establishes authority. |
| Position 41 is absent but 42 is visible. | Stop. Do not infer a private post, search old numbers or advance the floor. |
| The experiment retained suppressed text and knew only one local export. | Its deletion and reflection rules cannot serve as the member implementation. Require the complete session index and discard moderated text. |

Under the [decision framework](../research/decision-framework.md), automatic
resume fails the authority and routing requirements G2, G3 and G6. Durable
copies also conflict with the owner's G5 retention limit. The session-only
policy meets those constraints by design. Runtime enforcement remains unknown.
Local operation and classic access stay independent (G4 and G7). This record
adds no packages or assets (G1 and G9) and no extension runtime (G8 does
not apply). No ranking can override the owner's limits. Reversing this
document costs little. Discarded articles cannot be reconstructed from
session state, and a future durable design would need a new privacy review.

## Verification boundary

At [7d1e865](https://github.com/gonz0w/faction-bbs/tree/7d1e865d63f0422625236904a8edabce9081f554)
the [offline checks](../research/0067-paired-news-recovery.md#evidence-and-decision-gates)
passed 17 Rust and five Python cases. The live network test stayed off.
These verify the reference behavior only. Confidence is high in the owner
decision. Protection against cross-session reflection remains unproved.

Before [the two-board rehearsal](https://github.com/gonz0w/faction-bbs/issues/469),
test a disposable pair with all 16 exports in each direction. Moderate one,
withdraw one, reflect each ID, try a seventeenth and interrupt a handoff.
Remove the invitation and restore one board, then both. Require no shared
state on exit, no old display or automatic transfer, unchanged local reading
and a new consented post only after fresh approvals. Stop on any divergence.
Authenticated serving and retrieval, member screens and separately consented
reply mapping still need their own implementation and review.
