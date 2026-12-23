"""Opt-in F471 or F1 Ergo loopback proof with synthetic disposable boards."""
import argparse
import base64
import hashlib
import os
from pathlib import Path
import re
import secrets
import signal
import socket
import ssl
import subprocess as sp
import sys
import tempfile
import time
from contextlib import closing, contextmanager

NAMES = ("blackbbs", "vaultbbs")
HOST = "127.0.0.1"
CONFIG_SHA256 = "a0a4b6c4defd230ca7147ce4bd575b3325d227cde31049b0146079d81f393589"


def policy(port):
    if type(port) is not int or not 1024 <= port <= 65535:
        raise ValueError("bad port")
    return {
        "server.listeners": f"""
        "{HOST}:{port}":
            tls:
                cert: fullchain.pem
                key: privkey.pem
            min-tls-version: 1.2""",
        "server.casemapping": '"ascii"',
        "server.relaymsg.enabled": "false",
        "server.proxy-allowed-from": "[]",
        "server.webirc": "[]",
        "accounts.require-sasl.enabled": "true",
        "accounts.require-sasl.exempted": "[]",
        "accounts.registration.enabled": "false",
        "accounts.registration.allow-before-connect": "false",
        "accounts.login-via-pass-command": "false",
        "accounts.nick-reservation.method": "strict",
        "accounts.nick-reservation.force-nick-equals-account": "false",
        "accounts.multiclient.enabled": "false",
        "accounts.multiclient.always-on": '"disabled"',
        "channels.default-modes": "+instC",
        "channels.registration.enabled": "false",
        "opers": "{}",
        "history.enabled": "false",
        "languages.enabled": "false",
        "api.enabled": "false",
        "webpush.enabled": "false",
        "allow-environment-overrides": "false",
    }


def rewrite(source, changes):
    """Replace entire subtrees of exact paths in the pinned default.yaml."""
    output, seen, parents = [], set(), []
    skip = None
    for line in source.splitlines():
        clean = line.lstrip(" ")
        indent = len(line) - len(clean)
        if not clean or clean.startswith("#"):
            continue
        if skip is not None and indent > skip:
            continue
        skip = None
        while parents and parents[-1][0] >= indent:
            parents.pop()
        match = re.match(r"^([a-zA-Z0-9-]+):", clean)
        if match:
            parents.append((indent, match[1]))
            key = ".".join(k for _, k in parents)
            if key in changes:
                if key in seen:
                    raise ValueError("duplicate config path")
                seen.add(key)
                skip = indent
                line = " " * indent + match[0] + " " + changes[key]
        output.append(line.rstrip())
    if seen != changes.keys():
        raise ValueError("missing config path")
    return "\n".join(output) + "\n"


def token(name, password):
    if name not in NAMES:
        raise ValueError("unknown account")
    return base64.b64encode(f"{name}\0{name}\0{password}".encode()).decode("ascii")


def client_context():
    ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_CLIENT)
    ctx.minimum_version = ssl.TLSVersion.TLSv1_2
    return ctx


@contextmanager
def connect(port, cert, name="ergo.test"):
    ctx = client_context()
    ctx.load_verify_locations(cafile=str(cert))
    with socket.create_connection((HOST, port), timeout=8) as raw:
        with ctx.wrap_socket(raw, server_hostname=name) as conn:
            yield conn


def f1_message(cmd):
    """Only the exact #500 synthetic journey may leave the TLS helper."""
    challenge = rb"[0-9a-f]{32}"
    pair = challenge + b" " + challenge
    pattern = (rb"PRIVMSG #shared :F1 (?:OFFER " + challenge
               + rb"|ACCEPT " + pair + rb"|READY " + pair + rb" [OS]"
               + rb"|WITHDRAW " + pair + rb" O|TEXT " + pair
               + rb" (?:O 1 raven live owner|S 1 raven live subscriber))")
    if not re.fullmatch(pattern, cmd):
        return False
    fields = cmd.split(b" :", 1)[1].split(b" ")
    return fields[1] == b"OFFER" or fields[2] != fields[3]


