# NNTP reader endpoint verification

This [#573](https://github.com/gonz0w/faction-bbs/issues/573) experiment
examines one unmodified interactive reader and an isolated TLS connection to
a test adapter. It extends the earlier [read-only reader trial](member-newsreader.md).
The fixture is research code. It does not provide a member service.

## Reader and trust configuration

The reader is slrn 1.0.3 from the upstream 1.0.3a archive. It uses S-Lang
2.3.3. Both archives have GPL-2.0-or-later terms and are external test inputs.
Their SHA-256 hashes and build commands are in the
[staging instructions](member-newsreader.md#stage-the-reader). Both archive
hashes matched those recorded there. The staged sources contained no JS, TS
or `package.json` files. The macOS ARM64 build reports the NNTP backend,
static S-Lang and disabled SSL. It links the system iconv and libSystem.

The native TLS path in this slrn source is a no-go for this purpose. In
`src/sltcp.c`, the source creates an SSL context and calls `SSL_connect`
without configuring certificate verification or server identity matching.
The tested reader therefore uses a separate Python test connector. Its local
connection to slrn uses plaintext on IPv4 loopback. The experiment depends
on that local boundary being trusted and does not establish protection
against other local processes.

The connector uses an isolated test issuer, requires a valid certificate and
matches the endpoint IP address `127.0.0.1`. It requires TLS 1.2 or later.
The driver generates a second issuer and a certificate for a different name
for denial cases. The member account and its synthetic password are separate
from the board-to-board peer credentials. The driver withholds the NNTP
greeting until verification succeeds. The test uses Python 3.14.7 with
OpenSSL 3.6.3 on macOS 27.3 ARM64. It does not alter system trust.
The driver owns both ends of the TLS connection. It passes the reader's bytes
through that connection before handing commands to the Rust adapter, and
passes the adapter's responses through it before returning them to the reader.

## Observations

All eight isolated cases passed. A trusted, matching endpoint negotiated
TLS 1.3. The reader displayed the subject, projected author and body of the
authorized article. The adapter reported an unchanged BBS read cursor. The
connection carried 196 decoded client bytes and 1195 decoded server bytes.
It returned 221 for HEAD and 220 for ARTICLE. The reader's posting probe
received 440.

The wrong-name certificate failed with verification code 64 and the
untrusted issuer failed with code 20. In both cases the server saw a TLS
failure, and the reader sent zero bytes before the closed connection. There
was no fallback to plaintext NNTP after either failure.

Pending and revoked members received 481 during authentication. Revocation
after group selection returned 502. Revocation after a successful HEAD
returned 502 for ARTICLE and withheld the body. Another room returned 411.
Previously delivered headers remain available to the reader. The driver
verified closed listeners and child processes and removed the profiles,
test boards, keys and trust material. Fifteen Python checks, eight Rust
adapter checks and fourteen room regression tests passed.

## Repeat the experiment

Obtain fresh authorization for disposable staging and local loopback testing.
Use a private disposable directory, the tools listed in the earlier staging
instructions and OpenSSL 3 on `PATH`. From the repository root, follow
[Stage the reader](member-newsreader.md#stage-the-reader), replacing
`issue570-OWNED` with `issue573-OWNED` and the marker value `570` with `573`
before running those commands. Return to the repository root and follow the
offline adapter build and test commands in
[Exercise the member path](member-newsreader.md#exercise-the-member-path),
keeping `R` set to the #573 directory. The Rust adapter and reader profiles are
disposable. Do not use a real reader profile or member credential.

Run the certificate and reader checks before the live trial.

```sh
TMPDIR="$R/test-tmp" python3 -B -m unittest discover -s tools/member_news -p 'test_*.py'
```

After authorization for a local loopback listener, run the interactive trial.

```sh
python3 -B tools/member_news/verified_reader.py --target "$R" --reader "$R/slrn-1.0.3/src/objs/slrn"
```

The driver creates temporary issuers, identities and reader profiles inside
the marked directory. It checks the approved and denied connections and
removes the temporary directories. The owner must also account for staged
archives, build outputs and retained diagnostics under the
[artifact lifecycle](../.agent-temper/docs/reference/artifact-lifecycle.md).

## Scope remaining

This experiment covers one reader and one private test adapter. A supported
member endpoint still needs account binding, concurrent-session behavior,
local authorization and transport design. NetBSD operation remains unproved.
Posting, reply references and explicit sharing consent require separate work.

## Discovery from a fresh profile

The [#575](https://github.com/gonz0w/faction-bbs/issues/575) follow-up used
the same reader, isolated trust and local plaintext boundary to test group
discovery. The prior trial's executed tool bytes are available at commit
[`60eef66`](https://github.com/gonz0w/faction-bbs/tree/60eef66346df9890d60f51a4f3fa7b44dcf207a6/tools/member_news).
The follow-up extended the test adapter and driver. It began without a
subscription file or preselected group.

The approved reader received the authorized group in the active list,
selected it and displayed the exact authorized article. The server returned
an empty subscriptions list. The actual reader sent bare `LIST`. The sanitized
trace records that request as `LIST ACTIVE` after checking its content. Its
successful sequence included `LIST OVERVIEW.FMT` 215, `LIST ACTIVE` 215,
`LIST SUBSCRIPTIONS` 215, `GROUP` 211, `HEAD` 221 and `ARTICLE` 220.
Pending and revoked accounts received 481 during authentication. When
approval was withdrawn after the active list, `LIST SUBSCRIPTIONS` received
502 before group selection. The BBS read cursor remained unchanged.

Offline adapter checks exercised group descriptions and verified that lists
and descriptions excluded the other room. The live reader did not request
descriptions. The first live discovery attempt stalled because the driver's
observation parser retained the CR from a command line. A failing offline
regression reproduced that case. The correction normalized observation only
and kept the wire and adapter bytes intact. The corrected run passed all
twelve isolated cases, including the eight earlier reader regressions.
Eleven Rust adapter checks and eighteen Python checks passed. The driver
verified listener and process teardown and removed temporary profiles, boards,
keys and trust material.

To repeat discovery, obtain fresh staging and loopback authorization. Follow
the [reproduction steps](#repeat-the-experiment) above with `issue575-OWNED`
and marker `575` in place of `issue573-OWNED` and `573`. Run the live command
with `--discover` appended. The same service, NetBSD and posting limits
continue to apply.

## Invited receipt projection

The [#577](https://github.com/gonz0w/faction-bbs/issues/577) fixture joins a
read-only member adapter to the earlier offline paired-board receipt model.
The #575 discovery driver's executed source remains available at commit
[`5ee87b7`](https://github.com/gonz0w/faction-bbs/tree/5ee87b79c3bdc1404223cb369dba24b51aaf9c7b/tools/member_news).
The model transfers one synthetic article through its existing receipt
checks. Its carrier identity and connection facts are injected. It does not
connect live boards or prove an authenticated board-to-board service.

In this trial, the member adapter used a separate board and member account from
the receipt model's receiving board. Both checked local approval before serving
data. The receipt model also checked the current session, local access,
generation, identity and visibility. Its member projection used fixed test
headers for one paired-board origin and a test message ID. It retained the
synthetic receipt body after notices about paired trust, operator visibility,
session-only sharing, disappearing text and the possibility that copies
persist. The private peer evidence and the original author alias stay out of
the member projection. An operator or reader can retain text already delivered.
Losing the session cannot recall it.

The offline Rust run passed 63 tests, with the interactive `serve` entry
ignored. The Python reader checks passed 23 tests. Five separate pipe-only
smoke cases exercised the visible receipt, pending member, hidden receipt,
session expiry after a header and revoked member after a header.

On macOS ARM64, the unmodified slrn 1.0.3 reader with S-Lang 2.3.3 displayed
the paired origin, both notice lines and the exact synthetic body in order.
The driver checked the leading dot after NNTP unstuffing. The reader used the
same verified archives, native SSL disabled and the separate #573 connector.
The approved case negotiated TLS 1.3 and received HEAD 221 and ARTICLE 220.

The pending member received 481 at authentication. A hidden receipt caused
502 on the reader's POST probe. After HEAD 221, the model expired the session
in one case and the adapter revoked the member in another. Both returned
502 for ARTICLE and withheld the body. Headers already delivered could remain in the reader. Local posts and
the nonzero BBS read cursor remained unchanged. All 17 isolated cases passed,
including 12 earlier reader regressions. The driver verified listener closure
and process teardown and removed the temporary profiles, boards, keys and trust.
The receipt came from separate synthetic model boards with controlled time.

## Receiving-board member session

The [#579](https://github.com/gonz0w/faction-bbs/issues/579) fixture tests the
member session on the same receiving board that holds the verified receipt.
The publisher remains a separate synthetic board. The previous #577 executed
sources remain available at commit
[`23cddba`](https://github.com/gonz0w/faction-bbs/tree/23cddba2b0aa91b9786b6994c5ffea505b0e957b/tools/member_news).

Offline tests authenticated the member on the receiving board and passed that
session to the receipt projection. An account on the publisher with the same
handle and synthetic password did not confer access. Pending and revoked
members were denied, as was a stale session after reapproval. An approved
member could read even after the model's original receiving account was
revoked. The tests also covered hidden and expired receipts. The offline run
passed 68 Rust tests, with the interactive `serve` entry ignored, and 23 Python
checks. The fixture uses synthetic boards and injected carrier identity. It
does not establish a production member endpoint or a live board connection.

The authorized macOS ARM64 loopback run passed all 17 reader cases with the
same verified slrn and S-Lang archives and the #573 TLS connector. The
approved case negotiated TLS 1.3. The reader displayed the paired origin,
both trust and retention notices, and the exact synthetic body. Pending
membership received 481 at authentication. A hidden receipt received 502 on
the reader's POST probe. After HEAD 221, session expiry and member revocation
each caused ARTICLE to receive 502 without the body. Previously delivered
headers can remain in the reader. Local posts and the nonzero BBS read cursor
remained unchanged. The driver verified listener and process teardown and
removed the temporary profiles, boards, keys and trust.

To repeat the offline checks, create a fresh private target from the
repository root. Build the model and test adapter in that target.

```sh
set -e
umask 077
mkdir -p "$PWD/target"
R="$PWD/target/issue579-OWNED"
test ! -e "$R"
mkdir -m 700 "$R"
printf '579\n' > "$R/OWNED"
export CARGO_TARGET_DIR="$R/rust"
mkdir "$R/adapter" "$R/test-tmp"
export TMPDIR="$R/test-tmp" MEMBER_NEWS_TEST_ROOT="$R/test-tmp"
cargo +1.96.0 build --release --locked --offline -j 2 -p faction-core -p faction-articles
python3 -B tools/member_news/build_invited.py --target "$R"
"$R/adapter/member-news" --test-threads=1
python3 -B -m unittest discover -s tools/member_news -p 'test_*.py'
```

With fresh authorization for disposable staging and local loopback, follow the
[reader staging instructions](member-newsreader.md#stage-the-reader) in the
same target. Skip the commands that create and mark the target, then run the
archive retrieval and build commands there. Return to the repository root.
The interactive driver can include the invited cases.

```sh
python3 -B tools/member_news/verified_reader.py --target "$R" \
  --reader "$R/slrn-1.0.3/src/objs/slrn" --invited
```

The earlier connector's plaintext local hop and its trusted-device boundary
still apply. Production member retrieval, authenticated board integration,
posting and NetBSD operation remain separate work.

## Private board carrier and member reader

The [#581](https://github.com/gonz0w/faction-bbs/issues/581) fixture stages the
[#555 private pull carrier](../crates/faction-core/tests/article_session/single_tls.rs)
with the receiving-board member adapter. The #579 executed member tools remain
available at [`f1d6624`](https://github.com/gonz0w/faction-bbs/tree/f1d6624c438cdfbfdf88ff11cf7a0a2998fe28c6/tools/member_news).
The #581 executed tools remain available at
[`3f85fe6`](https://github.com/gonz0w/faction-bbs/tree/3f85fe60b85240aa14d10c364c6546fc6436a21e/tools/member_news).
The carrier uses TLS 1.3, pinned test certificates and a connection binding
derived from the TLS exporter. The [bridge](../tools/member_news/link.rs)
checks that the complete received canonical article matches the publisher's
pending article. A fresh synthetic marker binds its body to the reader check.

The fixture uses synthetic boards and test-only identity mappings. It does not
establish a production member endpoint, a deployed board link or NetBSD
operation. The member reader still depends on the trusted local plaintext hop
described above. The offline run passed 70 Rust tests and 28 Python checks.
The interactive `serve` entry was ignored and 14 live cases were filtered out.

On macOS ARM64 with OpenSSL 3.6.3, all 14 carrier cases passed with temporary
identities. All 23 slrn reader cases passed, including 17 earlier regressions.
The live-link reader displayed the paired origin, both notices and the article
containing the fresh marker. HEAD returned 221 and ARTICLE returned 220. Pending
membership returned 481, and a hidden receipt returned 502. After HEAD 221,
member revocation and loss of the publisher connection each withheld ARTICLE
with 502. Failed peer trust produced a 502 greeting with zero member bytes
forwarded. Already delivered headers can remain in the reader.

The reader supplies zero as the time input for transfer and access checks.
The native carrier still advances its clock using monotonic elapsed time.
Separate carrier tests exercise deadlines. The publisher disconnects at a
controlled command boundary. The trial does not establish an autonomous idle
scheduler. The first carrier run passed its tests but the
outer cleanup inventory omitted the expected `restore555` snapshot and restored
board. The temporary tree was removed. A second run passed all 14 cases with
the corrected inventory and verified deletion. The reader run removed its
profiles, boards and test identities, reaped children and closed listeners.

To repeat the offline build and checks, select an existing OpenSSL 3 installation
and create a fresh private target from the repository root.

```sh
set -e
umask 077
mkdir -p "$PWD/target"
R="$PWD/target/issue581-OWNED"
test ! -e "$R"
mkdir -m 700 "$R"
printf '581\n' > "$R/OWNED"
mkdir "$R/adapter" "$R/test-tmp"
export CARGO_TARGET_DIR="$R/rust"
export TMPDIR="$R/test-tmp" MEMBER_NEWS_TEST_ROOT="$R/test-tmp"
export OPENSSL_DIR=/path/to/openssl3
export PATH="$OPENSSL_DIR/bin:$PATH"
cargo +1.96.0 build --release --locked --offline -j 2 -p faction-core -p faction-articles
cargo +1.96.0 build --release --locked --offline -j 2 --manifest-path crates/faction-provider/Cargo.toml -p openssl
python3 -B tools/member_news/build_invited.py --target "$R" --peer-tls
"$R/adapter/member-news" --test-threads=1 --skip '::native::' \
  --skip 'live_receipt_uses_the_verified_transfer_and_observes_publisher_loss' \
  --skip 'untrusted_peer_cannot_create_a_receipt'
python3 -B -m unittest discover -s tools/member_news -p 'test_*.py'
```

After authorization for disposable reader staging and both loopback connections,
run the carrier tests with temporary board identities. The restore case creates
`restore555/snapshot` and `restore555/restored` inside this temporary directory.
The directory and its identities are removed on exit, including after a failure.

```sh
python3 -B - <<'PY'
import os
from pathlib import Path
import subprocess
import sys
import tempfile

sys.path.insert(0, 'tools')
from check_invited_news import credentials

target = Path(os.environ['CARGO_TARGET_DIR']).parent
binary = target / 'adapter/member-news'
with tempfile.TemporaryDirectory(prefix='carrier581-', dir=target) as directory:
    fixture = Path(directory)
    for side in ('owner', 'subscriber'):
        credentials(fixture, side)
    env = dict(os.environ, TMPDIR=directory, PAIRED_PULL_FIXTURES=directory)
    result = subprocess.run([
        binary, '::native::',
        'live_receipt_uses_the_verified_transfer_and_observes_publisher_loss',
        'untrusted_peer_cannot_create_a_receipt', '--test-threads=1'
    ], env=env, capture_output=True, text=True, timeout=120)
    print(result.stdout, end='')
    assert result.returncode == 0 and '14 passed; 0 failed' in result.stdout
    assert {p.name for p in fixture.iterdir()} == {
        'owner.crt', 'owner.key', 'subscriber.crt', 'subscriber.key', 'restore555'}
    assert {p.name for p in (fixture / 'restore555').iterdir()} == {'snapshot', 'restored'}
assert not fixture.exists()
PY
```

Follow the [reader staging instructions](member-newsreader.md#stage-the-reader)
in the same target. Skip creation and marking of the existing target. Return to
the repository root, ensure OpenSSL 3 is on `PATH`, and run the reader cases.

```sh
python3 -B tools/member_news/verified_reader.py --target "$R" \
  --reader "$R/slrn-1.0.3/src/objs/slrn" --peer-tls
```

## Heartbeats while the reader waits

The [#583](https://github.com/gonz0w/faction-bbs/issues/583) trial extends the
private carrier fixture. Its executed member tools are preserved at
[`ea2f4b5`](https://github.com/gonz0w/faction-bbs/tree/ea2f4b530b3cf8babbdc6a678ce9172ad957f2f9/tools/member_news).
After slrn received HEAD 221, the driver held member
input while one controller serviced both synthetic board endpoints. The
controller polled their monotonic clocks every 20 milliseconds for a bounded
16-second interval. The member driver separately measured its own wait and
checked that no reader command arrived before input resumed.

On macOS ARM64 with OpenSSL 3.6.3, the healthy case sent authenticated
challenges in both directions at approximately 5, 10 and 15 seconds on each
session clock. Each accepted response set its deadline to the corresponding
challenge send time plus 15 seconds. After a measured 16,006 milliseconds of
reader waiting, ARTICLE returned 220. slrn displayed the same transferred
article, origin and notices.

In a separate case, the fixture withheld both board reads without sending EOF.
The session deadlines remained at 15,000 milliseconds. Both boards had discarded
their session state when observed at 15,014 milliseconds on their respective
session clocks. The member driver resumed input after a measured 16,015
milliseconds from its own wait start. ARTICLE then returned 502. The different
clocks start at different points, so these figures are not a single timeline.
Local posts and the read cursor remained unchanged. All 25 reader cases and
14 carrier cases passed. The temporary identities, profiles and boards were
removed, children were reaped and listeners were closed.

The deterministic offline tests inject times around the five- and 15-second
boundaries. The live trial uses elapsed monotonic time. Its bounded controller
does not establish an independently scheduled production service. It does
not establish NetBSD operation, independent hosts or a deployed member
endpoint. The trusted local plaintext reader hop still applies.

To repeat the offline checks, follow the private target and build instructions
in the preceding section with `issue583-OWNED` and marker `583`. Replace
`--peer-tls` with `--idle` in the `build_invited.py` command. Run the same
offline test and Python commands.

With fresh authorization for reader staging and both loopback connections,
use the preceding carrier test with the same #583 target, then follow the
[reader staging instructions](member-newsreader.md#stage-the-reader). Skip
the commands that create and mark the existing target. Return to the
repository root and run the reader trial.

```sh
python3 -B tools/member_news/verified_reader.py --target "$R" \
  --reader "$R/slrn-1.0.3/src/objs/slrn" --idle
```

## Heartbeats during member input

The [#585](https://github.com/gonz0w/faction-bbs/issues/585) fixture services
both board sessions while it waits for member input. Its executed member tools
are preserved at [`ede2930`](https://github.com/gonz0w/faction-bbs/tree/ede2930480691a153f54e903c00e844fbbb952ac/tools/member_news).
The three new cases use a
private Unix socket pair for the adapter input. The adapter checks the board
sessions around each bounded read, including while a command is incomplete.
It retains the 512-byte command limit, sets a 20-millisecond read timeout
and checks a 40-second trial limit in the input loop. This check cannot
interrupt a blocked output write.

On macOS ARM64 with OpenSSL 3.6.3, slrn 1.0.3 and S-Lang 2.3.3, an early
ARTICLE returned 220 in less than one measured millisecond after HEAD. In the
healthy wait case, ARTICLE returned 220 after 16,003 milliseconds and slrn
displayed the transferred article and notices. Both boards sent authenticated
challenges at 5,007, 10,012 and 15,019 milliseconds on their session clocks.
Each accepted response advanced its deadline from the challenge send time.

For the silent case, the driver received slrn's complete ARTICLE command
through the member TLS connector. It then sent only `ART` to the adapter and
held the remainder. The adapter sent private control frames to confirm receipt
of the prefix and both session discards. These frames stayed within the test
driver. The fixture withheld both board reads without EOF. Both boards reported
discard at 15,019 milliseconds on their session clocks before the driver sent
the remainder. ARTICLE then returned 502. The driver measured a 14,966
millisecond prefix hold. Its clock and the session clocks have different start
points, so those values do not form one timeline. The split was injected after
TLS and does not establish that slrn fragments commands this way.

All 28 reader cases and 14 carrier cases passed. Local posts and the read cursor
stayed intact. Temporary identities, profiles and boards were removed, children
were reaped and listeners were closed. The deterministic offline checks use
injected time to cover early input, incomplete commands across deadlines,
command bounds and EOF. The live trial uses monotonic elapsed time in one
bounded controller. It does not establish a production service, independent
hosts or NetBSD operation. The trusted local plaintext reader hop remains.

To repeat the offline checks, follow the private target and build instructions
in [Private board carrier and member reader](#private-board-carrier-and-member-reader)
with `issue585-OWNED` and marker `585`. Replace `--peer-tls` with
`--member-input` in the `build_invited.py` command. Run the same offline test
and Python commands.

With fresh authorization for reader staging and both loopback connections,
use the preceding carrier test with the #585 target, then follow the
[reader staging instructions](member-newsreader.md#stage-the-reader). Skip
creation and marking of the existing target. Return to the repository root and
run the reader trial.

```sh
python3 -B tools/member_news/verified_reader.py --target "$R" \
  --reader "$R/slrn-1.0.3/src/objs/slrn" --member-input
```

## Heartbeats during stalled member output

The [#587](https://github.com/gonz0w/faction-bbs/issues/587) fixture uses a
private duplex Unix socket between the adapter and test driver. The adapter
limits pending output to 32,768 bytes and attempts writes in chunks of at most
256 bytes. It checks board session and member authority around write attempts.
The test injects `WouldBlock` after the response length line and the first four
ARTICLE response bytes. Retries use a 20-millisecond wait and a bounded attempt
count. The fixture checks a 40-second trial limit while it services the boards.

On macOS ARM64 with OpenSSL 3.6.3, slrn 1.0.3 and S-Lang 2.3.3, the healthy
case sent authenticated challenges on both session clocks at 5,008, 10,010
and 15,022 milliseconds. The injected stall lasted 16,005 milliseconds. The
driver waited 16,027 milliseconds and received all 619 ARTICLE response bytes
once. It passed the complete response through the member TLS connector, and
slrn displayed the transferred article and notices.

In the silent case, the fixture withheld both board reads. It observed session
discard at 15,009 milliseconds for the publisher and 15,008 milliseconds for
the receiver. The injected stall lasted 14,681 milliseconds and the driver
waited 14,706 milliseconds. The adapter sent the separate length line and only
the four response bytes `220 ` to the private driver before closing the write
side. The driver buffered the incomplete frame and forwarded none of it through
the member TLS connector to slrn. Session and driver clocks have different
start points. Bytes handed to a real downstream recipient could not be recalled.

All 30 reader cases and 14 carrier cases passed. Local posts and the read cursor
stayed intact. Temporary identities, profiles and boards were removed, children
were reaped and listeners were closed. Offline tests used scripted writes and
injected time to check partial progress, local approval, closure and bounds.
The live test injected `WouldBlock` in the adapter's writer. It did not measure a
full TLS send buffer. The bounded controller runs both synthetic boards in one
process and does not establish a production service, independent hosts or
NetBSD operation. The trusted local plaintext reader hop remains.

To repeat the offline checks, follow the private target and build instructions
in [Private board carrier and member reader](#private-board-carrier-and-member-reader)
with `issue587-OWNED` and marker `587`. Replace `--peer-tls` with
`--member-output` in the `build_invited.py` command. Run the same offline test
and Python commands.

With fresh authorization for reader staging and both loopback connections,
use the preceding carrier test with the #587 target, then follow the
[reader staging instructions](member-newsreader.md#stage-the-reader). Skip
creation and marking of the existing target. Return to the repository root and
run the reader trial.

```sh
python3 -B tools/member_news/verified_reader.py --target "$R" \
  --reader "$R/slrn-1.0.3/src/objs/slrn" --member-output
```

## Member TLS handoff assessment

The [#590](https://github.com/gonz0w/faction-bbs/issues/590) source review
found a no-go for the existing connector. It cannot check current member and
board authority during a delayed member TLS write. The reviewed tools are
preserved at [revision `72d0920`](https://github.com/gonz0w/faction-bbs/tree/72d09205e591503253f4e9f12ffb8b65505228c1/tools/member_news).

The [adapter](../tools/member_news/adapter.rs) checks the board session,
member approval and receipt projection around writes to its private socket.
The [reader driver](../tools/member_news/reader.py) buffers the complete frame
before passing its own copy to the connector. The [connector](../tools/member_news/tunnel.py)
accepts bytes without a member or receipt authority handle. It calls the
server TLS `sendall`, reads the same length from the TLS client, then calls
`sendall` on the reader socket. The [test driver](../tools/member_news/verified_reader.py)
checks the adapter report after the interaction. A later session discard
therefore cannot cancel a frame already held by the connector. Bytes already
accepted by TLS or delivered to a recipient cannot be recalled.

The adapter can continue servicing board heartbeats in its own process while
the driver waits. A successful server write tells the driver that TLS accepted
the response. Only the matching client read confirms receipt at that endpoint.
Neither step proves that slrn displayed it. The connector's socket timeout
bounds waiting but cannot enforce the [session deadline](decisions/0085-private-pull-evidence.md#loss-and-restore)
or communicate a change in local approval.

The preceding #587 live trial injected a stall in the adapter's private writer.
Its silent case stopped after four response bytes reached the driver and
forwarded no incomplete frame to member TLS. It did not observe a stalled
member TLS write. For #590, offline calls to the unchanged connector used mock
server, client and reader endpoints and an 18-byte synthetic frame. After
simulated source withdrawal and clearing the original buffer, a copied frame
still reached the mock reader when all 18 bytes were accepted. Mock acceptance
of zero or four bytes followed by a timeout made no reader call. Both cases
left `server_bytes` at zero. A short client read also prevented reader
forwarding, and a mock reader timeout after a complete client read left the
counter at zero. The counter records completed forwarding, so it cannot report
how many bytes TLS accepted before an error.

All 45 existing Python checks passed. The mock observations did not use a
real TLS connection, revoke a board member or measure network backpressure.
They created no sockets, profiles, processes or credentials. A live expiry
trial was not run because the current connector has no authority interface to
enforce the required check. A future design could place incremental TLS writes
with the current member and receipt state, then stop pending writes when that
authority is lost. Such a design needs its own review and tests. The current
fixture does not establish a production member service or NetBSD operation.

## Incremental TLS writes on the receiving board

In [#593](https://github.com/gonz0w/faction-bbs/issues/593), a single staged
Rust controller held the receiving board's member session, verified receipt
and pending NNTP response together. This allowed the board to stop an
unfinished response after loss of authority. The [trial](../tools/member_news/member_tls.rs)
used a separate TLS 1.3 client that checked the test issuer and loopback IP.
Login, group selection and article request were local fixture calls. Only
the response crossed the member TLS connection. The paired boards used the
existing mutual TLS carrier and separate identities.

Before each attempt, including retries, the controller services both board
deadlines, checks approval and compares a fresh projection with the entire
pending response. It holds at most 32,768 response bytes in the pending
buffer. After the four-byte status prefix each write offers at most 256
bytes. On a retry the allocation, offset, length and contents stay fixed.
The trial permits up to 2,048 attempts over 25 seconds, sleeping 20 ms
between blocked attempts. Other TLS errors stop the trial. The board drops
an unfinished stream without another TLS operation. See OpenSSL 3.6
[write warnings](https://docs.openssl.org/3.6/man3/SSL_write/) and
[retry rules](https://docs.openssl.org/3.6/man3/SSL_get_error/).

### What crossed the connection

On macOS ARM64 with Rust 1.96.0, openssl crate 0.10.81 and OpenSSL 3.6.3,
the test injected WouldBlock **below** OpenSSL after the prefix. The TLS
writes, retries, board heartbeat exchanges and client reads were real.
The harness did not fill a kernel send buffer. It read the client after the
writer closed and compared the exact bytes with the accepted prefix.

| Condition | WANT_WRITE results | Successful TLS write bytes | Client bytes | Pending at stop |
| --- | ---: | ---: | ---: | ---: |
| Release after 16 seconds with healthy peers | 693 | 619 | 619 | 0 |
| Withhold board reads and keep the write blocked | 643 | 4 | 4 | 615 |

In the healthy case each board renewed its deadline three times and the
client observed a clean TLS close. In the silent case both boards discarded
the session at 15,009 ms on their respective clocks. The client saw only
`220 ` and transport truncation. The 615 bytes include the unfinished write.
A retry result alone cannot establish how much a peer received. No caller
can recall bytes already released. Both cases preserved two local posts
and the member's unread cursor at 1.

The first live run stopped on the aborted client's unexpected SYSCALL
result with no error cause. The corrected check also requires raw TCP EOF
for that case. A timeout or a truncated healthy response fails. An earlier
offline retry exposed a backward test clock. The projection now uses the
last checked instant when no new sample is supplied. Offline cases cover
member revocation, hiding the receipt, changed response bytes, expiry and
stable retry arguments.

The 84 offline Rust cases, 46 Python checks and 14 carrier cases passed.
The 30 existing slrn cases passed separately on the earlier adapter build
with the original projection clock and Python connector. Those controls
do not establish slrn compatibility with the new writer. An integrated
reader must still authenticate, submit commands and handle truncation on
this same connection. Independent service operation, a consented reply and
the two-board NetBSD rehearsal remain unproved.

### Repeat the bounded trial

Use the [private build instructions](#private-board-carrier-and-member-reader)
with a new `issue593-OWNED` target, marker `593` and `--member-tls` in place
of `--peer-tls`. Run the offline checks there. Only after fresh loopback
authorization, run the carrier checks there and the following from the
repository root. The driver removes the identities and verifies that the
board directories disappeared. The separate slrn control uses the
[#587 instructions](#heartbeats-during-stalled-member-output) and its own
marked target and reader staging approval.

```sh
python3 -B - <<'PY'
import os, sys, subprocess, tempfile
from pathlib import Path
sys.path[:0] = ['tools', 'tools/member_news']
from check_invited_news import credentials
from news_tls import certificate_set

target = Path(os.environ['CARGO_TARGET_DIR']).parent
assert (target / 'OWNED').read_bytes() == b'593\n'
with tempfile.TemporaryDirectory(dir=target, prefix='member593-') as tmp:
    root = Path(tmp)
    for name in ('member', 'boards', 'data'):
        (root / name).mkdir(mode=0o700)
    certificate_set(root / 'member')
    for side in ('owner', 'subscriber'):
        credentials(root / 'boards', side)
    env = dict(os.environ, MEMBER_TLS_FIXTURES=str(root / 'member'),
               PAIRED_PULL_FIXTURES=str(root / 'boards'),
               MEMBER_NEWS_TEST_ROOT=str(root / 'data'), TMPDIR=str(root / 'data'))
    subprocess.run([target / 'adapter/member-news', '--ignored', '--nocapture',
                    '--test-threads=1', 'verified_member_delivery_and_expiry'],
                   env=env, check=True, timeout=70)
    assert not list((root / 'data').iterdir())
assert not root.exists()
PY
```

## Ordinary reader on one receiving-board TLS connection

In [#599](https://github.com/gonz0w/faction-bbs/issues/599), an unmodified
slrn reader discovered the invited group and displayed one approved article.
The [Rust receiver](../tools/member_news/reader_tls.rs) accepted the login,
processed the commands and sent the article on the **same** TLS 1.3 connection.
The board that authenticated the member also held the receipt and checked the
pending response before each write. The [client bridge](../tools/member_news/reader_tls.py)
verified the issuer and loopback IP before forwarding commands. It buffered
each bounded reply on the reader side until complete. The slrn connection to
that bridge still requires trusted local plaintext loopback.

The staged server allows one connection, at most 48 commands of up to 512
bytes including CRLF, and 12 seconds for the command phase. It refuses a
separate body-only path. A short or unfinished control write ends the trial.
For the article, the server moves the response into the
[incremental writer](#incremental-tls-writes-on-the-receiving-board) and
uses its existing retry bounds. A stalled response cannot be completed by
a separate server relay after the board drops the session.

### Four fresh reader profiles

On macOS ARM64, the trial used the same pinned slrn and S-Lang sources,
Rust 1.96.0 and OpenSSL 3.6.3 as the earlier controls. A certificate with
the wrong address failed verification before any reader bytes crossed the
link. A pending member reached authentication and received 481 without
discovering a room. For the two approved cases, slrn started without a
subscription file, authenticated, received a read-only refusal for its POST
probe, listed the one permitted group, selected it and fetched the header.

| Article outcome | TLS write retries | Accepted by server TLS | Received by client | Forwarded to slrn |
| --- | ---: | ---: | ---: | ---: |
| Healthy board heartbeats | 677 | 619 bytes | 619 bytes | One complete response |
| Silent board link | 635 | 4 bytes | 4 bytes | Zero article bytes |

The healthy article took 16,020 ms from request to complete client response.
The PTY showed the origin, subject, both notices, one unique transfer marker
and the expected text including the leading dot. Protocol byte counts do
not measure terminal rendering. With board reads withheld, both endpoints
discarded their sessions at 15,011 ms on their own clocks. The client saw
only the status prefix `220 ` and an abrupt TLS end after 14,961 ms of
waiting for the article. The earlier header remained visible. No partial
article reached the reader. Local posts and the nonzero cursor stayed intact.

The TLS exchanges and terminal observations were real. The transport
injected backpressure after the prefix, and the controller simulated
silence by withholding peer reads. The boards shared one process. These
results do not establish independent NetBSD services, posting or reply
consent, a safe untrusted local hop, or recall of disclosed bytes.

### Repeat the ordinary reader trial

Follow the [private build steps](#private-board-carrier-and-member-reader)
with `issue599-OWNED`, marker `599` and `--reader-tls` instead of `--peer-tls`.
Run the same offline commands. With fresh private loopback and staging
approval, run the carrier checks and [incremental control](#repeat-the-bounded-trial)
using the 599 marker in the target check. Stage the
[unmodified reader](member-newsreader.md#stage-the-reader) inside
`$R/legacy` using that directory as the build root. Keep the outer
`R` for the command below, run from the repository root.

```sh
python3 -B tools/member_news/reader_tls.py --target "$R" \
  --reader "$R/legacy/slrn-1.0.3/src/objs/slrn"
```

The driver checks child exit and listener closure, removes test identities
and fresh profiles, and verifies board cleanup. Retain only sanitized results
and source evidence under the issue's storage decision.

## Ordinary reader followup to an invited receipt

In [#601](https://github.com/gonz0w/faction-bbs/issues/601), the same staged
slrn and S-Lang sources ran with a fresh profile on macOS ARM64. The receiving
board authenticated the synthetic member and held a synthetic receipt delivered
over the private board carrier. A verified client bridge carried the reader's
commands over one TLS 1.3 member connection. The reader-to-bridge hop remained
local plaintext. This was a disposable trial with a rejecting sink.

After authentication, slrn sent `POST`. The fixture replied `340`, and slrn
sent an empty terminator. The fixture rejected that probe with `441`. The reader
then discovered the group and fetched the header and article. A controller
selected the followup and confirmed the prompts. The original editor draft
contained `Newsgroups: faction.local.r1`, a reply subject and a `References`
header with the projected Message-ID. It also quoted both notices, the transfer
marker and the first article line. The controlled editor retained the headers
and replaced the quoted body with synthetic reply text before submission.

The deliberate submission was a second `POST` followed by `340`, the bounded
article and `441`. The terminal displayed the rejection and the controller
selected Cancel. No repost arrived during the subsequent observation. The
fixture discarded the submission, preserved local posts and the read cursor,
and checked that the receiver's outgoing export count stayed at zero. The
reader, board and test identities were removed or stopped, and the listeners
were closed. The trial did not attempt delivery or establish a posting service.

Zero exports alone would allow a pending grant. In the
[endpoint model](../crates/faction-core/tests/article_session/endpoint.rs),
each direction starts with no pending grant. Only `Endpoint::stage` sets one
by calling `consent_article`. [Receipt setup](../tools/member_news/invited.rs)
stages the original on the publisher only. The receiving board has no call
to stage or consent on the submission path. It compares the bytes and discards
them. This no-grant finding comes from source inspection.

The [fixture](../tools/member_news/followup.rs) checks current approval, receipt
visibility and the expected source while receiving the bounded submission.
It accepts at most 48 commands, 512 bytes per line and 4096 submission bytes,
with a 25-second command deadline. The live driver supplies zero to the
[native clock](../crates/faction-core/tests/article_session/single_tls.rs),
which still counts elapsed time. Separate offline tests exercise expiry, revoked access,
hidden receipts, malformed input and the absence of reverse exports. They do
not demonstrate a live expiry during submission.

Two independent synthetic sessions projected the same
`<receipt577@member.faction.invalid>` reference for different source identities.
An ordinary `References` header alone therefore cannot safely identify a source
after loss or reinvitation. Local acceptance needs a current, unambiguous binding
to the receipt and member authority. Sharing needs the author's separate consent
for the exact post, destination, operator access, lifetime and withdrawal limits.
A reader may keep its own draft or already displayed text. This trial does not
prove a safe untrusted local hop, independent NetBSD services or consented reply
delivery.

The initial live run failed during reader teardown. The next reached rejection
but failed to recognize slrn's retry prompt. An offline reproduction with the
staged S-Lang library exposed the terminal character-set reset in that prompt.
The corrected check retained the rejection and menu assertions and completed
the live trial. The [issue discussion](https://github.com/gonz0w/faction-bbs/issues/601)
records both failures and the correction.

### Repeat the followup trial

Follow the [private build steps](#private-board-carrier-and-member-reader) with
`issue601-OWNED`, marker `601` and `--followup` in place of `--peer-tls`.
Run the offline checks there. With authorization for disposable staging and both
private loopbacks, stage the [unmodified reader](member-newsreader.md#stage-the-reader)
inside `$R/legacy` using that directory as the build root. Keep the outer `R`
and run the following from the repository root.

```sh
python3 -B tools/member_news/reader_tls.py --target "$R" \
  --reader "$R/legacy/slrn-1.0.3/src/objs/slrn" --followup
```

The driver verifies the rejection and teardown of its temporary identities,
profiles, boards, children and listeners. Retain sanitized evidence and dispose
of the marked build target according to the issue's storage decision.

## Binding an offline followup to a receipt

[#603](https://github.com/gonz0w/faction-bbs/issues/603) tests one outstanding
display in an [offline fixture](../tools/member_news/binding.rs). It reproduces
the earlier collision between different sources. For a visible receipt and an
approved member, the fixture creates a fresh random Message-ID and keeps its
association with the original receipt generation and source in memory. The
projected article contains the new reference, while the source identity stays
private. The mapping borrows that receipt and the exact authenticated member
session. Resolution consumes the mapping on either acceptance or refusal.

The fixture rechecks member access, receipt visibility and the session deadline
when it resolves a single reference for the expected group. Tests refuse an
ambiguous or different reference, another group or member, a new login, expired
or stopped sessions, revoked access, and an observed withdrawal. The withdrawal
case explicitly hides the receiving receipt after withdrawing at the publisher.
The test does not establish how a live receiver learns of withdrawal.

An earlier candidate kept only a reference to the receipt slot. A test renewed
the invitation on the same boards while the member stayed logged in and placed
a different source in that slot. The old draft then resolved to the new source.
The corrected fixture also checks the original generation and source identity.
It rejects the old draft in that test. Local posts and the read cursor remain
unchanged, and the tests check pending grants and export counts around the
experiment. The original publisher's export already existed to create the
synthetic receipt.

This result covers the offline model and one outstanding display. At this stage,
an ordinary reader still needed a consistent Message-ID across discovery, header
and article requests, together with a safe lifecycle for multiple displays and
reconnects. The fixture accepts no post and creates no sharing consent. Separate
consent for the exact reply and destination remains necessary before sharing.

### Repeat the offline binding checks

Follow the [offline build steps](#invited-receipt-projection) with
`issue603-OWNED` and marker `603`. Add `--binding` to the
`build_invited.py` command. Run the staged test binary and Python tests as
shown. The fixture uses synthetic local boards and does not require a reader
or private loopback. Dispose of the marked target according to the issue's
storage decision.

## One bound followup with slrn

[#605](https://github.com/gonz0w/faction-bbs/issues/605) exercised the #603
binding with unmodified slrn 1.0.3 and S-Lang 2.3.3 on macOS ARM64. Each
case used a fresh reader profile, a synthetic invited receipt transferred over
the private board carrier and one verified TLS 1.3 member connection. The hop
from slrn to the local TLS connector remained plaintext. The reader displayed
the transferred article and its notices.

In each of three sessions, the fixture rejected slrn's initial empty `POST`
probe. The same opaque Message-ID appeared in the `HEAD` and `ARTICLE` status
and header, and in slrn's editor draft. The deliberate followup reached a
rejecting sink. For the current session its submitted reference resolved to the
bound receipt. A controlled editor substituted the first session's reference
in the second session, where it did not resolve. In the third session the
fixture revoked member access after receiving the submission and before
resolution, and the reference did not resolve. Each session used a different
alias. The sink rejected every submission, and slrn displayed the rejection
before the controller selected Cancel.

The fixture checked the expected member, group, source and current visibility
at resolution. It consumed the mapping on either outcome. Offline checks cover
additional wrong-member, wrong-group, ambiguous-reference, expiry, withdrawal,
reinvitation and new-login cases. The receiving board's posts and read cursor
stayed unchanged, and its outgoing export count stayed zero. The test checked
pending grants in the model. The boards, profiles and temporary identities
were removed, the children were reaped, and both listeners closed.

This trial covers one outstanding display per session. Multiple displays,
independent NetBSD services and a safe untrusted local reader hop remain
unproved. It accepts no post and provides no consent to share a reply. Separate
consent for the exact reply and destination remains necessary before sharing.

### Repeat the bound reader trial

Follow the [private build steps](#private-board-carrier-and-member-reader) with
`issue605-OWNED`, marker `605` and `--bound-reader` in place of `--peer-tls`.
Run the offline and native board controls described there. With authorization
for disposable staging and both private loopbacks, stage the
[unmodified reader](member-newsreader.md#stage-the-reader) inside `$R/legacy`
using that directory as the build root. Keep the outer `R` and run this command
from the repository root.

```sh
python3 -B tools/member_news/reader_tls.py --target "$R" \
  --reader "$R/legacy/slrn-1.0.3/src/objs/slrn" --bound-reader
```

The driver checks all three cases and teardown. Retain sanitized evidence and
dispose of the marked build target according to the issue's storage decision.

## Saving a bound followup locally

[#607](https://github.com/gonz0w/faction-bbs/issues/607) tests a separate
[local acceptance fixture](../tools/member_news/local_followup.rs) for one
synthetic invited receipt. Offline tests resolve the current reference and save
one standalone post through the receiving board API as the authenticated member.
They check its room, subject and unquoted body, a new local identity, no remote
parent or references, and an unchanged read cursor. The earlier local posts
remain intact. The receiving endpoint has no pending sharing grant or outgoing
export for the reply.

The offline fixture rejects an empty probe, malformed or ambiguous input, a
stale reference, replay, revoked access, a hidden or expired receipt and a new
login without an additional write. The binding and rejecting-reader controls
also passed.

On macOS ARM64 with OpenSSL 3.6.3, unmodified slrn 1.0.3 and S-Lang 2.3.3,
the private trial used verified member TLS and a synthetic board transfer.
Both reader archive hashes matched their pins. All 14 native board controls
passed. In each of three reader sessions the fixture rejected slrn's initial
empty probe with `441`. For the current reference, it saved the reply locally
before returning `240 saved locally only`. The terminal displayed
`Posting...done.` after its status redraw. The receiving board contained three
posts, compared with its two-post starting state.

A controlled editor substituted the first session's reference in the stale
case. In the third case the fixture revoked access after the submission and
before resolution. Both received `441`, the controller selected Cancel, and
each retained the two-post baseline. All cases preserved the read cursor and
had no pending grant or outgoing export for the reply. Profiles, board data
and temporary identities were removed, children were reaped, and listeners
closed.

The first two live attempts each reached `240` but the driver failed to
recognize the terminal success message. An offline reproduction with the pinned
S-Lang library exposed incremental redraws across the confirmation prompt and
posting status. The corrected check reconstructs the complete displayed message
and preserves negative cursor-position controls. The final three-case trial
passed. The [issue discussion](https://github.com/gonz0w/faction-bbs/issues/607)
records the failed attempts and correction.

This fixture does not provide a production member endpoint, general news
posting, remote threading or sharing. A separate choice and consent for the
exact reply and destination remain necessary before export.

### Repeat the local followup checks

Follow the [private build steps](#private-board-carrier-and-member-reader) with
`issue607-OWNED`, marker `607` and `--local-followup` in place of `--peer-tls`.
Run the offline checks there. The native board controls and the following slrn
trial require fresh authorization for disposable staging and private loopbacks.
Stage the [unmodified reader](member-newsreader.md#stage-the-reader) inside
`$R/legacy` using that directory as the build root. Keep the outer `R` and run
this command from the repository root.

```sh
python3 -B tools/member_news/reader_tls.py --target "$R" \
  --reader "$R/legacy/slrn-1.0.3/src/objs/slrn" --local-followup
```

Retain sanitized evidence and dispose of the marked target according to the
issue's storage decision. A later live run needs its own result and teardown
record.

## Separate consent for a local followup

[#609](https://github.com/gonz0w/faction-bbs/issues/609) tested a separate
scripted author decision after the #607 local post. On macOS ARM64, the
private trial used unmodified slrn 1.0.3 and S-Lang 2.3.3 from the pinned,
verified archives. The 14 native board controls passed. In all four sessions the
board rejected the initial empty probe with `441` and saved the deliberate
followup locally before returning `240`. The reader displayed `Posting...done.`

After local acceptance, a separate `XPREVIEW` exchange used the same verified
member TLS connection. The trial checked an in-memory author view containing
the complete canonical outgoing article, its decoded reply, the local post,
room, peer label and public identity, operator visibility, session limits and
withdrawal limits. A scripted author supplied `SHARE` or Enter. No person made
the decision and slrn did not display a consent interface.

The approval case returned `250` after the fixture verified that the granted
bytes matched the preview, withdrew the grant and checked that it could not be
reused. Cancellation, a substituted destination and access revoked after the
answer but before the decision each returned `450`. Every case retained the
three local posts and the unchanged read cursor, with no outgoing export.
The profiles, boards and temporary identities were removed, children were reaped,
and listeners closed.

This trial exercises a controlled decision and local verification. It does not
establish peer delivery, a production member service, a human consent interface
or NetBSD operation. A member still needs a separate way to review and approve
the exact reply, destination, operator access, lifetime and withdrawal limits.

### Repeat the reply consent trial

Follow the [private build steps](#private-board-carrier-and-member-reader) with
`issue609-OWNED`, marker `609` and `--reply-consent` in place of `--peer-tls`.
Run the offline and native board controls described there. With authorization
for disposable staging and both private loopbacks, stage the
[unmodified reader](member-newsreader.md#stage-the-reader) inside `$R/legacy`
using that directory as the build root. Keep the outer `R` and run this command
from the repository root.

```sh
python3 -B tools/member_news/reader_tls.py --target "$R" \
  --reader "$R/legacy/slrn-1.0.3/src/objs/slrn" --reply-consent
```

Retain sanitized evidence and dispose of the marked build target according to
the issue's storage decision. Record the result and teardown for any later run.


## Delivering a separately approved followup

[#611](https://github.com/gonz0w/faction-bbs/issues/611) tested one synthetic
followup between disposable boards on macOS. All six sessions used the pinned,
unmodified slrn 1.0.3 and S-Lang 2.3.3 reader. The empty posting probe was
rejected, and slrn received `240` and confirmed the local post before a separate
scripted author decision. In the approval case, the invited peer pulled the
exact canonical preview once over the reverse mutual TLS connection. The complete
reply became visible at that peer. The trial did not import the source text or
create a remote thread.

Cancellation, a substituted destination and revoked access produced no export.
In two interrupted transfers the fixture withdrew the reply or hid its source
after the first fragment. Each stopped on the next fragment, with one reserved
export and no visible reply. The boards kept their local content and read cursors,
including the locally accepted reply. All 14 native board controls passed.
Profiles and boards were removed, children were reaped and listeners closed.

The decision was scripted, and both boards were private synthetic fixtures.
This result does not establish a human consent interface, persistent import,
external delivery, a production service or NetBSD operation. A local post alone
grants no sharing permission.

### Repeat the peer reply trial

Follow the [private build steps](#private-board-carrier-and-member-reader) with
`issue611-OWNED`, marker `611` and `--deliver-reply` in place of `--peer-tls`.
Run the offline and native board controls described there. With authorization
for disposable staging and both private loopbacks, stage the
[unmodified reader](member-newsreader.md#stage-the-reader) inside `$R/legacy`
using that directory as the build root. Keep the outer `R` and run this command
from the repository root.

```sh
python3 -B tools/member_news/reader_tls.py --target "$R" \
  --reader "$R/legacy/slrn-1.0.3/src/objs/slrn" --deliver-reply
```

Retain sanitized evidence and dispose of the marked target according to the
issue's storage decision. Record the result and teardown for any later run.
