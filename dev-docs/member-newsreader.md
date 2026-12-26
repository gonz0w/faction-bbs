# Ordinary NNTP reader experiment

This [#570](https://github.com/gonz0w/faction-bbs/issues/570) experiment asks
whether an unmodified interactive reader can retrieve an authorized local
room article through a private, read-only test adapter. It checks member
access separately from the private board-to-board pull described in the
[member access assessment](member-access.md). The adapter and reader are
research fixtures. They do not establish a shipping service or general
client support.

The candidate is slrn 1.0.3, built from the upstream 1.0.3a archive with
S-Lang 2.3.3. Both archives carry GPL-2.0-or-later terms. They are test
inputs and are not included in Faction. The macOS ARM64 build reported the
NNTP backend, static S-Lang, system iconv and libSystem. SSL was disabled.
This configuration is suitable only for the approved isolated loopback
trial. It does not protect credentials on a network.

## What the reader displayed

On macOS 27.3 ARM64, slrn displayed the subject `Faction570Subject`, the
exact per-article From alias and three body lines on a 160×40 PTY. The
middle line began with one dot after NNTP unstuffing. The
[local projection](../crates/faction-core/src/room_article.rs) uses a
synthetic address for this article. It makes no authenticated author claim.
The adapter exposed one article as number 1 in `faction.local.r1`. The
previously read post, a control room and its text stayed outside the view.
Both local posts and the nonzero BBS read cursor were unchanged.

The reader used an isolated subscription file and an ephemeral password
for a disposable local account. The adapter authenticated that account
against a real test board and checked current membership before each data
command. The one-room restriction belongs to the adapter. The board does
not provide a separate per-room read ACL. Only the Python driver listened,
on a fresh IPv4 loopback port for one connection. The Rust child spoke
length-prefixed responses over pipes. No peer credential or private
board-to-board command was needed.

The approved exchange began with a 201 greeting. The observed commands
and status codes, omitting arguments and credentials, were

```text
MODE 201   AUTHINFO USER 381   AUTHINFO PASS 281   POST 440
XOVER 412  XHDR 500            LIST 215            GROUP 211
GROUP 211  HEAD 221            ARTICLE 220
```

The reader probed posting after authentication. The adapter refused it.
The early overview probe had no selected group. The reader continued
after the unsupported header probe and fetched the article by number.

| Other slrn sessions | Result |
| --- | --- |
| Pending and already revoked accounts | Both received 481 at authentication. |
| Revoked after group selection | The repeated group selection received 502 before any article headers. |
| Revoked after a successful HEAD | The subject was already visible. ARTICLE received 502 and the body was withheld. A reader can retain previously delivered headers or text. |
| Another room | GROUP received 411. No article was served. |

All six sessions passed. The driver limits each session to 48 commands,
512 bytes per command including CRLF, 32 KiB per response and 128 KiB of
terminal output. It checks a 15-second interaction deadline, a five-second
adapter frame deadline and two-second socket timeouts. It closes the
connection, reaps both processes, checks that the listener is gone and
removes the private profile. The adapter verifies the local state before
removing its board. Eight Rust checks and six Python checks passed, as
did six existing room article and eight draft tests.

This trial used one seeded group and one client. Group discovery, secure
member transport, multiple concurrent sessions and NetBSD operation still
need proof. Posting and replies need separate checks for identity, exact
text and local authorization. Sharing a local post still requires separate
[destination-specific consent](invited-news.md#offline-reply-consent-experiment).

## Stage the reader

The following steps download and build into a new private directory under
the project target. The hashes matched the Homebrew formula metadata for
[slrn](https://formulae.brew.sh/api/formula/slrn.json) and
[S-Lang](https://formulae.brew.sh/api/formula/s-lang.json). Check both
before extraction. Use a
fresh authorization for any later live listener. No host installation or
existing reader profile is needed.

```sh
set -e
umask 077
R="$PWD/target/issue570-OWNED"
test ! -e "$R"
mkdir -p "$R"
printf '570\n' > "$R/OWNED"
cd "$R"
curl -fsSL https://jedsoft.org/releases/slrn/slrn-1.0.3a.tar.bz2 -o slrn.tar.bz2
curl -fsSL https://www.jedsoft.org/releases/slang/slang-2.3.3.tar.bz2 -o slang.tar.bz2
printf '%s\n' \
  '3ba8a4d549201640f2b82d53fb1bec1250f908052a7983f0061c983c634c2dac  slrn.tar.bz2' \
  'f9145054ae131973c61208ea82486d5dd10e3c5cdad23b7c4a0617743c8f5a18  slang.tar.bz2' \
  | shasum -a 256 -c -
tar -xjf slang.tar.bz2
tar -xjf slrn.tar.bz2
cd "$R/slang-2.3.3"
./configure --prefix="$R/local"
make -C src -j2 static
cd "$R/slrn-1.0.3"
CFLAGS="-O2 -include stdlib.h" ./configure --prefix="$R/local" --disable-nls \
  --with-slanglib="$R/slang-2.3.3/src/objs" \
  --with-slanginc="$R/slang-2.3.3/src"
make -j2
src/objs/slrn --version
```

The first macOS configure attempt used the default compiler flags. Its
`va_copy` probe failed because the probe omitted the declaration of `exit`,
and the subsequent build failed. A fresh extraction built with the shown
compiler flag. The flag supplies the standard header without changing the
upstream source. The staged binary and archives require the retention and
cleanup decision recorded in #570.
The first listener timed out because the uninstalled reader could not find
`slrn.sl`. The driver sets `SLRN_SLANG_DIR` to the upstream macros directory.
No reader source edits or user profile changes were required.

## Exercise the member path

Return to the repository root and keep `R` set to the private directory above. The
[adapter](../tools/member_news/adapter.rs) uses the locked application
libraries. The [terminal driver](../tools/member_news/reader.py) uses the
Python standard library. Run the offline checks first.

```sh
export CARGO_TARGET_DIR="$R/rust"
mkdir "$R/adapter" "$R/test-tmp"
cargo +1.96.0 build --release --locked --offline -j 2 -p faction-core -p faction-articles
D="$CARGO_TARGET_DIR/release"
build_news_fixture() {
  rustc +1.96.0 --edition 2024 -D warnings -O tools/member_news/main.rs \
    -L "dependency=$D/deps" --extern "faction_core=$D/libfaction_core.rlib" \
    --extern "faction_articles=$D/libfaction_articles.rlib" "$@"
}
build_news_fixture --test -o "$R/adapter/check"
MEMBER_NEWS_TEST_ROOT="$R/test-tmp" "$R/adapter/check" --test-threads=1
build_news_fixture -o "$R/adapter/member-news"
python3 -B -m unittest discover -s tools/member_news -p test_reader.py
TMPDIR="$R/test-tmp" cargo +1.96.0 test --release --locked --offline -j 2 \
  -p faction-core --test room_articles --test room_drafts -- --test-threads=1
```

Only with authorization for local loopback, run the interactive cases.

```sh
python3 -B tools/member_news/reader.py --target "$R" --reader "$R/slrn-1.0.3/src/objs/slrn"
```
