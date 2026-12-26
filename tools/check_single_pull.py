"""Stage #555 with the locked native TLS graph and disposable loopback peers.

Build faction-core, faction-articles and the provider's openssl package in the
private target first. OPENSSL_DIR selects the existing host library. The target
must contain tmp/OWNED with 555 followed by a newline. --compile-only opens no
listener. The live run requires the owner's isolated-loopback authorization.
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
    staging = Path(tempfile.mkdtemp(prefix="single555-source-", dir=target))
    for path in source.glob("*.rs"):
        shutil.copyfile(path, staging / path.name)
    with (staging / "single.rs").open("a") as out:
        out.write('\n#[path = "single_tls.rs"]\nmod native;\n')
    root = (source.parent / "article_session.rs").read_text()
    (staging / "lib.rs").write_text(root.replace("article_session/model.rs", "model.rs"))
    output = target / "release"
    command = ["rustc", "+1.96.0", "--edition=2024", "--test", "-D", "warnings", "-O",
               str(staging / "lib.rs"), "-L", "dependency=" + str(output / "deps"),
               "-L", "native=" + str(Path(os.environ["OPENSSL_DIR"]) / "lib")]
    for name in ("openssl", "faction_core", "faction_articles"):
        command += ["--extern", name + "=" + str(output / ("lib" + name + ".rlib"))]
    binary = staging / "single-pull"
    subprocess.run(command + ["-o", str(binary)], cwd=repository, check=True, timeout=120)
    return binary


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--target", type=Path, required=True)
    parser.add_argument("--compile-only", action="store_true")
    args = parser.parse_args()
    os.umask(0o077)
    if args.target.is_symlink():
        raise ValueError("target is a symlink")
    target = args.target.resolve(strict=True)
    if (target / "tmp/OWNED").read_bytes() != b"555\n" or target.stat().st_mode & 0o077:
        raise ValueError("private target ownership mismatch")
    binary = build(target)
    if args.compile_only:
        return
    with tempfile.TemporaryDirectory(prefix="single555-OWNED-", dir=target) as directory:
        root = Path(directory)
        for side in ("owner", "subscriber"):
            credentials(root, side)
        listing = subprocess.check_output([binary, "single::native::", "--list"], text=True)
        expected = [line[:-6] for line in listing.splitlines() if line.endswith(": test")]
        if not expected:
            raise RuntimeError("no native tests matched")
        result = subprocess.run([binary, "single::native::", "--test-threads=1"],
                                env=dict(os.environ, PAIRED_PULL_FIXTURES=directory,
                                         TMPDIR=directory), timeout=120, text=True,
                                stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
        print(result.stdout, end="")
        if result.returncode == 0 and f"test result: ok. {len(expected)} passed; 0 failed; 0 ignored;" not in result.stdout:
            raise RuntimeError("native test count mismatch")
    if root.exists():
        raise RuntimeError("private fixture cleanup failed")
    print("private certificates and boards absent, native workers joined")
    raise SystemExit(result.returncode)


if __name__ == "__main__":
    main()
