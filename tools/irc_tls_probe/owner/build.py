"""Stage a private service-loop test without touching measured sources or Cargo manifests."""
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[2]


def replace(source, old, new):
    if source.count(old) != 1:
        raise ValueError("unexpected fixture source: " + old)
    return source.replace(old, new)


def append(path, text):
    with path.open("a") as out:
        out.write("\n" + text + "\n")


def build(stage, output):
    build = subprocess.run(["cargo", "+1.96.0", "build", "--release", "--locked",
                            "--offline", "-p", "faction-service", "--message-format=json"],
                           cwd=ROOT, check=True, stdout=subprocess.PIPE, timeout=120)
    libs = {}
    for line in build.stdout.splitlines():
        item = json.loads(line)
        if item["reason"] == "compiler-artifact":
            for path in item["filenames"]:
                if path.endswith(".rlib"):
                    libs[item["target"]["name"]] = path

    def compile_unit(src, target, names, *args):
        cmd = ["rustc", "+1.96.0", "--edition=2024", "-O", "-L", f"dependency={output}/deps",
               "-L", "native=" + str(Path(os.environ["OPENSSL_DIR"]) / "lib")]
        for name in names:
            cmd += ["--extern", f"{name}={libs[name]}"]
        subprocess.run([*cmd, *args, str(src), "-o", str(target)], check=True, timeout=120)

    waits = stage / "waits"
    compile_unit(HERE / "waits.rs", waits, ["rustix", "faction_core"], "--test")
    subprocess.run([waits, "--quiet"], check=True, timeout=20)
    libs["openssl"] = output / "libopenssl.rlib"
    socket = stage / "socket"
    shutil.copytree(HERE.parent / "socket", socket)
    append(socket / "lib.rs", (HERE / "native.rs").read_text())
    libs["native_link"] = stage / "libnative_link.rlib"
    compile_unit(socket / "lib.rs", libs["native_link"],
                 ["rustix", "faction_core", "faction_terminal", "openssl"],
                 "--crate-type=rlib", "--crate-name=native_link", "--cfg", "test")

    service = stage / "service"
    shutil.copytree(ROOT / "crates/faction-service/src", service)
    main = service / "main.rs"
    source = main.read_text()
    start = source.index("        let ready = {")
    end = source.index("        let mut i = 0;", start)
    # Keep the production wait, INTR handling, client order, budget and dispatch.
    body = replace(source[start:end], "            match poll(",
                   """            fds.push(PollFd::new(socket, interest));
            if let Some(tty) = shared { fds.push(PollFd::new(tty, PollFlags::IN)); }
            match poll(""")
    append(main, replace((HERE / "local.rs").read_text(), "// OWNER_DISPATCH", body))
    libs["service_owner"] = stage / "libservice_owner.rlib"
    names = [n for n in libs if n.startswith("faction_")] + ["rustix", "zeroize", "toml", "base64"]
    compile_unit(main, libs["service_owner"], names, "--crate-type=rlib", "--crate-name=service_owner")

    core = ROOT / "crates/faction-core"
    src = stage / "core/src"
    tests = stage / "core/tests/verified_irc"
    shutil.copytree(core / "src", src)
    shutil.copytree(core / "tests/verified_irc", tests)
    shutil.copytree(ROOT / "crates/faction-pages/src", stage / "faction-pages/src")
    # Keep the configured gate and synthetic allowlist. Supply only the local
    # board path and fixture password to the second handle in this process.
    node = src / "shared_chat/independent/tests.rs"
    text = replace(node.read_text(), "_temp: Temp,", "_temp: Temp, pass: String,")
    node.write_text(replace(text, "_temp: dir,", "_temp: dir, pass,"))
    base = node.with_suffix("")
    append(base / "service/connection/gate.rs", """
impl Connection {
    pub(super) fn owner(&self) -> service_owner::Owner {
        service_owner::Owner::new(&self.local._temp.0, &self.local.pass)
    }
}""")
    append(tests / "transport.rs", """
pub(super) fn proof(nick: &str, auth: &str) { auth_payload(nick, auth).unwrap(); }
""")
    client = (HERE.parent / "loopback/client.rs").read_text()
    allow = client[client.index("fn allowed("):client.index("pub struct Client")]
    append(base / "service.rs", allow)
    # Reuse the live prompt's exact command handling after nonblocking input.
    terminal = base / "terminal.rs"
    code = terminal.read_text()
    action = code[code.index("        match self.prompt.submit(node, &input)"):]
    append(terminal, """impl LivePrompt {
    pub(super) fn file(&self) -> &File { &self.tty }
    pub(super) fn line(&mut self, node: &mut Node, input: String) -> Option<WriteKey> {
""" + action)
    trial = base / "service/connection"
    for name in ("dispatch", "trial"):
        shutil.copyfile(HERE / (name + ".rs"), trial / (name + ".rs"))
    append(base / "service/connection.rs", "mod dispatch;")
    binary = stage / "board"
    compile_unit(src / "lib.rs", binary, ["rustix", "faction_core", "faction_articles",
                 "argon2", "base64", "getrandom", "rusqlite", "service_owner", "native_link"],
                 "--test", "-L", f"dependency={stage}")
    subprocess.run([binary, "service::connection::", "--quiet"], check=True, timeout=60)
    print(binary)


if __name__ == "__main__":
    os.umask(0o077)
    target = Path(os.environ["CARGO_TARGET_DIR"]).resolve(strict=True)
    if not (target / "OWNED").is_file() or target.stat().st_mode & 0o077:
        raise ValueError("private owned target required")
    build(Path(tempfile.mkdtemp(dir=target, prefix="owner548-")), target / "release")
