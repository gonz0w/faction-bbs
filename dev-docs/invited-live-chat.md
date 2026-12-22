# One invited live channel

This is the [#466](https://github.com/gonz0w/faction-bbs/issues/466) design for
a **new shared conversation**. The shipping [chat](../docs/local-chat.md)
has local channels only. This design grants no permission to export an
existing channel or open a listener.

## What a member chooses

Suppose Blackout owns a conversation called `#shared` and invites Vault.
Blackout already has a private channel called `#shared`. Vault has a board
channel with the same name. Those are three different destinations.

| Selected destination | Who can see a new line |
| --- | --- |
| Blackout private `#shared` | Members with the local grant and the local sysop |
| Vault local `#shared` | Eligible members of that local channel |
| Shared `#shared`, owned by Blackout, linked with Vault | Joined participants on the two boards, with both operators in the trust boundary |

A member must see the scope, owner, other board and operator visibility
**before joining** and the scope again at the send prompt. Show this in text
even on plain terminals. A local `/join #shared` always stays local. Only
text deliberately submitted to the selected shared destination may cross.
Never scrape history, copy a draft across destinations, redirect a failed
send into local chat or execute remote text as a slash command.

Qualify each handle with the sending board. For example,
`raven@blackout` and `raven@vault` are distinct speakers. Derive the
handle from the current sending session and the board from the authenticated
peer context. Neither a nickname nor text in the body establishes identity.
The sending operator can misrepresent their own members. The receiver must
never let that operator speak for a different board.

## Who decides

For two boards, one owner and one invited subscriber give a clear answer to
who can withdraw an invitation. Joint ownership would need a rule for
conflicting bans and decisions during an outage. A central directory with
authority to enroll boards would add a common dependency. Matching channel
names would expose unrelated conversations.

1. The owning sysop selects a specific peer and a distinct shared channel.
   The other sysop must accept that exact offer. The binding includes owner
   identity, channel identity and subscribing board identity. Display names,
   directory cards and network addresses grant no trust. A different peer
   or channel requires a different offer.
2. Each board checks its own current approval and any channel restrictions
   at join and on use. A member joins for one session. Approval alone,
   a previous join or a role on the other board cannot enroll that session.
   No login, grant, role or credential crosses the link.
3. The owner can close the subscription. The subscriber can withdraw. Either
   sysop can deny local participation or stop accepting traffic. Removing a
   participant invalidates their join. A kick requires a fresh join and a ban
   must prevent it. A shared-channel sanction applies to that conversation
   only. Neither operator acquires authority to change the other's accounts.

A shared line is readable by participating operators. Do not promise recall
of delivered copies, including captures by members. Do not send Who, Lounge
or presence lists, local history, files, article feeds, private messages or
keys. A member can still type sensitive information into a shared line.
[Device-private mail](../docs/online-mail.md) and any
[room publication](../docs/discussion-articles-and-news.md) have separate
authorization paths.

## Failure and delivery rules

- Accept live text only. Use the local limit of 512 UTF-8 bytes for the body.
  Reject empty input, controls and overflow. A transport with less space
  must reject a line it cannot safely encode. Do not truncate it silently.
- Bind a line to one direction and one current subscription and join context.
  Each direction accepts only the next sequence. Reject stale, reflected,
  misdirected, repeated and out-of-order lines without advancing the receiver.
  Never forward a received line again. No transcript, backfill or offline queue
  is needed to reject duplicates.
- On a missing line, do not skip ahead or claim delivery. If ordering cannot
  be restored, stop the exchange. Fail closed on counter exhaustion. A broken
  link invalidates the old exchange. The experiment requires a fresh offer,
  acceptance and joins to resume. Old traffic cannot become new traffic.
- Each side checks its own authority before sending or displaying. Revocation
  stops the next checked action. An authorized transmission already in flight
  cannot be recalled. A disconnected peer cannot guarantee instantaneous
  knowledge of remote revocation. Keep local chat usable throughout.

## Session consent API

The [Rust core](../crates/faction-core/src/shared_chat.rs) keeps shared chat
separate from local channels. `SharedChat::new()` starts disconnected.
The in-memory adapter models one invited conversation and one active member
on each board. It has no listener, persistent transcript or terminal command.

1. The owner's current sysop calls `offer` with the two board instances, their
   labels and the channel. The invited board's current sysop calls `accept`
   with that exact offer. The adapter pins both identities, the labels and
   the channel. Changing any of them requires a new adapter and fresh grants.
2. Each sysop calls `set_eligibility` for their own member. Each side can keep
   up to 256 member policies in memory. Local chat grants and joins confer
   no shared access.
3. Call `preview` for the member's current `ChatLease`. Show `Preview::plain()`
   before requesting consent. For example, the preview for this pair reads
   `Shared #shared | Owner blackout | Invited board vault | Text is visible to participants and both operators`.
   Declining or dropping a preview sends nothing. Only an explicit choice to
   join should call `confirm`. It consumes the preview, rechecks the lease
   and returns an opaque `Join`. Another visit by the same member needs
   its own confirmation.
4. Keep the scope visible when composing. Pass only a deliberately submitted
   body to `send`. Both sides must have joined. The adapter checks the local
   lease and derives the handle from the member and the home from the binding.
   `send` returns an opaque event for handoff. Only `display` on the other
   side can turn it into a checked line for the current recipient. The caller
   must keep that text inert and apply the terminal's normal rendering rules.
5. Call `leave` on shared exit, including when leaving chat for the menu.
   `Board::chat_leave_all` clears local channels and can keep a social lease
   alive. It does not clear the separate shared join. A sysop can use `kick`
   to clear an abandoned slot. A ban prevents fresh consent until lifted.

Leaving, removal or observed loss of local approval invalidates the affected
participation and its in-flight events. Withdrawal or link loss invalidates
both joins. Recovery requires a fresh offer, acceptance and both members'
consent. Reoffering the same destination on the same adapter preserves local
grants and bans. Replacing the adapter drops all in-memory state.

The board references at setup model trusted peer configuration. Sending and
displaying each check only the local database. A sender cannot know about
a remote revocation until the other side observes it. This is separate from
the [verified IRC fixture](verified-irc.md). Neither provides network chat
in a member session. The [consent tests](../crates/faction-core/tests/shared_chat.rs)
exercise this boundary with two temporary boards.

```sh
cargo test --locked --release -p faction-core --test shared_chat
```

## Terminal consent fixture

The [test adapter](../crates/faction-cli/tests/shared_chat_terminal.rs)
connects the [prompt](../crates/faction-pages/src/shared_chat.rs) to two
terminals. The console and service still accept local chat commands only.
This fixture uses one process and two temporary SQLite boards. It opens
no network connection and does not establish peer identity over IRC.

1. Both members start at `chat[#shared]> ` in separate private channels.
   Typing `/join #shared` keeps that destination local.
2. Type `/shared` to see the full scope above. Only a separate, exact `JOIN`
   at `Join shared?> ` confirms it. All other answers decline. A replaced
   invitation invalidates a pending answer.
3. The full scope appears again on entry. At `shared[#shared]> `, each line
   goes only to the shared adapter. A handoff does not prove receipt.
   The recipient sees a checked origin such as `raven@vault`. Plain mode
   holds one test event for `/poll` or an empty line. ANSI mode displays
   incoming text immediately and redraws the bounded editor.
4. Use `/part` to stop sharing. At `chat[choose]> `, only `/local` restores
   local input. Use `/shared` for a fresh preview or `/quit` to close chat.
   Loss of authority on use also stops shared input. The adapter clears
   shared participation on exit even when the social visit continues.

The [PTY driver](../tools/smoke_shared_chat.py) supplies fixture controls
on a separate pipe. One control requests a preview while the ANSI local
editor contains an unsent draft. It is a test action, not a member hotkey.
The ANSI test uses the 40–240 column and 18–100 row limits, checks the
minimum width and closes chat on an undersized display. A continuous
observer on each board checks its own private history across the revisit.

Run the command tests and build the ignored fixture locally.

```sh
cargo test --locked --release -p faction-pages --test shared_chat
cargo test --locked --release -p faction-cli --test shared_chat_terminal
```

Then pass the executable path from Cargo's `Running tests/shared_chat_terminal.rs`
line to `python3 -B tools/smoke_shared_chat.py` as its sole argument.
The driver runs the ignored test once per mode, checks for private markers
and removes the disposable boards. It prints no transcript.

### Independent endpoint terminal fixture

The separate [F1 terminal test](../crates/faction-core/src/shared_chat/independent/tests/terminal.rs)
uses the same command routing with one independent local endpoint and board
per participant. Synthetic checked service lines connect the endpoints within
the test process. The [PTY driver](../tools/smoke_endpoint_chat.py) exercises
plain and ANSI terminals at 40 by 18. Both participants use the same display
handle, with distinct board origins.

The journey checks separate consent, decline, queued and interrupted preview
input, refusal before peer readiness, text in both directions, stalled writes,
departure, revocation, link loss, withdrawal and expiry. It checks local draft
restoration and private markers, then removes the marked disposable boards.
The test explicitly signals transport loss to the other endpoint because that
endpoint cannot observe a remote lease closing by itself.

Build the core unit-test executable and pass its reported path to the driver.

```sh
cargo +1.96.0 test --offline --locked --release -p faction-core --lib shared_chat::
python3 -B tools/smoke_endpoint_chat.py "$CORE_TEST"
```

Set `CORE_TEST` to the unit-test executable reported by Cargo. The ignored
two-terminal test is run by the driver. This proves the injected interaction
with synthetic service assertions. A real service still needs authenticated
peer identity, membership checks and bounded socket scheduling.

## What the experiment can establish

The [earlier in-process model](../crates/faction-core/tests/invited_chat.rs)
uses two independent SQLite boards. It models one joined session per side
and an in-process handoff. Its owner and subscriber are fixed test identities.
They stand in for authenticated boards. Session references stay in the
test process. They are never credentials to transmit. The model can inspect
both boards synchronously and resets the pair on observed approval loss.
A real peer can rely only on its own current state and authenticated claims
from the other side.

The model tracks sent and received sequence numbers in each direction.
A new exchange gets a fresh process-local identifier. The tests can hold
lines in flight, change their order or replay them. The link itself keeps
no queue. This tests ordering and rejection of duplicate events within a
trusted handoff. It cannot detect a malicious peer rewriting a message
before transmission.

| Check | Expected observation |
| --- | --- |
| Invitation only, wrong authority or missing join | No delivery |
| Two approved sessions with equal handles | Both directions work and retain distinct origins |
| Same channel name on both boards | Board and private histories stay separate from shared text |
| Pending account, stale session, removal or loss of approval | No continued participation through the old join |
| Repeated, reflected, misdirected or stale line | No second delivery |
| Link loss and fresh joins | Local chat works, old traffic stays invalid |
| Empty, control-bearing, oversized and boundary text | Invalid input rejected, valid 512-byte input accepted |

Run the focused checks from the repository root.

```sh
cargo test --locked --release -p faction-core --test invited_chat --test chat
```

The reference points are the [local chat contract](decisions/0010-bounded-local-chat.md),
[board session checks](../crates/faction-core/src/lib.rs) and
[local chat implementation](../crates/faction-core/src/chat.rs) at
[alpha.2](https://github.com/gonz0w/faction-bbs/tree/v0.1.0-alpha.2),
reviewed on December 13, 2026. Local chat retains a bounded history. The
separate shared model deliberately keeps none.

The earlier model applies only to its single pair. It does not
implement participant bans, multiple simultaneous members, independent
operators or a terminal interface. Those are design requirements outside
the model. It cannot establish real IRC interoperability, peer identity,
independent failure timing, network resource bounds or terminal behavior.
A wire candidate must demonstrate those properties, including explicit
moderation, no leaking history on reconnect and plain and ANSI scope
indicators. See the [communications boundaries](../docs/modern-sysop-and-communications.md)
and [local approval rules](../docs/security-privacy.md).
