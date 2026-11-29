# ADR 0081: Explicit encrypted archive checkpoints

Status: accepted for optional product implementation, 2026-10-25.
Authority: [#211](https://github.com/gonz0w/faction-bbs/issues/211), following
[ADR 0080](0080-native-home-mail.md) and
[ADR 0078](0078-encrypted-native-checkpoints.md).
This decision defines behavior; it does not declare native acceptance complete or
authorize a deployment, release, public listener or new external service.

## Decision

The following is the original 2026-10-25 decision; the narrow 2026-11-07
amendment below adds a separate mode without changing these manual actions.

Add an explicit manual own-home MAM2 page to the default-off `network-mail` client.
Fetch at most four entries for the already independently verified peer. Require
the matching own archive, query IDs and finishing response before applying any
entry. Keep the existing TLS configuration, one attempt, cooperative deadline and
bounded XML transport. There is no automatic polling or page loop.

Store the archive position inside the encrypted checkpoint using a deliberate
`FACTCP02` to `FACTCP03` inner-format transition. Preserve the outer `FACTVLT2`
encryption/wrappers and unchanged schema-02 encoding. A scoped random epoch and
exact compare-and-swap token bind the saved opaque position to this home and local
device. Unlock accepts both versions without silently upgrading either.

Reuse the native authentication and atomic checkpoint publication boundary. Each
accepted message, native key transition and archive position publish together.
Duplicates advance the position without decrypting again; a known own sent copy
must match retained immutable sent history and never becomes a delivery receipt.
There is no second cursor database or plaintext history file.

Expose local **G** confirmation for the format change and **A** for one page.
In archive-enabled stores, publication, preparation and sending omit presence;
**N** sends pending ciphertext without live receive. **A** alone accepts retained
archive messages. This prevents unsolicited offline pushes from changing native
state outside the saved position. Stores still using schema 02 retain the previous
live synchronization path.

Serialize one standard empty storage hint on every outgoing encrypted message,
including existing schema-02 sends and retries. This requests retention of
bodyless ciphertext while preserving Wire, operation IDs and ciphertext. The home
can still refuse, omit or expire storage. The hint creates no receipt or guarantee.

## Why this boundary

The existing checkpoint already owns private native state, accepted history,
durable ciphertext, recovery quarantine and atomic publication. Extending that
transaction boundary avoids independently advancing a cursor past an uncommitted
message. A plaintext side file or a second database would add coordination and
recovery failure cases without solving authentication.

An explicit inner-format migration makes the new receive semantics and old-client
incompatibility visible. Automatic migration would make merely opening a store
change its compatibility and behavior. Keeping both receive paths active after
migration would permit a live frame to advance native state before the archive
position that later describes it.

One bounded page is sufficient for deliberate offline catch-up within the existing
small retained store. A generic archive synchronizer would require additional
retention, pagination, cancellation, multi-device and background policy. This
change does not adopt those policies or a new protocol/crypto dependency graph.

## Owner-approved amendment — 2026-11-07

The owner [adopted the bounded foreground mode](https://github.com/gonz0w/faction-bbs/issues/355#issuecomment-6709420166)
for [#355](https://github.com/gonz0w/faction-bbs/issues/355) and
[#356](https://github.com/gonz0w/faction-bbs/issues/356). This is a separate,
deliberate attempt on a warm, prepared native session with a current independently
verified peer, archive-enabled vault and nonempty saved cursor. It receives briefly,
or sends exactly one selected retained ordinary-text ciphertext and then receives
briefly. Each attempt requires a fresh home password. Existing Publish, Prepare,
N and A semantics remain unchanged; they remain archive-only after opt-in.

Authenticated live input commits through the existing atomic vault receive path
without changing the cursor, read decisions or pending operations. A later manual
MAM page can recover older retained messages and deduplicate replays. A live arrival
requiring more than 32 skipped older keys is rejected. Neither retention nor detection
of self-consistent server omissions is guaranteed. Routing uses the verified peer and
device; outer addresses and the narrowly qualified own stanza-id metadata grant no
identity, time, cursor or receipt authority. Immutable OMEMO bare addressing and
ciphertext remain unchanged.

The original connection/session and parser limits remain in force. There is no
presence, bulk outbox send, automatic MAM, reconnect, background activity,
credential lease or continuous chat. No new key publication, device enrollment,
crypto, schema, dependency, host service or VM authority follows. Classic and
Unicode private local access, ordinary SSH and feature-off/offline use remain.
The owner playground stays stopped. This amendment defines accepted policy, not
completed implementation or qualification; source-matched tests, review and CI
remain required before the new behavior is claimed as available.

## Consequences

The [member guide](../../docs/archive-mail.md) explains backups, explicit upgrade,
send/receive separation and unavailable positions. The
[technical contract](../native-mail-archive.md) fixes supported protocol shapes,
metadata handling, limits, recovery and per-entry atomicity.

Server delays, archive IDs, counts, ordering and completion flags are untrusted
metadata. They cannot supply authenticated SCE time, enroll an identity or retire
pending work. The client rejects observable query/scope/duplicate mismatches but
cannot prove that opaque server history is complete or globally ordered. A bad
later ciphertext may leave an earlier authenticated entry durably accepted; a
malformed page before fin leaves all entries unapplied.

Existing full-history/outbox, expiry, revocation, history-only recovery and poisoned
handle restrictions apply before cursor advancement, including duplicates. A
backup does not resume active native keys. A fresh device retains history but
requires renewed peer verification and a new archive scope. There is no automatic
cursor reset, skip, history eviction or downgrade.

Acceptance requires separate source-matched host and NetBSD two-home, process-death,
terminal, compatibility and teardown observations. Historical source/record pins
remain unchanged; synthetic validator tests do not constitute runtime evidence.
Complete-build memory and runtime memory are separate observations. No physical
hardware, supported capacity, full protocol conformance or security-audit claim
follows from this decision.

Parent [#90](https://github.com/gonz0w/faction-bbs/issues/90) remains open. Background
private-chat UX is [#99](https://github.com/gonz0w/faction-bbs/issues/99), roaming is
[#91](https://github.com/gonz0w/faction-bbs/issues/91), and attachments are
[#88](https://github.com/gonz0w/faction-bbs/issues/88). Ordinary board operation,
classic access, the stopped owner playground and existing server limits are
unchanged.

## Owner-authorized experimental receive lease — 2026-11-29

The owner [authorized the bounded thread prototype](https://github.com/gonz0w/faction-bbs/pull/400#issuecomment-7258198129)
described in [research 0066](../research/0066-fresh-mail-notifications-proposal.md).
Implementation is scoped to [#401](https://github.com/gonz0w/faction-bbs/issues/401),
[#402](https://github.com/gonz0w/faction-bbs/issues/402) and
[#403](https://github.com/gonz0w/faction-bbs/issues/403). This extends the manual-only
rule solely for an explicitly enabled experimental client/server profile. Existing
manual actions and defaults remain unchanged; this is not production acceptance.

After trusted foreground review of the home and current verified peer, final
consent starts a non-renewable 120-second monotonic authorization period. Fresh
worker unlock and setup consume that period. The foreground vault and terminal
guard must drop before a worker freshly opens its own vault and checks the exact
reviewed identity and complete transport binding. It may connect only after the
same SSH visit's negotiated return is validated. Native objects and sessions stay
inside the one worker; no unsafe cross-thread transfer is permitted.

The worker may reuse its device-local home-password buffer and unlocked state for
at most four serial one-page archive checks within that period. Eligible windows
start at 0, 30, 60 and 90 seconds; at most one attempt starts in each window and
actual starts remain at least 30 seconds apart. Elapsed windows are skipped,
never backfilled. Existing connection, response, XML, stanza, page, history,
outbox and trust limits remain. Authenticated archive entries and their cursor
commit through the existing transaction; partial commits survive later failure.
No send, read acknowledgement, outbox retirement, publication, preparation,
presence, blob fetch, automatic retry or renewal is authorized.

Stop is required on expiry, failure, exhaustion, local Stop, visit departure or
foreground mail entry. The terminal must continue board I/O without a blocking
join. A stopping worker cannot be replaced, and foreground mail must wait for
actual worker completion and vault release before a fresh manual unlock. The
owner accepted cooperative shutdown: synchronous OS/native work can delay cleanup
beyond 120 seconds. Authorization expiry is not a hard erasure guarantee; status
must not claim Locked before actual completion. The thread shares process memory
and authority, and transport/SASL copies do not have a complete erasure guarantee.

Only a coalesced, bounded status snapshot crosses to the native terminal owner.
Private mail counts, consent, content, correspondents, passwords and keys never go to the
BBS. A separate negotiated presentation-only slot may show inert generic status
at an eligible complete main-menu redraw. It grants no unlock, parking or input
authority. Timer activity must not insert output, force redraws or interrupt
drafts, games, partial input or foreground human-idle rules. Unsupported/default
clients and boards retain ordinary operation.

This authorization grants no deployment, new external service, VM fixture,
playground startup, broader resource allowance or production support. Genuine
focused test-first implementation, private evidence retention, separate review
and current required CI remain mandatory. Runtime and native qualification must
be reported separately from this recorded decision.
