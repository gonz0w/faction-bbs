"""Compile the #524 journey with native TLS outside the Cargo workspace.

See dev-docs/verified-irc.md for the private fixture. This builder opens no
socket. It prints the path for check_verified_irc.py --test-binary last.

For the additional loss test, while the approved private Ergo fixture is
up after bootstrap and before the PTYs start, run the adjacent board binary
with the fixture parent's port and trust directory. In the Python controller
the call before boards(root, binary, port, cert, ...) is equivalent to

    subprocess.run([binary.with_name("board"), "--ignored",
                    "live_loss_and_deadline", "--quiet"], cwd=root,
                   env=dict(FACTION_IRC_PORT=str(port),
                            IRC_TLS_FIXTURES=str(root)),
                   timeout=22, check=True)

Require one passing test. The controls inject two coalesced test lines
after decryption, answer PING and interrupt synthetic CAP writes.
Use the existing controller's listener, process and temporary-file cleanup.
"""
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[2]


def compile_probe(stage, output):
    deps = output / "deps"
    common = ["rustc", "+1.96.0", "--edition=2024", "-O", "-L", f"dependency={deps}",
              "-L", "native=" + str(Path(os.environ["OPENSSL_DIR"]) / "lib"),
              "--extern", f"faction_core={output}/libfaction_core.rlib"]

    # A target shared with dispatch tests can contain several feature builds
    # of the same crate. Select artifacts from this exact Cargo invocation.
    build = subprocess.run(["cargo", "+1.96.0", "build", "--release", "--locked",
                            "--offline", "--lib", "-p", "faction-core", "--message-format=json"],
                           cwd=ROOT, check=True, stdout=subprocess.PIPE, timeout=120)
    artifacts = [json.loads(line) for line in build.stdout.splitlines()]

    def dep(name):
        lib, = [file for item in artifacts if item["reason"] == "compiler-artifact"
                and item["target"]["name"] == name for file in item["filenames"]
                if file.endswith(".rlib")]
        return ["--extern", f"{name}={lib}"]

    socket = stage / "socket"
    shutil.copytree(HERE.parent / "socket", socket)
    with (socket / "lib.rs").open("a") as out:
        out.write("\n" + (HERE / "link.rs").read_text())
    native = stage / "libnative_link.rlib"
    # Build as a library. The socket crate is cfg(test) and includes standalone
    # test-only peers which are never run by this client.
    subprocess.run(common + dep("rustix") + [
        "--crate-type=rlib", "--crate-name=native_link", "--cfg", "test",
        "--extern", f"openssl={output}/libopenssl.rlib",
        "--extern", f"faction_terminal={output}/libfaction_terminal.rlib",
        str(socket / "lib.rs"), "-o", str(native)], check=True, timeout=120)

    core = ROOT / "crates/faction-core"
    src = stage / "core/src"
    tests = stage / "core/tests/verified_irc"
    shutil.copytree(core / "src", src)
    shutil.copytree(core / "tests/verified_irc", tests)
    shutil.copytree(ROOT / "crates/faction-pages/src", stage / "faction-pages/src")
    # Preserve the actual #524 PTY journey, channel, parser and setup gate.
    (tests / "transport.rs").rename(tests / "protocol.rs")
    with (tests / "protocol.rs").open("a") as out:
        out.write("""
pub(super) fn check_auth(nick: &str, auth: &str) -> Result<(), &'static str> {
    auth_payload(nick, auth)
}
""")
    with (src / "shared_chat/independent/tests/service.rs").open("a") as out:
        out.write('\n#[path = "../../../../tests/verified_irc/protocol.rs"] mod protocol;\n')
    shutil.copyfile(HERE / "client.rs", tests / "transport.rs")
    shutil.copyfile(HERE / "tests.rs", tests / "live_tests.rs")
    for name in ["rustix", "faction_articles", "argon2", "base64", "getrandom", "rusqlite"]:
        common.extend(dep(name))
    binary = stage / "board"
    subprocess.run(common + ["--test", "--extern", f"native_link={native}", str(src / "lib.rs"),
                             "-o", str(binary)], check=True, timeout=120)
    subprocess.run([binary, "live_native_transport_allows_only", "--quiet"],
                   check=True, timeout=10)
    # The existing PTY controller launches each board inside its private
    # directory. exec keeps one process and supplies the #489 trust directory.
    launcher = stage / "launch"
    launcher.write_text('#!/bin/sh\nexport IRC_TLS_FIXTURES="$PWD/.."\nexec "${0%/*}/board" "$@"\n')
    launcher.chmod(0o700)
    print(launcher)


if __name__ == "__main__":
    os.umask(0o077)
    target = Path(os.environ["CARGO_TARGET_DIR"]).resolve(strict=True)
    compile_probe(Path(tempfile.mkdtemp(dir=target, prefix="native544-")), target / "release")
