"""Build and run #545 with private loopback TLS and disposable NNTP data.

Uses the existing locked provider OpenSSL graph, Rust 1.96.0 and an explicit
OPENSSL_DIR. No listener opens with --compile-only. Production manifests stay
unchanged. Staged sources remain in the owned target for review and cleanup.

First build faction-core and faction-articles in CARGO_TARGET_DIR with
cargo +1.96.0 build --release --locked --offline -p faction-core -p faction-articles.
Build the existing provider OpenSSL library in the same target with
cargo +1.96.0 build --release --locked --offline --manifest-path
crates/faction-provider/Cargo.toml -p openssl. Set OPENSSL_DIR explicitly for
that command and this runner, and create tmp/OWNED containing 545 followed
by a newline in the fresh owned target.
"""
import argparse
import os
from pathlib import Path
import shutil
import subprocess
import tempfile

from check_invited_news import credentials


def build(target):
    repository = Path(__file__).resolve().parent.parent
    source = repository / "crates/faction-core/tests/article_session"
    staging = target / "paired545"
    if staging.is_symlink():
        raise ValueError("staged source directory is a symlink")
    staging.mkdir(exist_ok=True)
    for path in source.glob("*.rs"):
        shutil.copyfile(path, staging / path.name)
    with (staging / "publisher.rs").open("a") as out:
        out.write('\n#[path = "paired_tls.rs"]\nmod paired_tls;\n')
    root = (source.parent / 'article_session.rs').read_text()
    root = root.replace('article_session/model.rs', 'model.rs')
    (staging / "lib.rs").write_text(root)
    output = target / "release"
    command = ["rustc", "+1.96.0", "--edition=2024", "--test", "-D", "warnings", "-O",
               str(staging / "lib.rs"), "-L", "dependency=" + str(output / "deps"),
               "-L", "native=" + str(Path(os.environ["OPENSSL_DIR"]) / "lib"),
               "--extern", "openssl=" + str(output / "libopenssl.rlib"),
               "--extern", "faction_core=" + str(output / "libfaction_core.rlib"),
               "--extern", "faction_articles=" + str(output / "libfaction_articles.rlib"),
               "-o", str(staging / "paired-pull")]
    subprocess.run(command, cwd=repository, check=True, timeout=120)
    return staging / "paired-pull"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--target", type=Path, required=True)
    parser.add_argument("--compile-only", action="store_true")
    args = parser.parse_args()
    os.umask(0o077)
    if args.target.is_symlink():
        raise ValueError("target is a symlink")
    target = args.target.resolve(strict=True)
    if (target / "tmp/OWNED").read_bytes() != b"545\n":
        raise ValueError("target ownership marker mismatch")
    binary = build(target)
    if args.compile_only:
        return
    with tempfile.TemporaryDirectory(prefix="paired545-OWNED-", dir=target) as directory:
        root = Path(directory)
        (root / "OWNED").write_bytes(b"545\n")
        for side in ("owner", "subscriber"):
            credentials(root, side)
        result = subprocess.run([binary, "paired_tls::", "--test-threads=1"],
                                env=dict(os.environ, PAIRED_PULL_FIXTURES=directory,
                                         TMPDIR=directory), timeout=90)
    if root.exists():
        raise RuntimeError("private fixture cleanup failed")
    print("private certificates and boards absent, native children reaped")
    raise SystemExit(result.returncode)


if __name__ == "__main__":
    main()
