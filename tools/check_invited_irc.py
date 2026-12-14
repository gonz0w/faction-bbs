"""Opt-in #100 interop experiment. Use only the documented test binaries."""
import argparse
import os
import secrets
import socket
import ssl
import subprocess
import tempfile
import time
from contextlib import ExitStack
from dataclasses import dataclass, field
from pathlib import Path

LOCAL = "127.0.0.1"


@dataclass
class Node:
    name: str
    config: Path
    port: int
    tls: int
    password: str = field(repr=False)


def private(path, data):
    with path.open("x", encoding="ascii") as out:
        os.fchmod(out.fileno(), 0o600)
        out.write(data)


def configure(root, ports):
    if len(ports) != 4 or len(set(ports)) != 4 or any(
            type(p) is not int or not 1024 <= p <= 65535 for p in ports):
        raise ValueError("invalid listener set")
    nodes = [Node(name, root / f"{name}.conf", *pair, secrets.token_hex(12))
             for name, pair in zip(("owner", "subscriber"), (ports[:2], ports[2:]))]
    links = {n.name: secrets.token_hex(12) for n in nodes}
    for node, peer in (nodes, nodes[::-1]):
        private(root / f"{node.name}.pass", node.password)
        private(root / f"{node.name}.port", str(node.port))
        dial = "" if node.name == "owner" else (
            f"Host = {LOCAL}\nBind = {LOCAL}\nPort = {peer.tls}\n")
        private(node.config, f"""[Global]
Name = {node.name}.test
Info = test
Listen = {LOCAL}
Ports = {node.port}
Password = {node.password}
PidFile = {root}/{node.name}.pid
MotdPhrase = test
[Limits]
ConnectRetry = 5
MaxConnections = 8
MaxConnectionsIP = 6
MaxJoins = 2
[Options]
DNS = no
Ident = no
[SSL]
Ports = {node.tls}
CAFile = {root}/{peer.name}.crt
CertFile = {root}/{node.name}.crt
KeyFile = {root}/{node.name}.key
[Server]
Name = {peer.name}.test
MyPassword = {links[node.name]}
PeerPassword = {links[peer.name]}
SSLConnect = yes
SSLVerify = yes
{dial}""")
    return nodes


def stop(proc):
    if proc.poll() is None:
        proc.terminate()
    try:
        proc.wait(timeout=3)
    except subprocess.TimeoutExpired:
        proc.kill()
        proc.wait(timeout=3)


def linked(lines):
    replies = [line.split() for line in lines if line.startswith(b":owner.test ")]
    return (b":owner.test CAP * LS :multi-prefix" in lines
            and any(row[1:3] == [b"001", b"audit"] for row in replies)
            and {row[3] for row in replies if row[1:3] == [b"364", b"audit"]
                 and row[4:5] == [b"owner.test"]} == {b"owner.test", b"subscriber.test"}
            and any(row[1:3] == [b"365", b"audit"] for row in replies))


def observe(owner):
    context = ssl.create_default_context(cafile=str(owner.config.with_suffix(".crt")))
    deadline = time.monotonic() + 25
    with socket.create_connection((LOCAL, owner.tls), timeout=3) as sock, \
            context.wrap_socket(sock, server_hostname="owner.test") as client, \
            client.makefile("rb") as stream:
        client.sendall((f"CAP LS 302\r\nPASS {owner.password}\r\nNICK audit\r\n"
                        "USER audit 0 * :audit\r\nCAP END\r\n").encode("ascii"))
        lines = []
        for _ in range(128):
            if time.monotonic() >= deadline:
                break
            client.settimeout(deadline - time.monotonic())
            line = stream.readline(513)
            if not line.endswith(b"\r\n") or len(line) > 512:
                raise ValueError("invalid probe response")
            line = line[:-2]
            if line.startswith(b"PING "):
                client.sendall(b"PONG " + line[5:] + b"\r\n")
                continue
            lines.append(line)
            if line.startswith(b":owner.test 001 audit "):
                client.sendall(b"LINKS\r\n")
            elif line.startswith(b":owner.test 365 audit "):
                if linked(lines):
                    print("TLS probe", client.version(), "CAP multi-prefix, both LINKS verified")
                    return
                lines = [row for row in lines if not row.startswith(
                    (b":owner.test 364 ", b":owner.test 365 "))]
                time.sleep(1)
                client.sendall(b"LINKS\r\n")
        raise TimeoutError("missing CAP or LINKS", sorted(
            {row.split()[1] for row in lines if row.startswith(b":owner.test ")
             and len(row.split()) > 1 and row.split()[1].isdigit()}))