def pump(conn, source, sink, *, f1=False):
    """One verified stream per board. Reject any non-fixture message on egress."""
    with closing(conn.makefile("rb")) as reader:
        while frame := source.readline(514):
            if frame == b"R\n":
                reply = reader.readline(8704)
                if len(reply) > 8703 or not reply.endswith(b"\r\n"):
                    raise ValueError("invalid reply")
                sink.write(reply)
                sink.flush()
                continue
            if not re.fullmatch(rb"W[ -~]{1,510}\r\n", frame):
                raise ValueError("invalid frame")
            cmd = frame[1:-2]
            if cmd.startswith(b"PRIVMSG "):
                if f1:
                    allowed = f1_message(cmd)
                else:
                    allowed = re.fullmatch(
                        rb"PRIVMSG #shared :(?:(?:OFFER|ACCEPT) [0-9a-f]{32}|"
                        rb"F471 [0-9a-f]{32} (?:owner|subscriber) 1 same live (?:owner|subscriber))", cmd)
                if not allowed:
                    raise ValueError("non-fixture data")
            elif cmd not in (
                b"NAMES #shared", b"JOIN #shared", b"INVITE vaultbbs #shared",
                b"MODE #shared", b"MODE #shared +b", b"MODE #shared +b vaultbbs!*@*",
                b"MODE #shared -b vaultbbs!*@*", b"KICK #shared vaultbbs :fixture removal",
                b"PART #shared :fixture done",
            ) and cmd.partition(b" ")[0] not in (
                b"CAP", b"NICK", b"USER", b"AUTHENTICATE", b"PONG",
            ):
                raise ValueError("unexpected command")
            conn.sendall(frame[1:])


def wait_reply(reader, expected):
    for _ in range(100):
        line = reader.readline(8704)
        if not line.endswith(b"\r\n"):
            break
        if expected in line:
            return
    raise RuntimeError("missing service confirmation")


def bootstrap(port, cert, accounts, gate):
    for nick, password in accounts.items():
        with connect(port, cert) as conn, conn.makefile("rb") as reader:
            conn.sendall(f"PASS {gate}\r\nNICK {nick}\r\nUSER {nick} 0 * :fixture\r\n".encode())
            wait_reply(reader, b" 001 ")
            conn.sendall(f"NICKSERV REGISTER {password}\r\n".encode())
            wait_reply(reader, b"Account created")
            conn.sendall(b"QUIT :done\r\n")


def negatives(port, cert):
    try:
        with connect(port, cert, "wrong.test"):
            raise RuntimeError("accepted wrong TLS name")
    except ssl.SSLCertVerificationError as err:
        if err.verify_code != 62:  # X509_V_ERR_HOSTNAME_MISMATCH
            raise
    with connect(port, cert) as conn, conn.makefile("rb") as reader:
        conn.sendall(b"CAP LS 302\r\nNICK blackbbs\r\nUSER blackbbs 0 * :fixture\r\n"
                     b"CAP REQ :sasl account-tag extended-join\r\n")
        wait_reply(reader, b" ACK ")
        conn.sendall(b"AUTHENTICATE PLAIN\r\n")
        wait_reply(reader, b"AUTHENTICATE +")
        conn.sendall(b"AUTHENTICATE " + token("blackbbs", secrets.token_hex(20)).encode() + b"\r\n")
        wait_reply(reader, b" 904 ")
    print("wrong TLS hostname and invalid synthetic SASL proof rejected", flush=True)


def stop(proc):
    if proc.poll() is None:
        proc.terminate()
        try:
            proc.wait(timeout=5)
        except sp.TimeoutExpired:
            proc.kill()
            proc.wait(timeout=5)


