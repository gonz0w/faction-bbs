# Local-board alpha source build

[Issue #439](https://github.com/gonz0w/faction-bbs/issues/439) verified the
tracked-source export of [`bb42c3f1dbbd85b1da2cd76b07e73872de88f165`](https://github.com/gonz0w/faction-bbs/commit/bb42c3f1dbbd85b1da2cd76b07e73872de88f165).
The [workspace manifest](../../Cargo.toml) declares version `0.1.0-alpha.1`.
The build ran on macOS 27.3 (Darwin 27.3.0, Apple Silicon) with Rust and Cargo
1.96.0, Apple Clang 21.0.0, Python 3.14.7 and Git 2.54.0.

## Reproduce the verification

Run the export from a checkout that contains the tested commit. The offline
build requires the locked dependencies to be present in the Cargo cache.
Use a fresh target directory separate from the extracted source.

```sh
revision=bb42c3f1dbbd85b1da2cd76b07e73872de88f165
scratch=$(mktemp -d)
mkdir "$scratch/source"
git archive --format=tar "$revision" | gzip -n > "$scratch/source.tar.gz"
tar -xzf "$scratch/source.tar.gz" -C "$scratch/source"
(
    cd "$scratch/source"
    PYTHONDONTWRITEBYTECODE=1 python3 tools/check_repository.py
    PYTHONDONTWRITEBYTECODE=1 python3 tools/check_evidence_sources.py
    CARGO_TARGET_DIR="$scratch/target" CARGO_INCREMENTAL=0 \
        cargo +1.96.0 build --workspace --locked --release --offline -j 2
)
```

Both Python checks and the locked default workspace build passed from the
export. The build produced ARM64 Mach-O executables for `faction`,
`faction-member`, `faction-ssh`, `faction-broker`, `faction-service` and
`faction-client`. No binaries were run.

## Archive boundary

The verified archive was 66,030,158 bytes. Its SHA-256 was
`5d7df67d0c4243ef778857ff59357809a7528554495afc4b9b8026daf47917ba`.
Every one of the 19,627 files matched its Git blob and the extracted file.
The inventory checked required source, lockfile, licenses and third-party
notices, original ANSI themes, native C sources and NetBSD deployment inputs.
It also checked for local state, private validation and playground paths,
build outputs, common credential filenames and private-key PEM blocks. The
two `.pem` files were tracked public test CA certificates.

The archive includes tracked optional source and historical evidence. The
build used default features. The archive, inventory, toolchain and command
logs, and host binary digests are retained as private build evidence.

The [NetBSD install issue](https://github.com/gonz0w/faction-bbs/issues/440)
owns native helpers, installation, service startup and approved SSH
verification. [Source-package dry run](https://github.com/gonz0w/faction-bbs/issues/442)
owns the final package candidate and release notes.