def listeners(proc, node):
    expected = {f"n{LOCAL}:{port}" for port in (node.port, node.tls)}
    for _ in range(40):
        if proc.poll() is not None:
            break
        result = subprocess.run(["lsof", "-nP", "-a", "-p", str(proc.pid), "-iTCP",
                                 "-sTCP:LISTEN", "-Fn"], capture_output=True, timeout=2)
        found = {line for line in result.stdout.decode().splitlines() if line.startswith("n")}
        if found == expected:
            return
        if found - expected:
            raise RuntimeError("unexpected listener")
        time.sleep(.1)
    raise RuntimeError("missing listener")


def alt_names(name):
    # ngIRCd 29 calls X509_VERIFY_PARAM_set1_host even for numeric Host.
    return f"subjectAltName=DNS:{name}.test,IP:{LOCAL},DNS:{LOCAL}"


def run(daemon, test_binary, root):
    version = subprocess.check_output([daemon, "--version"], timeout=3, stderr=subprocess.STDOUT)
    if not version.startswith(b"ngIRCd 29-IRCPLUS+SSL-"):
        raise ValueError("expected ngIRCd 29 with IRC+ and TLS")
    with ExitStack() as reserved:
        ports = []
        for _ in range(128):
            sock = reserved.enter_context(socket.socket())
            sock.bind((LOCAL, 0))
            port = sock.getsockname()[1]
            if port >= 49152:
                ports.append(port)
            if len(ports) == 4:
                break
        nodes = configure(root, ports)
        for node in nodes:
            subprocess.run(["openssl", "req", "-x509", "-newkey", "rsa:2048", "-noenc",
                            "-days", "1", "-subj", f"/CN={node.name}.test", "-addext",
                            alt_names(node.name), "-addext",
                            "basicConstraints=critical,CA:TRUE", "-out", f"{node.name}.crt",
                            "-keyout", f"{node.name}.key"], cwd=root, timeout=10, check=True,
                           stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    with ExitStack() as cleanup:
        processes = []
        for node in nodes:
            proc = subprocess.Popen([daemon, "-n", "-f", node.config], cwd=root,
                                    stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                                    stderr=subprocess.DEVNULL)
            cleanup.callback(stop, proc)
            processes.append(proc)
            listeners(proc, node)
        observe(nodes[0])
        for node, proc in zip(nodes, processes):
            rss = subprocess.check_output(["ps", "-o", "rss=", "-p", str(proc.pid)], timeout=3)
            print(node.name, "linked RSS (KiB)", int(rss))
        result = subprocess.run([test_binary, "--ignored", "--exact", "wire::two_boards_over_irc"],
                                env=dict(os.environ, FACTION_IRC_FIXTURE=str(root)), cwd=root,
                                capture_output=True, timeout=90)
        if result.returncode or b"test result: ok. 1 passed;" not in result.stdout:
            for line in result.stdout.splitlines():
                if b"panicked at " in line:
                    location = line.split(b"panicked at ")[1].split(b":")
                    if len(location) >= 3 and location[1].isdigit():
                        print("test panic at source line", int(location[1]))
            raise RuntimeError("wire proof failed or skipped")
        for node, proc in zip(nodes, processes):
            listeners(proc, node)
    for port in ports:
        with socket.socket() as check:
            check.settimeout(1)
            if check.connect_ex((LOCAL, port)) == 0:
                raise RuntimeError("listener still active")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--daemon", type=Path, required=True)
    parser.add_argument("--test-binary", type=Path, required=True)
    args = parser.parse_args()
    os.umask(0o077)
    with tempfile.TemporaryDirectory(prefix="faction-irc-", dir="/tmp") as tmp:
        run(args.daemon.resolve(strict=True), args.test_binary.resolve(strict=True), Path(tmp))
    print("Two-board wire test passed, servers stopped and fixture removed.")
