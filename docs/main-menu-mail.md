# Encrypted home mail from the main menu

A sysop can add an optional **Encrypted home mail** action to a custom main menu.
The shared BBS offers a handoff to your native client; your own device opens and
decrypts the inbox. You do not need to enter Files, and the board does not need
file areas or its transfer service enabled.

## Member flow

Configure the optional native client's [home-mail paths](picker-home-mail.md) and
[encrypted home mail](online-mail.md). Select the sysop's displayed mail hotkey or
use arrows and Enter. In the native client's local view, choose **O: Open**,
**B: Back** or **N: Local notices**. Enter initially chooses Back. Open asks for
a fresh local confirmation and hidden checkpoint unlock.
An offer from the board alone cannot unlock a store or contact your home.

Use the existing local inbox/history, compose and explicit acknowledgement actions.
Opening, listing or viewing mail never silently marks it read. **Lock and exit**
locks the store before returning to the same BBS main menu. Cancel and a home
outage also return when the board connection remains valid. Every new mail entry
requires another deliberate confirmation and unlock.

During the private view the client does not render board output or send your mail
keyboard input to the board. Bodies, senders, subjects, unread counts, home account
credentials and mail keys remain on your device. The board can observe its menu
selection and connection timing; this is not traffic-analysis protection. Broad
Who presence remains generic Menu, without mail activity or private details.

The client clears the viewport and drops queued input at each boundary; it does
not erase terminal scrollback. Existing buffers/backpressure and the server's
120-second non-menu prompt timeout still apply. A timed-out, disconnected or
revoked board cannot be resumed. The client reports the lost visit rather than
redialing or retrying a request automatically. Mail itself remains independent of
visited-board approval; the handoff grants no mail or BBS identity.

## Classic and unconfigured clients

Ordinary SSH and older native clients see a readable explanation and an Enter/back
return. A new native client without the optional mail build or local home paths
explains that locally and returns safely. Standalone/local and inherited terminal
adapters provide an explanatory main-menu return; they do not perform the shared
native handoff or decrypt private mail on the server.

Existing [parked Files mail](local-unread-mail.md) and Files/SFTP controls remain
available through their current workflow. The default manual action adds no background
refresh, cached unlock, automatic acknowledgement, private live chat or encrypted
attachments.
It does not intercept a room draft, game, chat, transfer or terminal probe.

## Local notices

**N** turns notices on or off and redraws the local choice. It does not unlock
mail, prompt for a password, contact your home or start another board exchange.
After a toggle, Enter chooses Back again and queued input is discarded.

Notices start off for each board visit. When enabled, they first show **LOCKED**
and **unread unknown**. A successful explicit mail lock can retain only unread,
retained-history and pending-ciphertext counts. Unread remains unknown when local
read tracking is disabled. Snapshots are labelled **stale local snapshot**; they
do not represent a fresh or complete home inbox. A cancelled unlock or unsuccessful
console run clears the snapshot and leaves unread unknown. Declining the Open
confirmation leaves it unchanged. A home refresh can fail while the unlocked local
store remains healthy; a later graceful lock can still leave stale local counts.

**L: Lock and exit** still returns directly to the BBS main menu. Select the mail
entry again to see the retained local snapshot. The main-menu entry and Files use
one visit-local notice setting and snapshot: the main-menu hint uses **O** to open,
and Files uses **E**. Turning notices off clears the snapshot. Turning them on
again shows unknown until another successful explicit lock. Reconnecting starts
with notices off. No sender, subject, body or count is sent to the board.

## Sysop configuration

Add an entry to a valid owner-managed [theme pack](theme-packs.md), using a key not
already used by that pack:

```toml
[[menu]]
action = "home_mail"
key = "M"
label = "Encrypted home mail"
description = "Open mail on your device"
```

This is one entry to add to a complete valid menu, not a standalone theme file.
Existing required actions, entry counts, layout, ownership and validation rules
still apply. Default packs do not add or reserve a mail key. Seasonal colors/art
continue to use the same base command map. The label does not grant approval,
enable file areas or configure a member's home account.

The handoff has a bounded budget of 64 consumed nonces per board connection.
Exhaustion leaves ordinary BBS use available and explains that a new mail handoff
is unavailable on that visit. Invalid/replayed/out-of-state controls fail closed.
The [wire contract](../dev-docs/main-menu-mail.md) documents its exact scope.

## Experimental fresh checks during a visit

The separately enabled prototype can check your verified home while you continue
the same BBS visit. It is off by default and has no production or NetBSD runtime
qualification claim. Use a `network-mail` client with configured home-mail paths:

```sh
faction-client --boards /absolute/private/boards.toml --experimental-fresh-mail
```

The option works only with `--boards`. It cannot enable standalone mail or a
direct `--profile` visit, and it is not saved in a profile or catalog.
The sysop must also opt in through the existing owner-managed shared-service
configuration:

```toml
experimental_mail_notices = true
```

The configuration default is false. Existing example configurations stay off.
This enables a presentation handoff, not permission to unlock or check your mail.
An older board keeps manual mail available and explains why Start is unavailable.

Open Mail from the supported main-menu handoff and unlock the foreground console
normally. **Z: Start fresh checks** appears only inside that unlocked local view.
Review the actual home, verified peer/device and disclosed limits. Type `start`
for final consent, then enter a fresh worker checkpoint passphrase and fresh home
password through hidden input. The nonrenewing 120-second clock starts at that
consent; password entry and setup consume its budget. The foreground vault locks
before a worker independently unlocks and checks the reviewed binding. The board
stays parked through admission. Network checks activate only after the validated
return to that same connection.

One worker can start at most four serial one-page archive checks. It retains
unlocked keys and the home password in this process, and authenticated results can
advance the encrypted archive cursor automatically. No send, read receipt,
presence, key publication, attachment retrieval or automatic renewal is included.
Earlier accepted entries remain if a later entry fails. These checks cannot prove
that the home inbox or history is complete.

Generic local status appears only at complete main-menu redraws. It can report
newly retained mail, unknown unread state, a stale result, an error or stopping.
It includes no body, correspondent or count, and sends no private status or
consent back to the board. Drafts, games and partial input receive no timer overlay;
a notice can remain unseen until a safe redraw. **N: Local notices** remains the
separate stale-snapshot control and does not start or stop fresh checks.

While a worker exists, **Ctrl-] then N** requests Stop silently. Without a worker
those bytes retain their usual passthrough behavior. **Ctrl-] then B**, doubled
Ctrl-], and other chords keep their existing behavior. Opening foreground Mail,
leaving a board, expiry or an error also requests Stop. The owner stays alive
across the board picker until the worker actually completes and is reaped.

Stop is cooperative: blocked OS/native work can retain keys and the password
beyond 120 seconds. **Stopping** or **lock unconfirmed** does not mean **Locked**.
Foreground Mail remains unavailable until actual completion, then asks for a new
manual unlock. You can continue ordinary board use while stopping. Home failure
does not redial either connection or start a replacement worker.
