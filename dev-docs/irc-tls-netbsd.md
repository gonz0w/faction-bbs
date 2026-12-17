# Bounded TLS on NetBSD ARM64

**Decision for [#485](https://github.com/gonz0w/faction-bbs/issues/485), 17 December 2026.**
Proceed to a separately reviewed socket experiment. Keep the service local.
One client and one synthetic server drove TLS 1.3 over memory in a disposable
NetBSD 11.0 ARM64 guest. All 12 [native tests](../tools/irc_tls_probe/native/tests.rs)
and 12 [controlled tests](../tools/irc_tls_probe/tests.rs) passed at 1 GiB.
No board, live IRC connection or production credential participated.

## What held

- The [native adapter](../tools/irc_tls_probe/native/lib.rs) used a fresh
  private trust store, peer verification, depth four, SNI and DNS checking.
  Session caching, tickets and early data were off. The correct root and
  `chat.test` worked. The wrong root failed even with the correct root in
  `SSL_CERT_FILE`. A wrong name on a valid chain failed with hostname mismatch.
  Submission before authentication failed. Neither rejection wrote application
  bytes.
- Short BIO transfers delivered a single 512-byte payload without replay.
  The client encountered 48 write retries in the fragmented round trip.
  Retries kept the same boxed bytes, address and length. A separate native
  handshake exercise produced `WANT_WRITE` from a read and `WANT_READ` from
  a write. This direct stream exercise bypassed the authenticated write
  queue. It did not demonstrate post-handshake control traffic.
- One eligible turn made one native call. A stalled client made no calls
  for 999 consecutive turns without readiness. Injected monotonic time
  stopped connection and pending write at their original five-second limits.
  Cancellation and loss of authority after partial ciphertext stopped
  further calls. The fixture deliberately discarded the pending line.
- Both test leaves verified offline. The normal leaf was 423 DER bytes.
  The 110,641-byte leaf produced OpenSSL's `excessive message size` during
  the handshake. The [default certificate list limit](https://docs.openssl.org/3.5/man3/SSL_CTX_set_max_cert_list/)
  is 102,400 bytes. This is one oversize observation. Verification depth
  cannot substitute for a chain byte limit. A separate CLI check
  used four and five intermediate CAs with the same leaf request and root. Both passed `openssl verify` with `-verify_depth 5`. With
  `-verify_depth 4` only the four-intermediate leaf passed. The fifth
  triggered error 22. The Rust handshake did not test deep chains.

## Resource observations

The [transport ceilings](irc-transport.md#hard-stops-for-a-prototype) apply
per endpoint. The adapter counts both directions together, with 4,096 bytes
per turn. The controlled case exhausted that allowance. Each endpoint
reserved two 8,192-byte queues limited to 8,192 live bytes combined, an
8,703-byte receive vector and one 512-byte write slot. These fixture buffers
exclude TLS state and temporary copies.

The following maxima come from the three instrumented pairs during the
untraced suite. Bytes are underlying transfers. Time covers the native call
inside an eligible turn. Client and server each got their own turn.

| Case | Calls per side | Most bytes in one turn, client / server | Slowest call in µs, client / server |
| --- | ---: | ---: | ---: |
| Fragmented submission | 205 | 55 / 48 | 63.250 / 108.500 |
| Reverse submission | 138 | 534 / 534 | 55.833 / 93.167 |
| Oversize rejection | 77 | 251 / 465 | 61.792 / 181.333 |

A separate untraced run of the fragmented test alone reached 130.166 µs
client and 294.375 µs server. NetBSD `time -l` reported 0.01 seconds elapsed
for the suite and 0.00 for each CPU column at its display precision.
[Maximum resident set size](https://man.netbsd.org/NetBSD-11.0/getrusage.2)
was 10,244 KiB for the suite and 8,760 KiB for the single case. Those values
include the test runner and both endpoints. They do not predict per-member
cost or a worst-case pause.

A separate `ktrace -i -t cw` run of the fragmented case showed one test
worker, nine successful file opens reusing descriptor 3 and nine closes.
There was one zero-timeout poll, runner thread waits, no socket and no
child process. The fixture created no additional helper for TLS. File and
provider initialization can still block. There is no evidence yet that the
service can add a socket under its 64-descriptor limit or meet the 10 ms
poll schedule under contention.

### Native allocation requests

The guest allocator rejected `utrace:true`. Exit statistics aborted two
stock utility trials during symbol lookup. We stopped using those options.
For each case below, a separate guest GDB 15.1 run recorded sizes at entry
to the private library's allocation functions from `main` to normal exit.
Both tests passed. The ARM feature probe relies on signal delivery during
library initialization. The first debugger attempt stopped there and supplied
no data. We passed the signal to the library during startup and restored
normal stops at `main`.

| Case | Function | Requests | Total bytes requested | Largest request |
| --- | --- | ---: | ---: | ---: |
| Fragmented | CRYPTO_malloc | 14,976 | 1,268,929 | 32,832 |
| Fragmented | CRYPTO_realloc | 232 | 140,513 | 21,848 |
| Oversize | CRYPTO_malloc | 13,741 | 3,273,009 | 179,144 |
| Oversize | CRYPTO_realloc | 247 | 655,489 | 295,044 |

These are cumulative entry counts and requested sizes across both peers,
including certificate preparation and parsing. Resizes may overlap other
calls. No peak live heap, client-only attribution or timing follows from
these profiles. A small per-turn transport budget does not bound native
allocation requests.

## Inputs and reproduction

Use a fresh isolated guest with restricted networking, one loopback admin
forward, inherited board startup disabled, two CPUs and 2 GiB for compilation.
Use temporary private storage and an unprivileged build account. Keep the base
3.5.7 libraries unchanged. Transfer only reviewed inputs and compare hashes
on both sides. Never reuse the test keys.

| Input | SHA-256 |
| --- | --- |
| [OpenSSL 3.5.10](https://openssl-library.org/source/) | `809c73022dfbda5dc7c6c6908cb838d59cbbace61c02f4e6b5cbf0b3c456ca03` |
| perl-5.44.0nb2.tgz | `a8ed6b70c1ac6091fe331dd9f863e0c4dd40d9113a0adaac424d984b9d6c8188` |
| gmake-4.4.1.tgz | `10c443ae98b8031cc6a2541763d1feae0bc3a6e4c682d2166a66bee0d15a6969` |
| Installed opensslv.h | `d63e0e328616e5c799426073a7ff1bba3bd4d8bf26066760e50caf1f05af9802` |
| Installed libssl.so.3 | `6f1aa2fd858b09adf7219a76687a5c0cd317609c86955555f5d65965bf6adaeb` |
| Installed libcrypto.so.3 | `2318adc9f24fd536f9bee43b78507c4281877dd493eb879877fab9e5c83fa2ff` |
| Test binary | `e0e2b0cdfb17d058620514cbdd384ff4465ab4b8e7d87430ea1e274e3b58d601` |

Output hashes identify this run only. The release signature validated under
primary key `B146647E45A7B33947AB226B2A2C87D161692D40` from the OpenSSL
download page. Check current patch status again before reuse. The two
[NetBSD packages](https://cdn.netbsd.org/pub/pkgsrc/packages/NetBSD/aarch64/11.0/All/)
matched the index sizes and the second official HTTPS endpoint at
`ftp.netbsd.org`. This comparison did not verify a package signature.
Both used base libraries. Inspect package scripts and file lists before
installing in the guest. A restrictive unpack umask hid libperl from the
build user. Reinstalling the two packages with normal package umask 022
fixed the lookup. Use 077 for test work.

Preserve OpenSSL's Apache-2.0 terms, Perl's GPLv2 or Artistic terms and
GNU make's GPLv3 terms. No native input is distributed here. The archived
build inputs had no prohibited JS/TS filenames or Node manifests. We
repeated the [Rust inventory checks](irc-tls-qualification.md#reproducing-the-rust-selection)
with Rust 1.96.0 and verified identical selected features for all 17 crates
on the guest. No vendoring, bindgen, new FFI or external CI action was used.

### Build and run

Use the linked standalone manifest, matching lock and offline registry in
`tree` under the private working directory. Copy [lib.rs](../tools/irc_tls_probe/native/lib.rs)
and [tests.rs](../tools/irc_tls_probe/native/tests.rs) to `tree/src/` and the frozen
[adapter](../tools/irc_tls_probe/mod.rs) and its sibling `tests.rs` to
`tree/src/controlled/`. Extract the verified OpenSSL release beside `tree`.
Include the guest package binaries on `PATH`. The build used NetBSD GCC 12.5.0 and the following settings.

```sh
set -eu
umask 077
root=$PWD
mkdir fixtures empty
(
  cd openssl-3.5.10
  perl ./Configure BSD-aarch64 --prefix="$root/prefix" --openssldir="$root/prefix/etc" \
    --libdir=lib shared no-tests no-legacy no-docs -Wl,-rpath,"$root/prefix/lib"
  gmake -j2
  gmake install_sw
)
cat > provider.cnf <<'CONFIG'
openssl_conf = init
config_diagnostics = 1
[init]
providers = providers
[providers]
default = custom_default
[custom_default]
activate = 1
[req]
distinguished_name = dn
[dn]
CONFIG
export OPENSSL_DIR=$root/prefix OPENSSL_LIB_DIR=$root/prefix/lib OPENSSL_INCLUDE_DIR=$root/prefix/include OPENSSL_STATIC=0 OPENSSL_NO_VENDOR=1 OPENSSL_CONF=$root/provider.cnf OPENSSL_MODULES=$root/empty OPENSSL_ENGINES=$root/empty
export IRC_TLS_FIXTURES=$root/fixtures SSL_CERT_DIR=$root/empty SSL_CERT_FILE=$root/fixtures/ca.pem
export CARGO_HOME=$root/tree CARGO_NET_OFFLINE=true CARGO_INCREMENTAL=0 CARGO_BUILD_JOBS=2 RUSTFLAGS="-C link-arg=-Wl,-rpath,$root/prefix/lib"
oss=$root/prefix/bin/openssl
ulimit -c 0
"$oss" list -providers
(cd tree && cargo test --offline --locked --release --lib --no-run -vv)
```

Check the selected header with `cc -I"$OPENSSL_INCLUDE_DIR" -E -dM` on
an include of `openssl/opensslv.h`. The sys build reported `305000a0` and
dynamic linkage. Copy the resulting test executable to `probe1`. Require
`ldd probe1` and `ldd "$oss"` to resolve both TLS libraries inside the private
prefix. The only active provider was the built-in default. The test asserted
the runtime library number. The base libssl and libcrypto hashes matched
the [original inputs](irc-tls-qualification.md#netbsd-native-input-check).

Create throwaway certificates within the guest. The ambient CA file
deliberately trusts the server so that an incorrect fallback would fail the
wrong-root test.

```sh
(
  cd fixtures
  for ca in ca wrong; do
    "$oss" req -x509 -newkey ec -pkeyopt ec_paramgen_curve:P-256 -noenc -subj "/CN=$ca.test" -addext "basicConstraints=critical,CA:TRUE" -addext "keyUsage=critical,keyCertSign" -days 2 -keyout "$ca.key" -out "$ca.pem"
  done
  "$oss" req -new -newkey ec -pkeyopt ec_paramgen_curve:P-256 -noenc -subj /CN=chat.test -keyout key.pem -out leaf.csr
  printf "%s\n" "basicConstraints=critical,CA:FALSE" "extendedKeyUsage=serverAuth" "subjectAltName=DNS:chat.test" > server.ext
  cp server.ext oversize.ext
  awk 'BEGIN {for(i=1;i<=11;i++) {printf "1.2.3.4.5.%d=ASN1:UTF8String:", i; for(j=0;j<10000;j++)printf "x";print ""}}' >> oversize.ext
  for leaf in server oversize; do
    "$oss" x509 -req -in leaf.csr -CA ca.pem -CAkey ca.key -days 2 -extfile "$leaf.ext" -out "$leaf.pem"
    "$oss" verify -CAfile ca.pem -no-CApath -no-CAstore -verify_hostname chat.test "$leaf.pem"
    "$oss" x509 -in "$leaf.pem" -outform DER |wc -c
  done
)
```

Restart the same isolated overlay at 1 GiB and restore the environment above
from the same directory. Verify executable and library hashes before running
`/usr/bin/time -l ./probe1 --test-threads=1 --nocapture`. For measurements
of one case, append `--exact` with the full test name from
`./probe1 --list`. Run tracing separately. Decode the system-call trace
with `kdump -d -E`. For the allocation observations, use GDB dynamic
print points at the exact entries of `CRYPTO_malloc` and `CRYPTO_realloc`.
Count the first and second unsigned size arguments respectively (ARM64
x0 and x1). Record only sizes. Exclude incomplete runs and all profiler
timings.

The ordinary Linux and NetBSD service trees were unchanged. Private
history and regrant, ordinary chat command parsing and the two-terminal
plain and ANSI consent and isolation checks passed on the host.
Both guest phases stopped and the loopback admin forward closed. The
nine saved asset hashes matched after shutdown. Disposable keys stayed
inside the overlay. No capacity, deployment or firewall change follows.
