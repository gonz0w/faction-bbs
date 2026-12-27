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