@contextmanager
def service(root, daemon, port):
    proc = sp.Popen([daemon, "run", "--conf", "fixture.yaml", "--quiet"],
                    cwd=root, env={}, stdin=sp.DEVNULL, stdout=sp.DEVNULL, stderr=sp.DEVNULL)
    try:
        for _ in range(50):
            if proc.poll() is not None:
                raise RuntimeError("Ergo stopped during startup")
            check = sp.run(["lsof", "-nP", "-a", "-p", str(proc.pid), "-iTCP",
                            "-sTCP:LISTEN", "-Fn"], capture_output=True, timeout=3)
            listeners = [s for s in check.stdout.decode().splitlines() if s.startswith("n")]
            if listeners:
                if listeners != [f"n{HOST}:{port}"] or check.returncode:
                    raise RuntimeError("unexpected listener")
                break
            time.sleep(.1)
        else:
            raise RuntimeError("missing listener")
        yield
        if proc.poll() is not None:
            raise RuntimeError("unexpected service exit")
    finally:
        stop(proc)
        closed_listener(port)


def closed_listener(port):
    with socket.socket() as probe:
        probe.settimeout(1)
        if probe.connect_ex((HOST, port)) == 0:
            raise RuntimeError("listener remained")


def setup_result(report, name):
    choices = ("tagged", "absent") if name == "vaultbbs" else ("owner",)
    markers = [line for line in report.splitlines() if b"SETUP517" in line]
    if len(markers) != 1 or b"test result: ok. 1 passed;" not in report:
        raise ValueError("missing setup decision")
    for choice in choices:
        if markers[0] == b"SETUP517 prefix-differs invite=" + choice.encode():
            return choice
    raise ValueError("unknown setup decision")


def boards(root, binary, port, cert, accounts, *, f1=False, setup=False, terminal=None):
    if terminal:
        from irc_terminal import boards as terminal_boards
        return terminal_boards(root, binary, port, cert, accounts, terminal)
    children = []
    try:
        for name, password in accounts.items():
            directory = root / name
            directory.mkdir(mode=0o700)
            env = dict(TMPDIR=str(directory), FACTION_IRC_CERT=str(cert),
                       FACTION_IRC_PORT=str(port), FACTION_IRC_SIDE=name,
                       FACTION_IRC_AUTH=token(name, password),
                       FACTION_IRC_PYTHON=sys.executable, FACTION_IRC_TLS=str(Path(__file__).resolve()))
            test = ("shared_chat::independent::tests::service::board_adapter"
                    if f1 else "journey::board_adapter")
            if setup:
                test = "shared_chat::independent::tests::service::connection::live::service_setup"
            command = [binary, "--ignored", "--exact", test]
            if setup:
                command.append("--nocapture")
            proc = sp.Popen(command,
                            env=env, cwd=directory, stdin=sp.DEVNULL, stdout=sp.PIPE,
                            stderr=sp.STDOUT, start_new_session=True)
            children.append((proc, directory))
        deadline = time.monotonic() + 90
        phase = 1
        while time.monotonic() < deadline:
            if any(p.poll() not in (None, 0) for p, _ in children):
                for p, directory in children:
                    if p.poll() not in (None, 0):
                        # Only source locations. Never emit test or wire transcripts.
                        report = p.stdout.read()
                        locations = re.findall(rb"(?:verified_irc/|independent/tests/)([a-z_]+\.rs:\d+)", report)
                        print(directory.name, "phase", phase, locations[:3], flush=True)
                raise RuntimeError("board assertion")
            if all(p.poll() == 0 for p, _ in children):
                break
            if all((d / f"ready-{phase}").is_file() for _, d in children):
                for _, d in children:
                    (d / f"go-{phase}").touch(exist_ok=False)
                phase += 1
            time.sleep(.02)
        else:
            raise RuntimeError("board timeout")
        for p, directory in children:
            report = p.stdout.read()
            if setup:
                result = setup_result(report, directory.name)
                if directory.name == "vaultbbs":
                    print("Subscriber invitation tag:", result)
            if b"test result: ok. 1 passed;" not in report or phase != (4 if setup else 7):
                raise RuntimeError("incomplete journey")
            if any(directory.iterdir()):
                raise RuntimeError("leftover board state")
        if setup:
            print("Both boards refused the service prefix before F1 handoff")
        else:
            print("two independent boards passed all six checkpoints", flush=True)
    finally:
        for p, _ in children:
            if p.poll() is None:
                try:
                    os.killpg(p.pid, signal.SIGTERM)
                except ProcessLookupError:
                    pass
            stop(p)
            p.stdout.close()


