"""Manual loopback-only NNTP research. Requires a Python with stdlib nntplib."""
import argparse
import io
import os
import re
import resource
import socket
import ssl
import subprocess
import sys
import tempfile
import threading
import time
from concurrent.futures import ThreadPoolExecutor
from contextlib import ExitStack
from pathlib import Path

LOCAL = "127.0.0.1"
GROUP = "faction.invited"
LIMIT = 24 * 1024
SIDES = ("owner", "subscriber")


def require(ok, message):
    if not ok:
        raise ValueError(message)


def check_offer(article, side):
    """Defence in depth on trusted Rust output. Rust owns full v2 validation."""
    require(side in SIDES and 0 < len(article) <= LIMIT, "invalid offer")
    head, sep, body = article.partition(b"\r\n\r\n")
    require(sep and body and len(head) <= 4096 and article.endswith(b"\r\n"),
            "incomplete article")
    for line in article.split(b"\r\n"):
        require(len(line) <= 998 and all(32 <= c < 127 for c in line), "bad line")
    fields = {}
    for line in head.split(b"\r\n"):
        name, sep, value = line.partition(b": ")
        require(sep and name in (b"Message-ID", b"Newsgroups", b"Path", b"From",
                                 b"Subject", b"Date", b"References", b"MIME-Version",
                                 b"Content-Type", b"Content-Transfer-Encoding")
                and name not in fields, "unexpected header")
        fields[name] = value
    require(fields.get(b"Newsgroups") == GROUP.encode()
            and fields.get(b"Path") == side.encode() + b".invalid!not-for-mail",
            "wrong publication target")
    mid = fields.get(b"Message-ID", b"")
    require(re.fullmatch(rb"<[\w.+-]{1,64}@" + side.encode() + rb"\.invalid>", mid),
            "wrong message identifier")
    return mid


class Reader:
    """Single publication, one ephemeral article number, no general news spool."""
    def __init__(self, article, side):
        self.mid = check_offer(article, side)
        self.block = b"".join((b"." if line.startswith(b".") else b"") + line
                              for line in article.splitlines(keepends=True)) + b".\r\n"
        self.removed = threading.Event()
        self.selected = False

    def remove(self):
        self.removed.set()

    def reply(self, raw):
        if self.removed.is_set():
            return b"400 unavailable\r\n"
        require(re.fullmatch(rb"[\x20-\x7e]{1,510}\r\n", raw), "invalid command")
        command = raw[:-2]
        if command == b"CAPABILITIES":
            return b"101 capability list\r\nVERSION 2\r\n.\r\n"
        if command.startswith(b"GROUP "):
            self.selected = command == b"GROUP faction.invited"
            if self.selected:
                return b"211 1 1 1 faction.invited\r\n"
            return b"411 no such group\r\n"
        if command == b"POST":
            return b"440 posting not permitted\r\n"
        if command.startswith(b"ARTICLE "):
            if not self.selected:
                return b"412 no group selected\r\n"
            if command != b"ARTICLE 1":
                return b"423 no such article\r\n"
            return b"220 1 " + self.mid + b" article\r\n" + self.block
        if command == b"QUIT":
            return b"205 closing\r\n"
        return b"500 unsupported\r\n"


class BoundedArticle(io.BytesIO):
    def write(self, data):
        require(self.tell() + len(data) <= LIMIT, "article exceeds profile")
        return super().write(data)


