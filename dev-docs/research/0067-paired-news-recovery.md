# Can a paired news reader resume an invited room?

**Decision for [#514](https://github.com/gonz0w/faction-bbs/issues/514), 2026-12-22.**
Keep automatic resume disabled. After a disconnect, the current reader
cannot prove which publication is next. After a restore, it also cannot
prove which receipts the local board has already accepted. Stop the affected
subscription and leave ordinary local reading, posting and unread state alone.

This completes the source review for one private pair, one room and one
generation. The project owner retains adoption and retention decisions.
The review stops at the first missing authority. It introduces no protocol,
service, migration or change to [profile v2](../../docs/article-profile.md).

## Three different positions

Suppose the receiver has committed through position 40. It requests article
41 and gets `423`. Later it sees article 42. Is it safe to move to 42?

| Value | Who controls it | What the reader can infer |
| --- | --- | --- |
| Local post ID | The publishing board | Its [invitation](../../crates/faction-core/src/article_consent.rs) records the last local post as a floor. Later posts still need individual grants. An unshared post produces no publication and must leave no visible gap or marker about private activity. |
| NNTP article number | The server for a particular newsgroup | Numbers follow arrival order. A server may leave holes. A lookup can fail after group selection. A new server may use different numbers. |
| Receipt position | In [#509](../invited-news.md#receipt-recovery-experiment), the test caller | The ledger requires exactly 41 after 40. It has no source of positions outside the test. A visible 42 cannot authorize skipping 41. |

The answer is **stop at 40**. No observation here distinguishes an unused
number from a removed or expired publication. An unshared local post must
never be inferred from either. A falling high water mark can follow ordinary
removal. An unchanged range does not prove that the same group and generation
survived a restore. On inconsistent numbering, a reset, a changed binding
or uncertain continuity, stop and report the missing range locally without
disclosing text. Never search older articles or select a public fallback.

These are limits of [RFC 3977 §6](https://www.rfc-editor.org/rfc/rfc3977.html#section-6),
[GROUP](https://www.rfc-editor.org/rfc/rfc3977.html#section-6.1.1.2),
[LISTGROUP](https://www.rfc-editor.org/rfc/rfc3977.html#section-6.1.2.2)
and [numbered ARTICLE](https://www.rfc-editor.org/rfc/rfc3977.html#section-6.2.1.2).
GROUP reports an estimate and water marks. Even LISTGROUP describes only the
articles present at selection. A 423 response gives no reason for the absence.
[Message-ID](https://www.rfc-editor.org/rfc/rfc5536.html#section-3.1.3)
identifies an article. It carries no grant, subscription epoch or receipt
order. Both specifications were checked on 2026-12-22.

## What the current pair can establish

The [#101 fixture](../../tools/check_invited_news.py) serves only
`ARTICLE 1` for `faction.invited`. It can fetch the same snapshot twice
and deny further access after removal. Its offer check expects
`owner.invalid` or `subscriber.invalid` in Message-ID and Path.
[#473](../invited-news.md#local-consent-api) uses `origin.invalid` on
both boards, with a fresh alias for each preview. An exact retry under a
current grant preserves the ID and bytes. A later preview of the same post
can have another ID. Rewriting the headers would change the consented bytes.

The [ledger](../../crates/faction-core/tests/article_recovery/ledger.rs)
compares canonical bytes and positions for one configured source. It can
reject reflection of one known export. It has no complete list of local
exports, authenticated reader or independent durable checkpoint. Two equally
long histories with different first receipts defeated a count and suppression
mask alone. A fresh revision distinguished those histories when the test
supplied the correct external checkpoint. Restoring both copies together
to an older state remains unresolved.

## Conditions for a future reader

The following are review criteria for a candidate. No candidate meets them yet.

1. Both sysops must authorize the pair, room, fresh generation and starting
   point after existing history. Bind the verified remote identity to that
   configuration on every connection. Reject an unknown starting point.
   The local opaque invitation cannot serve as a shared generation by itself.
2. Only the publisher can attest order among its authorized publications to
   this peer. Require a stable mapping from each position to the original ID
   and exact bytes. Recheck the current author, room, grant and moderation
   before every handoff. A missing grant stops retries. Do not mint an ID to
   fill a hole or expose the ID of a private post.
3. Only the receiving board can authorize its committed progress. A single
   local writer must check the current binding, preceding checkpoint and
   exact next position. Record the receipt and its new revision together.
   Require a durable, independently current record of that revision before
   exposing progress. If the two records disagree, freeze reception.
   A remote claim of delivery cannot advance the local checkpoint.
4. Before serving any local export, retain its ID in a bounded local index
   covering every export that could return, including prior generations.
   Reject a match even with different bytes. Never re-export an import.
   If the index is incomplete, lost or full, stop affected transfers. A new
   invitation cannot repair missing evidence or restore old grants.

| Interruption or change | Publisher | Receiver |
| --- | --- | --- |
| Disconnect before commit | Recheck authorization for the same offer. | Discard partial bytes. After rollback, accept only an authorized retry at the proven next position. |
| Commit completed, confirmation lost | Preserve the retry identity while still authorized. | With matching independent evidence, suppress the exact retry. Stop on changed bytes, another position or an uncertain commit. |
| Crash between receipt commit and checkpoint update, or stale restore | Do not skip ahead or issue replacement history. | Stop on missing or conflicting authority. Require independent reconciliation before resuming. Never recreate an empty ledger to continue. |
| Local suppression or author withdrawal | A hold or withdrawal stops further serving. | Keep suppressed IDs effective. Withdrawal cannot recall existing copies. Neither event authorizes backfill. |
| Removal and reinvitation | Stop serving, invalidate the old generation and require new grants. | Stop in-flight work, reject delayed input and require a fresh agreed floor. Preserve reflection and replay evidence across any permitted transition. |

## Evidence and decision gates

At [edb082c](https://github.com/gonz0w/faction-bbs/tree/edb082cdd6a85b260a04b87ab8d7f24438c0c911)
the offline host run passed six consent, six invited-news, five recovery and
five Python reader cases. The [recovery test](../../crates/faction-core/tests/article_recovery.rs)
exited a child after flushing uncommitted pages. Reopening recovered the first
receipt and admitted the second once. Sixteen receipts used 54,096 wire bytes
and 81,920 database bytes excluding the journal. The test refused entry 17.
No live server, NetBSD run, power-loss test or durable authority was involved.

```sh
cargo +1.96.0 test --release --offline --locked -p faction-core --test article_recovery --test invited_news --test article_consent -- --nocapture
python3 -B -m unittest discover -s tools -p test_check_invited_news.py
```

Under the [decision framework](decision-framework.md), compare by the ability
to preserve consent, prove continuity and keep local rooms usable. Missing
authority rules out adoption before any performance ranking.

| Option | Gate assessment |
| --- | --- |
| Resume from NNTP numbers or the last Message-ID | Fails G2, G3 and G6. Neither proves the current grant, subscription or local receipt position. G5 remains unknown for retained data. |
| Use the isolated ledger with supplied positions | G2, G3, G5 and G6 remain unknown for a deployed reader. Test inputs supply the missing authority. |
| Keep retrieval disabled on uncertainty | Passes G2, G3, G5 and G6 for this decision. No uncertain transfer occurs. Local access continues. |

All three comparisons assume optional retrieval outside the local session
(G4 and G7 pass for the unchanged local path). G1 and G9 pass for this
prose-only review with no new dependency. G8 is inapplicable because no
extension runtime is under consideration. Confidence is high in the current
no-go from the source and examples. The weakest assumption is that an
independent checkpoint could survive a joint restore. No such authority has
been demonstrated.

Deferral costs no migration. Adoption would create copies that a sender
cannot recall. Before adoption the owner must decide who holds the
independent recovery record and how long to retain received text, seen IDs
and export IDs after suppression and removal. The experimental limits do
not set that policy.

Reopen the decision when a candidate can run a **two-history restore test**.
Use one disposable pair with the same floor and two different first receipts.
Interrupt on each side of commit, restore one side and then both, remove and
reinvite, and reflect each local export. Require either one exact authorized
receipt or a visible stop, with no replay, missing-range advance or local
cursor change. Discard the candidate on silent divergence. Even a pass
leaves authenticated serving and retrieval, member reading, separately
consented replies and the [integrated rehearsal](https://github.com/gonz0w/faction-bbs/issues/469)
to be proved.
