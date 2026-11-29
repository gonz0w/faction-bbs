# Main-menu member-device mail handoff

The optional `home_mail` theme action parks an approved shared BBS main menu while
the native client runs its existing local encrypted home-mail console. This is a
narrow connection-bound UI handoff, not authentication, file authority, XMPP SSO
or a generic transport framework. [Member/sysop guide](../docs/main-menu-mail.md).

## Wire and state

A separate namespace preserves the existing `FACTION1`/`native-v1` Files contract.
Old native filters ignore the unknown bounded OSC and retain a readable plain
return prompt. No transfer key, file namespace/grant, home identity, mailbox
credentials or mail metadata appears in the mail control.

| Direction | Exact control |
| --- | --- |
| Board offer | `ESC ] 7770;FACTION-MAIL1;offer BEL` |
| Device park request | `@MAIL1 park NONCE` plus normal line termination |
| Board parked acknowledgement | `ESC ] 7770;FACTION-MAIL1;parked;NONCE BEL` |
| Device return request | `@MAIL1 back NONCE` plus normal line termination |
| Board return acknowledgement | `ESC ] 7770;FACTION-MAIL1;returned;NONCE BEL` |

NONCE is exactly 32 lowercase hexadecimal characters generated from 16 random
bytes on the device. The pure standard-library terminal codec validates bounded
payloads, exact fields/keywords and nonce shape. This framing adds no cryptographic
primitive; SSH and current local BBS authority remain separate prerequisites.

The initial offer uses the same advertisement gate as Files: ANSI presentation or
the existing explicit native compact hint. Ordinary dumb/plain sessions receive
the explanation and Enter/back return without OSC bytes. A plain menu action
retains its Menu context before dispatch, just like the ANSI hotkey path.

The shared state sequence is Menu → MailOffer → MailParked → Menu. Each transition
rechecks current approval, epoch and any roaming provenance through the real core
session. MailOffer accepts one park or a versioned back; plain Enter/back permits
classic recovery. A versioned back from MailOffer echoes its validated fresh nonce
without starting a private view. MailParked accepts only the stored nonce's back.
The return acknowledgement precedes the redraw of the same approved main menu.

A bounded per-connection history retains at most 64 consumed nonces. Reuse across
offers is rejected. Exhaustion refuses a new offer with an explanatory main-menu
return; it does not consume unbounded state or disable ordinary BBS access.
No nonce history is persisted or shared between board connections.

## Device boundary

Remote offers are data. They may only present the fixed local O Open / B Back /
N Local notices choice. Back is the initial Enter default. N changes only the
existing visit-local notice consent: discard typeahead, reset the decoder and
Back selection, then redraw locally. It does not access Remote, unlock a vault,
contact home or consume another park/back exchange.
Open requires deliberate local choice and fresh confirmation, then the matching
parked acknowledgement before the existing hidden device unlock. Missing optional
build/configuration explains and returns. Remote frames cannot supply local paths,
choose a store, unlock, acknowledge or start a home network cycle.

Keep the mail receive boundary ordered: discard every remote text byte preceding
an acknowledgement; retain only post-return board output after validation. Parse
all controls in the read, including malformed or unexpected frames after a valid
reply. A matching reply alone does not excuse an invalid trailing frame. Combined
existing frame/output limits and five-second exchange/drain deadlines still apply.

During the local console, do not pump/render remote data or forward mail keyboard
bytes. On every exit drop the vault, secrets and console terminal guard before
processing board output. Flush typeahead/decoder state and clear the viewport at
transitions. Scrollback is not erased. Keep the existing 120-second non-menu prompt
timeout, session lifetime and bounded PTY backpressure; loss/revocation is reported
without reconnect, retry or an indefinite-pause claim.

## Compatibility and limits

Standalone and inherited adapters explain the native/shared requirement and
return to their menu. They do not impersonate the native console. Default packs,
ordinary client builds and Files/native-v1 behavior remain unchanged. Broad
presence stays Menu. Existing opt-in notice snapshots remain local and stale or
unknown; the default manual path introduces no background work or credential lease.

The main-menu entry and Files share one `VisitMail` for the board connection.
Consent starts off. Opt-in without a snapshot is locked/unknown; successful
explicit console lock may retain only unread, retained and pending counts.
Disabled tracking leaves unread unknown. A cancelled unlock or unsuccessful
console run invalidates the snapshot; declining the local Open confirmation
leaves it unchanged. A recoverable home-cycle error inside a healthy console can
still yield stale local counts on graceful lock. Opt-out clears it, re-enabling
cannot resurrect it, and reconnect resets consent. The
context selects fixed O (main-menu) or E (Files) hints, with inert lines bounded
to 39 cells at the existing 64-history/8-pending limits. L still drops the vault
and returns directly to the BBS main menu; selecting the entry again displays
its local notice. These manual snapshots add no server badge, protocol, schema,
dependency or polling, and Files need not be configured.