def credentials(root, side):
    cert = root / (side + ".crt")
    key = root / (side + ".key")
    subprocess.run(["openssl", "req", "-x509", "-newkey", "rsa:2048", "-nodes",
                    "-subj", "/CN=" + side + ".invalid", "-days", "1",
                    "-addext", "subjectAltName=IP:" + LOCAL,
                    "-addext", "basicConstraints=critical,CA:TRUE",
                    "-keyout", key, "-out", cert], check=True, timeout=10,
                   stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    return cert, key


def context(server, local, peer):
    protocol = ssl.PROTOCOL_TLS_SERVER if server else ssl.PROTOCOL_TLS_CLIENT
    ctx = ssl.SSLContext(protocol)
    ctx.minimum_version = ssl.TLSVersion.TLSv1_2
    ctx.verify_mode = ssl.CERT_REQUIRED
    if not server:
        ctx.check_hostname = True
    ctx.load_verify_locations(cafile=str(peer[0]))
    if local:
        ctx.load_cert_chain(*local)
    return ctx


def serve(listener, tls, reader):
    """Serve one connection. Reject failed TLS before sending the greeting."""
    raw, _ = listener.accept()
    sent = received = 0
    with raw:
        raw.settimeout(3)
        try:
            conn = tls.wrap_socket(raw, server_side=True)
        except ssl.SSLError:
            return None
        with conn, conn.makefile("rb") as stream:
            greeting = b"201 read only\r\n"
            conn.sendall(greeting)
            sent += len(greeting)
            for _ in range(12):
                line = stream.readline(513)
                received += len(line)
                response = reader.reply(line)
                conn.sendall(response)
                sent += len(response)
                if response.startswith((b"205 ", b"400 ")):
                    return conn.version(), sent + received
    raise ValueError("command limit reached")


def denied(call, code):
    import nntplib
    try:
        call()
    except nntplib.NNTPError as exc:
        require(exc.response.startswith(code + " "), "wrong NNTP refusal")
        return
    raise ValueError("expected NNTP refusal")


def expect_tls_denial(connect, server, error):
    try:
        admitted = connect()
    except error:
        require(server.result(timeout=5) is None, "server accepted an invalid TLS session")
        return
    admitted.quit()
    raise ValueError("unexpected NNTP admission")


def transfer(source, target, side, certs):
    import nntplib
    other = "subscriber" if side == "owner" else "owner"
    with (source / "offer.article").open("rb") as stream:
        article = stream.read(LIMIT + 1)
    require(b"PRIVATE101" not in article and b"faction.local." not in article
            and b"\r\n.dot-stuff" in article, "outbound control failed")
    server = context(True, certs[side], certs[other])
    client = context(False, certs[other], certs[side])
    total = 0
    with socket.socket() as listener, ThreadPoolExecutor(max_workers=1) as pool:
        listener.bind((LOCAL, 0))
        listener.listen(1)
        listener.settimeout(4)
        port = listener.getsockname()[1]

        def connect(ctx):
            return nntplib.NNTP_SSL(LOCAL, port, ssl_context=ctx, usenetrc=False, timeout=3)

        # Neither an anonymous reader nor a client trusting a different board
        # may see the greeting. A timeout is not a certificate rejection.
        anonymous = context(False, None, certs[side])
        wrong_anchor = context(False, certs[other], certs[other])
        for bad, error in ((anonymous, ssl.SSLError),
                           (wrong_anchor, ssl.SSLCertVerificationError)):
            failed = pool.submit(serve, listener, server, Reader(article, side))
            expect_tls_denial(lambda: connect(bad), failed, error)

        for dest in ("incoming.article", "replay.article"):
            reader = Reader(article, side)
            serving = pool.submit(serve, listener, server, reader)
            with connect(client) as peer:
                require(peer.getwelcome().startswith("201 "), "reader must be read-only")
                denied(lambda: peer.group("faction.private"), "411")
                denied(lambda: peer.article(1), "412")
                denied(lambda: peer.post(b""), "440")
                require(peer.group(GROUP)[1:] == (1, 1, 1, GROUP), "wrong group range")
                denied(lambda: peer.article(2), "423")
                buf = BoundedArticle()
                response, info = peer.article(1, file=buf)
                require(response.startswith("220 ") and info.number == 1
                        and info.message_id.encode("ascii") == reader.mid
                        and buf.getvalue() == article, "NNTP transfer changed article")
                if dest == "replay.article":
                    reader.remove()
                    denied(lambda: peer.article(1), "400")
            version, count = serving.result(timeout=5)
            total += count
            stage = target / "pending"
            with stage.open("xb") as out:
                out.write(buf.getvalue())
            stage.rename(target / dest)
    with socket.socket() as probe:
        probe.settimeout(1)
        require(probe.connect_ex((LOCAL, port)) != 0, "listener still active")
    print(side, version, "article bytes", len(article), "NNTP bytes incl. replay", total)


def passed(status, output):
    return status == 0 and b"test result: ok. 1 passed; 0 failed;" in output


def stop(proc):
    if proc.poll() is None:
        proc.kill()
    proc.wait(timeout=3)


def run(binary, root):
    certs = {side: credentials(root, side) for side in SIDES}
    nodes = {side: root / side for side in SIDES}
    with ExitStack() as cleanup:
        children = {}
        for side, node in nodes.items():
            node.mkdir(mode=0o700)
            child = subprocess.Popen([binary, "board_peer", "--ignored", "--exact"],
                                     env={"FACTION_NEWS_SIDE": side,
                                          "FACTION_NEWS_NODE": str(node), "TMPDIR": str(node)},
                                     cwd=node, stdin=subprocess.DEVNULL,
                                     stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
            cleanup.callback(stop, child)
            children[side] = child
        deadline = time.monotonic() + 30
        for side, other in (SIDES, SIDES[::-1]):
            while not (nodes[side] / "offer.article").exists():
                require(children[side].poll() is None, "board exited before offering")
                require(time.monotonic() < deadline, "offer timeout")
                time.sleep(.02)
            transfer(nodes[side], nodes[other], side, certs)
        for child in children.values():
            output, _ = child.communicate(timeout=6)
            require(passed(child.returncode, output), "board verification failed or skipped")


if __name__ == "__main__":
    import nntplib
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--test-binary", required=True, type=Path)
    args = parser.parse_args()
    os.umask(0o077)
    with tempfile.TemporaryDirectory(prefix="faction-news-") as folder:
        root = Path(folder).resolve()
        (root / "OWNED").write_text("101\n", encoding="ascii")
        run(args.test_binary.resolve(strict=True), root)
        print("retained fixture bytes before teardown",
              sum(p.stat().st_size for p in root.rglob("*") if p.is_file()))
    require(not root.exists(), "fixture teardown failed")
    for name, who in (("harness", resource.RUSAGE_SELF), ("largest child", resource.RUSAGE_CHILDREN)):
        r = resource.getrusage(who)
        print(name, "maxrss", r.ru_maxrss, "bytes" if sys.platform == "darwin" else "KiB",
              "CPU seconds", round(r.ru_utime + r.ru_stime, 3))
    print("Both independent board tests passed. Listeners closed and fixture removed.")
