"""Build the same-member experiment in an owned source copy."""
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
        raise ValueError("unexpected source occurrence: " + old)
    return source.replace(old, new)

def build(target):
    stage = Path(tempfile.mkdtemp(prefix="member554-", dir=target))
    for name in ("Cargo.toml", "Cargo.lock"):
        shutil.copyfile(ROOT / name, stage / name)
    shutil.copytree(ROOT / "crates", stage / "crates", ignore=shutil.ignore_patterns("target", "__pycache__", ".git"))
    core = stage / "crates/faction-core/src/shared_chat/independent"
    source = core.with_suffix(".rs")
    text = replace(source.read_text(), "#[cfg(test)]\nmod incoming;", "mod incoming;")
    source.write_text(text + "\npub mod owner554;\n")
    old = (core / "tests/service/connection/gate.rs").read_text()
    replies = old[old.index("type Check"):old.index("#[derive(Eq, PartialEq, Clone, Copy)]")]
    adapter = replace((HERE / "member_gate.rs").read_text(), "// OWNER_REPLIES", replies)
    (core / "owner554.rs").write_text(adapter)
    transport = stage / "crates/faction-core/tests/verified_irc/transport.rs"
    with transport.open("a") as stream:
        stream.write('\npub(super) fn proof(nick: &str, auth: &str) { auth_payload(nick, auth).unwrap(); }\n')
    proc = subprocess.run(["cargo", "+1.96.0", "build", "--release", "--locked", "--offline",
                           "-p", "faction-service", "--message-format=json"], cwd=stage,
                          env=dict(os.environ, CARGO_TARGET_DIR=str(stage / "build")),
                          stdout=subprocess.PIPE, timeout=180)
    if proc.returncode:
        for line in proc.stdout.splitlines():
            item = json.loads(line)
            if item["reason"] == "compiler-message":
                print(item["message"]["rendered"], flush=True)
        proc.check_returncode()
    libs = {}
    for line in proc.stdout.splitlines():
        item = json.loads(line)
        if item["reason"] == "compiler-artifact":
            for path in item["filenames"]:
                if path.endswith(".rlib"):
                    libs[item["target"]["name"]] = path
    def compile_unit(src, output, names, *extra):
        command = ["rustc", "+1.96.0", "--edition=2024", "-O", "-L", f"dependency={stage}/build/release/deps",
                   "-L", f"dependency={target}/release/deps"]
        for name in names:
            command += ["--extern", f"{name}={libs[name]}"]
        subprocess.run([*command, *extra, str(src), "-o", str(output)], check=True, timeout=120)
    tests = stage / "member-tests"
    connection = (core / "tests/service/connection.rs").read_text()
    fixture = connection[connection.index("fn fixture("):connection.index("const OFFER:")]
    test_source = stage / "member_tests.rs"
    test_source.write_text(replace((HERE / "member_tests.rs").read_text(), "// OWNER_FIXTURE", fixture))
    compile_unit(test_source, tests, ["faction_core"], "--test")
    subprocess.run([tests, "--quiet"], check=True, timeout=30)
    output = target / "release"
    socket = stage / "socket"
    shutil.copytree(HERE.parent / "socket", socket)
    native = replace((HERE / "native.rs").read_text(),
                     "if self.ep.closed {\n            return Err",
                     "if self.ep.closed {\n            assert!(sweep.take_link());\n            return Err")
    with (socket / "lib.rs").open("a") as stream:
        stream.write(native)
    libs["openssl"] = output / "libopenssl.rlib"
    libs["native_link"] = stage / "libnative_link.rlib"
    compile_unit(socket / "lib.rs", libs["native_link"],
                 ["rustix", "faction_core", "faction_terminal", "openssl"],
                 "--crate-type=rlib", "--crate-name=native_link", "--cfg", "test",
                 "-L", "native=" + str(Path(os.environ["OPENSSL_DIR"]) / "lib"))
    service = stage / "crates/faction-service/src"
    main = service / "main.rs"
    source = main.read_text()
    start = source.index("        let ready = {")
    end = source.index("        let mut i = 0;", start)
    body = replace(source[start:end], "            match poll(",
                   "            fds.push(PollFd::new(socket, interest));\n            match poll(")
    body = replace(body, "if c.output.is_empty()\n", "if c.output.is_empty() && !c.owner_flush\n")
    body = replace(body, "matches!(c.state, State::Chat)\n                    && now >= c.next_poll", "matches!(c.state, State::Chat)\n                    && c.owner_label.is_none()\n                    && now >= c.next_poll")
    source = replace(source, "struct Client {", "struct Client {\n    owner_input: bool,\n    owner_lines: std::collections::VecDeque<String>,\n    owner_label: Option<String>,\n    owner_flush: bool,")
    source = replace(source, "        let c = Self {", "        let c = Self {\n            owner_input: false, owner_lines: Default::default(), owner_label: None, owner_flush: false,")
    owner = replace((HERE / "member_local.rs").read_text(), "// OWNER_DISPATCH", body)
    source += "\nextern crate self as service_owner;\nuse std::os::unix::fs::DirBuilderExt;\n" + owner
    for name in ("transport", "channel"):
        source += f'\n#[path="{stage}/crates/faction-core/tests/verified_irc/{name}.rs"] mod {name};\n'
    source += "\nmod dispatch;\nmod owner_trial;\n"
    main.write_text(source)
    dispatch = replace((HERE / "dispatch.rs").read_text(), "        self.link.cancel();",
                       "        self.owner.retire(self.withdrawal.take());\n        self.link.cancel();")
    dispatch += (HERE / "member_dispatch.rs").read_text()
    (service / "dispatch.rs").write_text(dispatch)
    shutil.copyfile(service / "dispatch.rs", stage / "dispatch.rs")
    shutil.copyfile(HERE / "member_waits.rs", stage / "member_waits.rs")
    waits = stage / "member-waits"
    compile_unit(stage / "member_waits.rs", waits, ["faction_core", "rustix"], "--test")
    subprocess.run([waits, "quiet_revocation", "--quiet"], check=True, timeout=20)
    client = (HERE.parent / "loopback/client.rs").read_text()
    allowed = client[client.index("fn allowed("):client.index("pub struct Client")]
    trial = replace((HERE / "member_trial.rs").read_text(), "// OWNER_ALLOWLIST", allowed)
    (service / "owner_trial.rs").write_text(trial)
    ui = service / "ui.rs"
    text = ui.read_text()
    text = replace(text, "    fn line(\n", "    pub(super) fn line(\n")
    text = replace(text, '        if (text == "@MAIL1"', '''        if self.owner_input && matches!(self.state, State::Chat)
            && (text == "/shared" || self.owner_label.is_some()) {
            if self.owner_lines.len() >= 1 { return Err(Error::Denied); }
            self.owner_lines.push_back(text.to_owned());
            return Ok(());
        }
        if (text == "@MAIL1"''')
    text = replace(text, "    pub(super) fn chat_prompt(&mut self) {", """    pub(super) fn chat_prompt(&mut self) {
        if self.owner_flush { return; }
        if let Some(label) = &self.owner_label { let label=label.clone(); self.queue(&label); return; }
""")
    ui.write_text(text)
    # Discard prequeued answers before making the confirmation label visible.
    main.write_text(replace(main.read_text(), "            self.output.clear();", """            self.output.clear();
            if self.owner_flush {
                termios::tcflush(&self.tty, termios::QueueSelector::IFlush)?;
                self.owner_flush = false;
                let started = self.output_started;
                if let Some(label) = &self.owner_label { let label = label.clone(); self.queue(&label); }
                self.output_started = started;
            }
"""))
    binary = stage / "member-board"
    names = [n for n in libs if n.startswith("faction_")] + ["rustix", "zeroize", "toml", "base64", "native_link"]
    compile_unit(main, binary, names, "--test", "-L", f"dependency={stage}",
                 "-L", "native=" + str(Path(os.environ["OPENSSL_DIR"]) / "lib"))
    subprocess.run([binary, "owner_trial::", "--quiet"], check=True, timeout=40)
    print(binary, flush=True)
    print(stage, flush=True)
    return stage, libs, compile_unit

if __name__ == "__main__":
    os.umask(0o077)
    target = Path(os.environ["CARGO_TARGET_DIR"]).resolve(strict=True)
    if not (target / "OWNED").is_file() or target.stat().st_mode & 0o077:
        raise ValueError("private owned target required")
    build(target)