No schema, dependency, public listener, provider, file capability or BBS membership
is added. The member still chooses manual mail operations and explicit read
acknowledgements. Attachments, live private chat, broader active-screen access and
online roaming enrollment remain separate issues.

The [source-bound software observations](evidence/main-menu-mail/README.md) retain
actual RED/GREEN variants, host/NetBSD classic and Unicode controls, compatibility,
private I/O checks and the existing Files/SFTP regressions.

The [local notice observations](evidence/menu-mail-notices/README.md) cover the
fixed O/B/N choice and shared visit-local state, with preserved host/NetBSD
sources, controlled captures and explicit evidence limits.

## Experimental presentation and receive ownership

The narrow [experimental ADR amendment](decisions/0081-durable-mail-archive.md#owner-authorized-experimental-receive-lease--2026-11-29)
and [owner decision](https://github.com/gonz0w/faction-bbs/pull/400#issuecomment-7258198129)
authorize the optional thread prototype. They do not qualify a deployment or
change the manual default. The member/sysop opt-ins are documented in the
[guide](../docs/main-menu-mail.md#experimental-fresh-checks-during-a-visit).

An owner configuration boolean `experimental_mail_notices`, default false,
advertises `ESC ] 7770;FACTION-NOTICE1;cap BEL` immediately before an existing
eligible MAIL1 offer. An explicitly enabled client scopes support to that offer.
When leaving it, the client substitutes `@NOTICE1 back NONCE` for its ordinary
Back, whether or not the member consented to fresh checks. This therefore reveals
presentation support, not private watch consent or status. The board reuses the
current approval, state, nonce and 64-nonce history checks and sends:

```text
ESC ] 7770;FACTION-NOTICE1;bound;NONCE BEL
ESC ] 7770;FACTION-MAIL1;returned;NONCE BEL
```

The unchanged MAIL1 acknowledgement precedes the menu. Its existing bounded write
and single five-second receive deadline cover the entire negotiated return; Bound
does not start another budget. A broken advertised exchange fails without a
second fallback command. Default/old clients ignore the capability and use ordinary
Back, so the board sends no slots. An older board advertises nothing and cannot
enable Start. TERM/brand hints do not grant protocol support or private authority.

Only a complete eligible main-menu paint, including a full list-window repaint,
emits `ESC ] 7770;FACTION-NOTICE1;slot;NONCE;SEQUENCE BEL`. The sequence starts at
one, is canonical decimal through `u32::MAX`, and advances strictly by one.
Tokens use the unchanged 32-lowercase-hex shape. A new handoff resets the binding.
ANSI rendering reserves the top row and shifts all normal/grid/detail coordinates;
prototype list windows contain at most nine entries. Save/position/restore controls
survive the client filter. Plain rendering reserves a bounded line before its
prompt. Focus-only redraws, timer ticks, drafts, games and partial input do not
emit or receive a slot.

`Event::Notice` is separate from MAIL1's output-clearing event. The filter validates
version, token, sequence and complete started control tails before applying a
notice-bearing read. Fixed inert ASCII text is inserted at the event position,
preserving surrounding bytes. Deferred events share the existing 32-KiB output
and 24-control limits. No worker/timer writes the TTY, forces a redraw or sends a
private result to SSH.

The trusted foreground console reviews a `ReviewedBinding` only after its normal
unlock. Final consent starts the monotonic lease before two new secret inputs.
It returns an owned `StartRequest`; its foreground vault and terminal guard drop
before the caller creates the worker. The worker creates its own Settings, vault,
native objects and current-thread runtime, rechecking the complete reviewed
transport/home/peer/device binding before home authentication. No live vault,
native session or existing passphrase crosses the thread boundary. Admission is
inactive: Ready must precede a valid negotiated SSH return, which precedes
activation. Admission failure/expiry never activates the home connection.

One `FreshChecks` owner lives outside the board-session loop and survives picker
transitions. Stop requests are nonblocking. Foreground Mail remains excluded until
actual worker completion and reap, then requires a fresh manual unlock. Neither an
error snapshot nor a Stop flag releases the owner slot. Legacy main-menu/Files
notices cannot claim Locked while that owner may still hold keys. Shared process
memory/authority and cooperative cleanup remain explicit limits; no hard erasure
or preemptive termination is promised.

The focused owned fixture uses an actual client loop, private console and worker,
a simulated SSH child, real PTYs and a controlled loopback TLS home. Its causal
gate checks continued board interaction before home progress, generic safe-redraw
presentation, fresh secret routing, manual re-entry and privacy. It is not real
OpenSSH, NetBSD, independent interoperability or production qualification.
