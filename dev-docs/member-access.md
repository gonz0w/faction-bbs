# Can members use ordinary clients?

**Partly.** An ordinary SSH terminal already covers local board activity.
Manual file transfer also needs a separate SFTP connection. An
[unmodified newsreader](member-newsreader.md) read one local article in
an isolated trial. Full discussion access, ordinary IRC login and independent
XMPP app interoperability remain unverified.

The [owner's decision](https://github.com/gonz0w/faction-bbs/issues/569)
on 2026-12-26 sets the [product direction](../docs/project.md#member-access-direction).
Defer further dedicated member-terminal work until the whole BBS is complete.
Then reconsider whether any remaining gap warrants a dedicated application.
This changes the assumption in [ADR 0031](decisions/0031-home-identities-and-client-encrypted-mail.md)
that one native terminal must combine board access and home mail. Its
device custody and independent membership requirements still apply. The
[existing client](../docs/native-client.md) remains an optional preview.

## What a member can do

The original assessment used the source and recorded trials at `50b77dd`.
The later slrn results below apply to isolated fixtures.

| Member task | Working path or recorded result | Gap for ordinary clients |
| --- | --- | --- |
| Register, log in and visit a board | [OpenSSH with a TTY](../docs/restricted-ssh.md) reaches the restricted BBS. Registration creates a pending account. The local sysop approves access. | A TTY shell here means the BBS command and menu environment. It grants no OS shell. Each visited board still controls admission. |
| Use board features | The [board guide](../docs/board-guide.md) covers plain and ANSI menus, local community features, help and role-specific controls. | Preserve plain access and feature gates. Host administration remains outside the member session. |
| Enter doors and play games | [Lua doors](../docs/lua-doors.md) accept plain or ANSI input. A separate [classic connector](../docs/classic-game-doors.md) has limited title-specific evidence. | Only enabled doors are available. A new title or host needs its own check. |
| Browse and transfer local files | The [Files lobby and manual SFTP](../docs/file-areas.md) let members select an area and transfer with a scoped grant. | A TTY alone does not transfer the file. Keep the separate restricted SFTP service and current key, approval, area and operation checks. A link grants no access. |
| Read a discussion | The [local room reader](../docs/room-reading.md) pages posts over SSH. The [staged reader](invited-news.md#controlled-session-only-reader) displayed a verified invited receipt. | An ordinary NNTP reader needs a member endpoint that exposes only authorized groups and articles. Fetching or prefetching must not silently advance the BBS read cursor. |
| Post and reply | The [writing desk](../docs/writing-desk.md) supports local posts and replies. A [private handoff](invited-news.md#staged-reply-handoff) delivered one separately approved standalone reply. A [slrn trial](verified-member-news.md#one-bound-followup-with-slrn) traced one current reference to a rejecting fixture. A [private slrn trial](verified-member-news.md#saving-a-bound-followup-locally) saved one bound synthetic reply as a local post. A [private peer trial](verified-member-news.md#delivering-a-separately-approved-followup) delivered one exactly approved synthetic reply after a scripted decision. | A production member endpoint and a human interface for exact sharing consent remain unproved. A local post or reply grants no export permission. |
| Chat | [Local command chat](../docs/local-chat.md) runs over the TTY. [Private IRC trials](verified-irc.md) carried shared text between boards. | There is no member IRC wire server in the local chat implementation. Ordinary IRC login, channel selection, moderation and revocation need a member path. |
| Send private messages | The optional [home-mail client](../docs/online-mail.md) exchanges encrypted text directly with a home. [Archive recovery](../docs/archive-mail.md) is a separate opt-in. | Verify an independent XMPP app in both directions. Live private chat, unread state, history and [encrypted attachments](../docs/private-mail.md) each need evidence. |

## Where the board must enforce policy

**NNTP.** A member reader would talk to its own board. Only the board can
decide which local posts and verified imports it may serve. The
[private pull](decisions/0085-private-pull-evidence.md) in
[#555](invited-news.md#single-response-pull-over-mutual-tls) and
[#566](invited-news.md#staged-reply-handoff)
uses [`X555 PULL`](../crates/faction-core/tests/article_session/single_tls.rs)
between paired boards. Its evidence binds the publisher, destination,
generation, position and article to the connection. Keep those credentials
and checks off the member device. The paired publisher can misstate consent.

Before sharing, show the author the exact post, destination, operator access,
lifetime and withdrawal limits. If the reader cannot do that, leave the post
local. A separate confirmation in the restricted TTY is a candidate to test.
Keep the [session limits](decisions/0083-invited-session-retention.md) of
16 articles per direction and 4096 canonical bytes each. Hide moderated
copies, reserve their IDs and require fresh bilateral invitations and new
consent for future posts after loss. Readers can retain disclosed text.

**IRC.** The [Ergo experiment](verified-irc.md#reading-the-origin) authenticated
board accounts. A member connection must separately bind to a current local
member. Derive the handle from that session and the board from the verified
peer. A nickname, channel role or matching channel name gives no authority.
Keep local channels separate. Require a deliberate [shared join](invited-live-chat.md#what-a-member-chooses)
with the owner, peer and operator visibility shown. Recheck grants on use,
apply kicks and bans, and stop pending output on withdrawal. Test reconnect
without automatic rejoin. The [service trial](verified-irc.md#member-terminal-and-lease-trial)
started with authenticated clients. Normal admission and shutdown remain
[unverified](https://github.com/gonz0w/faction-bbs/issues/560).

**XMPP.** The device connects directly to the home. The
[implemented profile](native-home-mail.md) uses verified TLS, OMEMO 2,
device lists, bundles and verified peer keys. The
[bounded library comparison](research/0054-omemo-interop-netbsd.md) found
a reciprocal reply failure in an unchanged candidate. A corrected library
passing reference checks does not qualify a stock app. Test enrollment,
two-way encrypted messages, an unexpected device, offline recovery and
refusal of plaintext fallback. Keep secrets, decryption and trust prompts on
the device. A home address never grants local membership. The home can
observe routing metadata. Follow the [mail privacy rules](../docs/security-privacy.md#selected-encrypted-mail-and-file-transfer-requirements).

Every adapter must preserve [service limits](architecture.md#invariants-and-evidence)
and local operation during a peer outage. No new listener, dependency or
deployment is selected here.

## Decisions still open

The board needs a way to bind NNTP and IRC sessions to approved local
accounts and to show the scope of a shared action before accepting it.
Decide whether a separate TTY confirmation is acceptable if a client
cannot present that choice. For XMPP, identify a compatible device and
recovery profile before recommending an app. For files, decide whether the
existing manual SFTP step meets the access goal. Keep the current safe paths
available while these questions remain open.

## First interoperability test

[The slrn trial](member-newsreader.md#what-the-reader-displayed) verified
one local article, refusal of posting and another room, and revocation after
selection or header retrieval. The BBS read cursor stayed unchanged. The
private adapter used synthetic credentials over loopback without TLS.
It does not provide a member service.

The later [endpoint verification experiment](verified-member-news.md)
used a separate TLS connector for the same reader and test adapter. The
connector verified an isolated issuer and endpoint address before the reader
sent its synthetic credentials. The reader-to-connector hop used plaintext
on loopback. Neither experiment provides a member service.

The [fresh-profile discovery trial](verified-member-news.md#discovery-from-a-fresh-profile)
then found and opened the authorized group without a preselected subscription.
The [invited receipt trial](verified-member-news.md#invited-receipt-projection)
displayed a synthetic paired-board receipt and its trust and lifetime notices
in the same reader. The receipt came from an offline model, and the test does
not establish a member service or a live board-to-board connection.
The [receiving-board session fixture](verified-member-news.md#receiving-board-member-session)
checks access with a member authenticated on the board holding that receipt.
The [private carrier trial](verified-member-news.md#private-board-carrier-and-member-reader)
then displayed an article delivered between synthetic boards over mutual TLS.
The [idle reader trial](verified-member-news.md#heartbeats-while-the-reader-waits)
kept the receipt during healthy heartbeats and withheld its body after a
silent timeout in a bounded fixture.
The [member input trial](verified-member-news.md#heartbeats-during-member-input)
then serviced the paired sessions while waiting for a complete command.
The [member output trial](verified-member-news.md#heartbeats-during-stalled-member-output)
then exercised bounded writes and withheld an incomplete response after timeout.
The [member TLS handoff assessment](verified-member-news.md#member-tls-handoff-assessment)
found that the existing connector cannot check current authority during a
delayed TLS write.
The [receiving-board TLS trial](verified-member-news.md#incremental-tls-writes-on-the-receiving-board)
stopped an incomplete response on expiry with a verified test client.
It did not connect an ordinary reader to that writer.
The [ordinary reader trial](verified-member-news.md#ordinary-reader-on-one-receiving-board-tls-connection)
then used slrn through a verified client bridge. The receiving board handled
login, discovery and article output over one connection. The local plaintext
hop remains a trust boundary.
The [followup trial](verified-member-news.md#ordinary-reader-followup-to-an-invited-receipt)
observed slrn produce a reference and a quoted draft. The fixture rejected the
submission. Two separate synthetic sessions used the same projected reference
for different source identities, so that reference alone cannot safely select a
source after loss or reinvitation.
The [offline binding test](verified-member-news.md#binding-an-offline-followup-to-a-receipt)
uses a fresh reference and checks the member session and original receipt again
at resolution. The [slrn trial](verified-member-news.md#one-bound-followup-with-slrn)
exercised one display per session. A separate [local acceptance trial](verified-member-news.md#saving-a-bound-followup-locally)
then saved one bound synthetic reply from slrn as a standalone local post.
A [separate scripted decision](verified-member-news.md#separate-consent-for-a-local-followup)
checked one exact sharing offer after local acceptance. A later [private peer trial](verified-member-news.md#delivering-a-separately-approved-followup)
delivered that kind of reply after a scripted decision. A human consent interface
and external peer delivery remain unproved. Sharing still needs separate consent
for the exact reply and destination.
