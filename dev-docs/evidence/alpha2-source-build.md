# Alpha.2 source build and local operation

[Issue #457](https://github.com/gonz0w/faction-bbs/issues/457) checked development
revision [51def7d](https://github.com/gonz0w/faction-bbs/commit/51def7ddfd0eac81eb847eba59601d6b3d49fc3f)
on macOS 27.3 ARM64. The [published alpha.1 source](https://github.com/gonz0w/faction-bbs/releases/tag/v0.1.0-alpha.1)
remains at `e14e511b71d6a5fe5680e3ec8f2bbb628dc78078`. The digest below
identifies only this build input. Recreate the distribution archive from the
exact release revision by following the [package guide](../alpha-source-package.md).

## Source and tools

Git 2.54.0 and Apple gzip 487.60.2 produced a 66,048,639-byte archive.
Its SHA-256 was `cb97494a7be783191eb68973030cd7ac4b40bf0d5113aa9acab185e529e18e81`.
The tar commit header matched the revision. The archive and fresh extraction
contained the same 19,633 tracked files. Every file matched its Git blob and
each archive executable bit matched the tree. The [inventory checks](../alpha-source-package.md#make-and-verify-the-archive)
passed, including the two public CA fixtures. The checkout adds no new art or
game assets to alpha.1. Checks included all workspace manifests, the inspector
and tests, the NetBSD guides, deployment files and native helper sources.

The host used Rust and Cargo 1.96.0, Apple Clang 21.0.0 and Python 3.14.7.
Start from a checkout containing the tested revision. Use an empty private
directory and an existing cache of the locked crates. The archive does not
supply that cache.

```sh
set -eu
umask 077
revision=51def7ddfd0eac81eb847eba59601d6b3d49fc3f
out=$(mktemp -d)
git archive --format=tar --output="$out/input.tar" "$revision"
gzip -n -c "$out/input.tar" > "$out/source.tar.gz"
mkdir "$out/source"
tar -xzf "$out/source.tar.gz" -C "$out/source"
cd "$out/source"
python3 -B tools/check_repository.py
python3 -B tools/check_evidence_sources.py
python3 -B -m unittest discover -s tools -p test_check_netbsd_install.py
python3 -B -m unittest discover -s tools -p test_install_netbsd.py
export CARGO_TARGET_DIR="$out/target" CARGO_INCREMENTAL=0
cargo +1.96.0 build --workspace --release --locked --offline -j 2
```

The repository checks, 49 historical source snapshots, 62 historical records
and 31 synthetic inspector and installer tests passed. The clean default build
produced six ARM64 Mach-O executables. They were `faction`, `faction-member`,
`faction-ssh`, `faction-broker`, `faction-service` and `faction-client`.
All six differed in bytes from the retained [first build](alpha-source-build.md).
The private evidence retains their digests, the archive, inventory and check logs.

## Local terminal check

On this macOS host the following checks ran with network operations denied to
the test processes and their children. Use the built executable from the previous
step. Both tests use synthetic accounts and private disposable directories.

```sh
for test in console chat; do
    /usr/bin/sandbox-exec -p '(version 1)(allow default)(deny network*)' \
        python3 -B "tools/smoke_local_$test.py" "$out/target/release/faction"
done
```

Both passed. The console exercised pending denial, approval, durable room posts,
unread state, revocation, ANSI navigation and plain fallback. Two local terminals
exchanged chat messages and exercised private-channel grants, revocation and
draft preservation. The temporary board directories were removed. These tests
opened no member listener. They did not exercise a LAN, remote SSH or encrypted
mail. Local membership controls limit access between members. The board operator
can read local room and chat content.

## Compatibility limits

Compared with alpha.1, the candidate adds a read-only installation check and
maintenance preview. The 19 workspace packages now inherit `0.1.0-alpha.2`.
Eight lockfiles and four current dependency inventories reflect the change.
External package pins, independent crate versions and dependency edges stayed
fixed. Rust sources, native code, installation logic and deployment templates
are unchanged. The database still uses schema 20. No new migration or service
configuration change is required by this source diff.

This comparison cannot establish a working upgrade or rollback.
[NetBSD validation](https://github.com/gonz0w/faction-bbs/issues/458) requires
building `faction-tty` and `faction-daemon` on NetBSD before installation,
then testing fresh setup, SSH, a stopped transition and recovery. These two
helpers have no macOS build path. There is no new hardware or capacity claim.
