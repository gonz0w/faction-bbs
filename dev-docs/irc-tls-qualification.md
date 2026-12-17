# Can the board run a bounded IRC TLS stream?

**Original host decision, 17 December 2026.** See the subsequent
[NetBSD TLS experiment](irc-tls-netbsd.md) for the in-memory handshake
and measurements with an isolated OpenSSL 3.5.10 build.

**No-go for integration on the original host.** The Rust source review for
[#482](https://github.com/gonz0w/faction-bbs/issues/482) identified a candidate
graph. The approved host lacks the maintained system OpenSSL 3.5 LTS installation
required by the [transport decision](irc-transport.md#candidate-and-evidence-limits).
No candidate code ran. The [independent endpoints](irc-transport.md#independent-endpoint-proof)
still receive synthetic identity assertions. ANSI and plain chat remain local.

## Native prerequisite

On the ARM64 macOS host, `pkg-config --modversion openssl` returned 4.1.0.
The Homebrew formula records, installed `include/openssl/opensslv.h` version
strings and `otool -L` inspection of each `lib/libssl.dylib` identified two
installations.

| Homebrew prefix under `/opt/homebrew/opt` | Header and formula | Linked crypto library |
| --- | --- | --- |
| `openssl` and `openssl@4` | 4.1.0 | `openssl@4/4.1.0/lib/libcrypto.4.dylib` |
| `openssl@3` and `openssl@3.6` | 3.6.3 | `openssl@3/3.6.3/lib/libcrypto.3.dylib` |

Neither qualifies. The sys crate's [Unix discovery](https://docs.rs/crate/openssl-sys/0.9.118/source/build/find_normal.rs)
checks Homebrew 4 before 3 on this host. A major-version alias cannot pin
3.5. The native BSD fallback list for `/usr` omits NetBSD. Require an explicit
reviewed target prefix or target pkg-config setup, matching headers, actual
linked library and trusted provider configuration. Do not inherit host discovery
when cross-compiling.

[OpenSSL lists 3.5.10](https://openssl-library.org/source/) for this review
date, with [LTS support through 8 April 2030](https://openssl-library.org/policies/releasestrat/).
Recheck patch status and [Apache-2.0 notices](https://openssl-library.org/source/license/)
at selection. The [previous NetBSD trial](evidence/provider-authority-netbsd/README.md)
used 3.5.7 for another adapter. It supplies no native input here.
[#485](https://github.com/gonz0w/faction-bbs/issues/485) needs an approved 3.5
environment or a separate provisioning decision. No substitute library,
installation, VM or new FFI was used.

## Reproducing the Rust selection

At [9a109af](https://github.com/gonz0w/faction-bbs/tree/9a109afa2e29651f5d8dec0cac55d7a14d55bc79),
use a separate, empty workspace and Cargo home, an empty `src/lib.rs` and
this manifest. Resolve metadata only. Preserve the generated lock and compare
all registry checksums below before accepting a result. A fresh resolution can
drift. The recorded lock SHA-256 is
`3bcafc2ccc70253ceb35e782a83927fb8accd9f396aa6e1d22e96b927ed3c682`.

```toml
[workspace]
[package]
name="irc-tls-source-review"
version="0.0.0"
edition="2024"
rust-version="1.96"
[dependencies]
openssl = {version="=0.10.82",default-features=false}
openssl-sys = {version="=0.9.118",default-features=false}
```

Cargo 1.96.0 resolved 17 crates. The following offline comparisons gave
identical selected metadata and normal/build trees for all four targets.

```sh
cargo +1.96.0 metadata --format-version 1 --filter-platform aarch64-unknown-netbsd
for target in aarch64-unknown-netbsd x86_64-unknown-linux-gnu aarch64-unknown-linux-gnu aarch64-apple-darwin
do
  cargo +1.96.0 metadata --locked --offline --format-version 1 --filter-platform "$target"
  cargo +1.96.0 tree --locked --offline --target "$target" -e normal,build --format '{p} {f}'
done
```

The [archive and source checks](../tools/check_network_mail_dependencies.py)
used `selected_packages`, `scan_package` and `verify_archive_source` for each
registry node against its lock entry. All 1,859 archived files matched the
extracted trees. No prohibited JS/TS files, Node manifests or module
directories appeared. Review of packaged build scripts, shell and CI files
found no selected Node tool. Upstream workflows reference external actions
including `actions/checkout` and `actions/upload-artifact`. Exclude these
workflows and their tools entirely. They were neither fetched as actions
nor run. This review covers selected Rust inputs only. Native build tooling,
generated output and runtime behavior remain unqualified.

| Registry package | Version | Archive SHA-256 |
| --- | --- | --- |
| bitflags | 2.13.2 | `3ded4057c258ba199e2d26386d3af3780957ecaee6c4ef4041c6b4b8b97c0b06` |
| cc | 1.14.0 | `e2c83b047f9bcb5587644e37662f4d130495e397921920a78a9f7508bb9f9fc9` |
| cfg-if | 1.0.5 | `4e7648175b45a9a48536d676f68d918270699102aa8dab5496df06904c914600` |
| find-msvc-tools | 0.1.18 | `4bdf85a5bc8b49a7a104626cda0d7687a65acf630529b5486b88f92a0d1160c1` |
| foreign-types | 0.3.2 | `f6f339eb8adc052cd2ca78910fda869aefa38d22d5cb648e6485e4d3fc06f3b1` |
| foreign-types-shared | 0.1.1 | `00b0228411908ca8685dba7fc2cdd70ec9990a6e753e89b6ac91a84c40fbaf4b` |
| libc | 0.2.191 | `65cd87c9a6d60536580b316ad985726104730a5151c99845f2490428ef91240a` |
| openssl | 0.10.82 | `4de8111e94a56adca7ebfe6c365b6d42f99deb69b74b6becacd4204e2f193aa2` |
| openssl-macros | 0.1.2 | `69b95b14a57dba1226deefbd9a1199f14bd1e8fbe47f87166ce2af627c8f7842` |
| openssl-sys | 0.9.118 | `19c413d6ec9ebaf5e1c829d355cb3e9f783778d700f135be0921d52fce3c60ae` |
| pkg-config | 0.3.34 | `f6b464fbc74e149a392436b17d523f769e057cb6877f6a5c4618bc6f11800548` |
| proc-macro2 | 1.0.107 | `985e7ec9bb745e6ce6535b544d84d6cd6f7ad8bd711c398938ae983b91a766d9` |
| quote | 1.0.47 | `1fbf4db142a473a8d80c26bbf18454ed458bf8d26c8219c331daecfdbd079001` |
| shlex | 2.0.1 | `f8fadd59c855ef2080decdef8ff161eb6661b86933c9d82e5ba29dc602a55aba` |
| syn | 3.0.10 | `4ae9ccbea3a7b0b09443036490c8f34a8b1b760fd345e5c0dae0aac718faea79` |
| unicode-ident | 1.0.27 | `a2c754d6c33795a1c324727428e5a7dedb5b06195f9890bdbcba760d3e246563` |
| vcpkg | 0.2.15 | `accd4ea62f7bb7a82fe23066fb0957d48ef677f6eeb8215f372f52e48bb32426` |

Both TLS archives report rust-openssl revision
`321ba6c2877ecdd475e4a43043ea8f8f0500e37a`. The
[wrapper release](https://docs.rs/crate/openssl/0.10.82/source/CHANGELOG.md)
meets the review floor. Both crates declare Rust 1.80 and select no features.
No vendored crypto, bindgen, BoringSSL or AWS-LC is selected. No declaration
exceeds 1.96. Both foreign-types crates and vcpkg omit a Rust minimum.
This establishes resolution only, including for [tier 3 NetBSD ARM64](https://doc.rust-lang.org/rustc/platform-support/netbsd.html).

- The wrapper uses bitflags, cfg-if, foreign-types with foreign-types-shared,
  libc, openssl-macros and openssl-sys. The sys crate uses libc and builds
  with cc (find-msvc-tools and shlex), pkg-config and vcpkg. Its build
  script preprocesses `build/expando.c` with the C compiler.
- The macro path uses proc-macro2, quote, syn and unicode-ident. Enabled
  features are `default,std` for libc and shlex, `default,proc-macro` for
  proc-macro2 and quote, and `clone-impls,default,derive,full,parsing,printing,proc-macro`
  for syn. Other feature sets are empty.
- Retain the wrapper's copyright and Apache-2.0 license and the sys crate's
  MIT notice. Other crates offer MIT or Apache-2.0. Retain Unicode-3.0 terms
  as well for unicode-ident. No dependency is distributed by this review.

## What a nonblocking proof must distinguish

- **Authentication.** The [connector](https://docs.rs/crate/openssl/0.10.82/source/src/ssl/connector.rs)
  loads default verify paths. Use only the disposable private trust store
  with peer and DNS name checks. Wrong trust or name must stop the exchange
  before any application bytes, including IRC registration.
- **One turn.** The [Rust stream](https://docs.rs/crate/openssl/0.10.82/source/src/ssl/mod.rs)
  has retry loops in its standard I/O adapters. Drive handshake, `ssl_read`
  or `ssl_write` one step at a time. Charge **all** underlying reads and
  writes against one 4 KiB allowance. The [BIO adapter](https://docs.rs/crate/openssl/0.10.82/source/src/ssl/bio.rs)
  translates `WouldBlock` to retry flags. Yield on budget exhaustion even
  when the stream stays ready. Test [both readiness directions](https://docs.openssl.org/3.5/man3/SSL_get_error/).
- **Partial progress.** Keep the same [write bytes and length](https://docs.openssl.org/3.5/man3/SSL_write/)
  on retry. Advance only on confirmed consumption. Bound the pending write
  to 512 bytes. Close on cancellation or lost authority. A stalled handshake
  or slow write must expire at its original five-second deadline.
- **Native costs.** Verification depth limits chain depth. OpenSSL documents
  a separate [100 kB default chain size limit](https://docs.openssl.org/3.5/man3/SSL_CTX_set_max_cert_list/).
  The reviewed wrapper exposes `set_verify_depth` but no direct
  `set_max_cert_list` setter. A per-turn byte cap cannot establish peak memory.
  Measure oversize rejection, buffering, allocations and CPU stalls separately.

None of these I/O cases ran. There are no measurements of native memory,
latency, helpers or descriptors against the [service ceilings](irc-transport.md#hard-stops-for-a-prototype).
The review created no binary, socket, service or test credentials. It establishes
no build, NetBSD runtime, capacity or deployment result.

## NetBSD native input check

On 17 December 2026 the disposable ARM64 guest used the July 30
[NetBSD 11.0 base](https://www.netbsd.org/releases/formal-11/NetBSD-11.0.html).
The header selected by `cc -E -dM`, the OpenSSL command and its default
provider all reported 3.5.7. The [OpenSSL release notes](https://openssl-library.org/news/openssl-3.5-notes/)
list three later security patch releases through 3.5.10. We could not verify
equivalent backports in this image. We rejected this input before building
the candidate. The command's version cannot establish what the Rust binding
would load.

| Guest input | SHA-256 |
| --- | --- |
| `/usr/include/openssl/opensslv.h` | `256985d6271826835673eb59dec8369dbbead0b5055864b8b7e69effac426e52` |
| `/usr/lib/libssl.so.16.0` | `694db20338a7a0acaeda51f7533b68e3c56be2747f87851b879143e84bd5b509` |
| `/lib/libcrypto.so.16.0` | `6a36ec1ea362d9c9138bcdf23e0e4c792a6d659676a72213bb01ca178567e85e` |

The host repeated the archive, license and source checks above. NetBSD
Cargo 1.96 reproduced the same locked 17-crate normal and build tree offline,
including features. Only the workspace path differed. The first source
transfer included unsupported macOS extended attributes. A portable archive
without those attributes passed its transfer checksum and extracted cleanly.

## Controlled I/O fixture

The [standalone Rust fixture](../tools/irc_tls_probe/mod.rs) for
[#487](https://github.com/gonz0w/faction-bbs/issues/487) accepts injected
operation results, readiness and monotonic milliseconds. Run the
[tests](../tools/irc_tls_probe/tests.rs) from the repository root with an
empty private output directory named by `out` and Rust 1.96 on `PATH`.

```sh
rustc --edition=2024 -D warnings --test tools/irc_tls_probe/mod.rs -o "$out/turns"
"$out/turns" --test-threads=1
```

The two byte queues each reserve 8,192 bytes. Their combined contents
cannot exceed 8,192 bytes. The adapter allows up to 4,096 bytes of combined
reads and writes per turn. The driver permits one pending application write
of up to 512 bytes and calls the injected operation at most once per turn.
The memory queues model a controlled peer. Their sizes say nothing about
OpenSSL allocations.

[Native qualification](https://github.com/gonz0w/faction-bbs/issues/485)
still requires a verified, maintained 3.5 installation. The fixture cannot
establish private trust, hostname verification, actual TLS readiness,
certificate handling, native allocation peaks or event-loop latency.
It does not connect to IRC or change either board's chat behavior.

### Observations on the controlled fixture

All 12 tests passed on the ARM64 macOS host and on NetBSD 11.0 ARM64.
The disposable guest used two CPUs, 2 GiB to compile and 1 GiB to run.
Its test binary linked libc, libpthread and libgcc_s. It did not link
libssl or libcrypto. The tests checked the combined byte limit in both
directions, including a 3,000-byte read followed by a 1,096-byte write.
They rejected submission before simulated authentication. They also checked
the original five-second deadlines, cancellation and invalidation after a
partial write.

A queued write must wait behind a read that needs write readiness. An idle
read waiting on input can yield to a new write. A retry must keep the same
pending bytes and address even when the driver moves. Regression tests
caught failures in all three cases before the fixes.

The [two-terminal check](../tools/smoke_shared_chat.py) passed on the host
in plain and ANSI modes. The guest ran with inherited BBS startup disabled.
Both guest phases stopped, the local admin forward closed and all nine
saved asset hashes matched after shutdown.