def run(args, root):
    daemon = args.daemon.resolve(strict=True)
    binary = args.test_binary.resolve(strict=True)
    source = args.config.read_bytes()
    if hashlib.sha256(source).hexdigest() != CONFIG_SHA256:
        raise ValueError("unexpected Ergo configuration")
    with socket.socket() as probe:
        probe.bind((HOST, 0))
        port = probe.getsockname()[1]
    final = policy(port)
    config = root / "fixture.yaml"
    cert = root / "fullchain.pem"
    (root / "OWNED").write_text("524\n" if args.terminal else "517\n" if args.setup else "500\n" if args.f1 else "471\n")
    (root / "ergo.motd").write_text("Synthetic fixture\n")
    sp.run(["openssl", "req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "1",
            "-subj", "/CN=ergo.test", "-addext", "subjectAltName=DNS:ergo.test",
            "-addext", "basicConstraints=critical,CA:TRUE", "-keyout", "privkey.pem",
            "-out", cert], cwd=root, capture_output=True, timeout=10, check=True)
    gate = secrets.token_hex(20)
    digest = sp.run([daemon, "genpasswd"], cwd=root, input=(gate + "\n").encode(),
                    env={}, capture_output=True, timeout=5, check=True).stdout.decode().strip()
    if not re.fullmatch(r"\$2[aby]\$\d\d\$[./A-Za-z0-9]{53}", digest):
        raise RuntimeError("bad gate hash")
    setup = final.copy()
    setup["accounts.registration.enabled"] = "true"
    setup["accounts.require-sasl.enabled"] = "false"
    setup["server.name"] = f'ergo.test\n    password: "{digest}"'
    config.write_text(rewrite(source.decode(), setup))
    sp.run([daemon, "initdb", "--conf", "fixture.yaml"], cwd=root, env={},
           capture_output=True, check=True, timeout=10)
    accounts = {name: secrets.token_hex(20) for name in NAMES}
    with service(root, daemon, port):
        bootstrap(port, cert, accounts, gate)
    print("password-gated bootstrap stopped", flush=True)
    config.write_text(rewrite(source.decode(), final))
    with service(root, daemon, port):
        negatives(port, cert)
        boards(root, binary, port, cert, accounts, f1=args.f1, setup=args.setup, terminal=args.terminal)
    closed_listener(port)


def main():
    os.umask(0o077)
    if sys.argv[1:] in (["--stream"], ["--stream", "--f1"]):
        with connect(int(os.environ["FACTION_IRC_PORT"]), os.environ["FACTION_IRC_CERT"]) as conn:
            sys.stdout.buffer.write(b"READY\n")
            sys.stdout.buffer.flush()
            pump(conn, sys.stdin.buffer, sys.stdout.buffer, f1="--f1" in sys.argv[1:])
        return
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--setup", action="store_true", help="compare real setup with the offline gate")
    mode.add_argument("--f1", action="store_true", help="run the independent #500 F1 journey")
    mode.add_argument("--terminal", choices=("plain", "ansi"), help="run the configured terminal journey")
    for flag in ("--daemon", "--config", "--test-binary"):
        parser.add_argument(flag, type=Path, required=True)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="irc524-" if args.terminal else "irc517-" if args.setup else "irc500-" if args.f1 else "irc471-") as directory:
        run(args, Path(directory))
    if Path(directory).exists():
        raise RuntimeError("fixture cleanup failed")
    print("listener closed, child processes reaped, temporary state removed")


if __name__ == "__main__":
    try:
        main()
    except Exception as error:
        import traceback
        print(type(error).__name__, [frame.lineno for frame in traceback.extract_tb(error.__traceback__)
                                     if frame.filename == __file__], file=sys.stderr)
        sys.exit(1)
