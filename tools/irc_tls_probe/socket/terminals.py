"""Issue #489 guest-only two-PTY local-work witness. Never log terminal content."""
import argparse
from contextlib import ExitStack
import re
import json
import os
from pathlib import Path
import pty
import select
import subprocess
import tempfile
import time
import tty

OUTPUT_LIMIT = 262144
RESPONSE_LIMIT = 1.0


def audit(data, side, ansi):
    assert len(data) <= OUTPUT_LIMIT, "terminal output budget"
    assert (b"PRIVATE-B" if side == 0 else b"PRIVATE-A") not in data, "private destination"
    plain = data.replace(b"\x1b[2K", b"") if ansi else data
    assert b"\x1b" not in plain, "unexpected terminal control"


class Screen:
    def __init__(self, stack, side):
        self.side = side
        self.master, slave = pty.openpty()
        stack.callback(os.close, self.master)
        stack.callback(os.close, slave)
        tty.setraw(slave)
        os.set_blocking(self.master, False)
        self.path = os.ttyname(slave)
        self.seen = b""
        self.pending = b""
        self.lines = set()

    def read(self):
        try:
            chunk = os.read(self.master, 4096)
        except BlockingIOError:
            return
        assert chunk, "closed terminal"
        self.seen += chunk
        # Audit complete lines: ANSI clear sequences may be split across reads.
        assert len(self.seen) <= OUTPUT_LIMIT, "terminal output budget"
        self.pending += chunk
        while b"\n" in self.pending:
            line, self.pending = self.pending.split(b"\n", 1)
            audit(line, self.side, self.side == 1)
            line = line.replace(b"\x1b[2K", b"").strip(b"\r")
            self.lines.add(line)

    def send(self, data):
        assert len(data) <= 64
        assert os.write(self.master, data) == len(data), "partial terminal input"


def timings(stdout):
    """Return only known numeric counters from the test runner."""
    header = ("setup_us", "elapsed_us", "sweeps", "max_start_to_start_us",
              "max_work_us", "max_poll_us")
    counters = ("calls", "connect_calls", "max_bytes", "max_native_ns",
                "application_written", "partial_writes", "write_wants",
                "pending_reads", "eagain", "frames")
    pattern = ("active " + " ".join(key + r"=([0-9]+)" for key in header)
               + r" tls=Metrics \{ " + ", ".join(key + r": ([0-9]+)" for key in counters)
               + r" \}$")
    rows = re.findall(pattern.encode(), stdout, re.MULTILINE)
    assert len(rows) == 1, "missing or ambiguous timing"
    return dict(zip(header + counters, map(int, rows[0]), strict=True))


def run(binary):
    with ExitStack() as stack:
        directory = stack.enter_context(tempfile.TemporaryDirectory(prefix="socket489-"))
        Path(directory, "OWNED").write_text("489\n")
        screens = [Screen(stack, i) for i in range(2)]
        forwarded = ("PATH", "LD_LIBRARY_PATH", "DYLD_LIBRARY_PATH", "IRC_TLS_FIXTURES",
                     "OPENSSL_CONF", "OPENSSL_MODULES", "OPENSSL_ENGINES", "SSL_CERT_FILE", "SSL_CERT_DIR")
        env = {key: os.environ[key] for key in forwarded if key in os.environ}
        env.update(TMPDIR=directory, OWNER_PTY=screens[0].path, SUBSCRIBER_PTY=screens[1].path)
        process = subprocess.Popen([str(binary), "--ignored", "--exact", "tests::active_sessions", "--nocapture"],
                                   env=env, cwd=directory, stdin=subprocess.DEVNULL,
                                   stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        outstanding = {}
        latencies = {"self": [], "peer": []}
        sent = [0, 0]
        phases = {"busy": 0, "quiet": 0}
        try:
            def pump(timeout):
                ready, _, _ = select.select([s.master for s in screens], [], [], timeout)
                for s in screens:
                    if s.master in ready:
                        s.read()
                now = time.monotonic()
                for key, started in list(outstanding.items()):
                    destination, origin, marker = key
                    if marker in screens[destination].lines:
                        elapsed = now - started
                        assert elapsed <= RESPONSE_LIMIT, "local response deadline"
                        latencies["self" if destination == origin else "peer"].append(elapsed)
                        del outstanding[key]
                    else:
                        assert now - started <= RESPONSE_LIMIT, "missing local response"

            setup_deadline = time.monotonic() + 90
            while not all(b"READY" in s.lines for s in screens):
                assert process.poll() is None and time.monotonic() < setup_deadline, "local setup failed"
                pump(.02)
            # Privacy markers go only through each member's separate private channel.
            for side, s in enumerate(screens):
                s.send(b"/private PRIVATE-" + bytes([65 + side]) + b"\n")
            start = time.monotonic()
            next_send = start
            while time.monotonic() - start < 4.0:
                now = time.monotonic()
                quiet = int((now-start) / .25) % 2 == 1
                if now >= next_send:
                    phase = "quiet" if quiet else "busy"
                    phases[phase] += 1
                    for side, s in enumerate(screens):
                        marker = f"LOCAL-{'AB'[side]}-{sent[side]}".encode()
                        # Erase a real draft through LineEditor before submitting.
                        s.send(b"DRAFT" + b"\x7f" * 5 + b"/say " + marker + b"\n")
                        for destination in range(2):
                            outstanding[(destination, side, marker)] = now
                        sent[side] += 1
                    next_send = now + (.16 if quiet else .025)
                pump(.005)
            closing_deadline = time.monotonic() + 7
            while not all(b"CLOSED" in s.lines for s in screens):
                assert time.monotonic() < closing_deadline, "missing local cleanup"
                pump(.01)
            stdout, stderr = process.communicate(timeout=5)
            assert process.returncode == 0 and b"1 passed" in stdout, "fixture failed"
            assert not outstanding, "undelivered local input"
            assert min(sent) >= 8 and min(phases.values()) > 0, "insufficient local activity"
            for side, s in enumerate(screens):
                audit(s.seen, side, side == 1)
                assert b"PRIVATE-" + bytes([65+side]) in s.lines, "missing private local work"
            assert not Path(directory, "local489").exists(), "Board fixture remained"
            metrics = {"sent": sent, "phases": phases, "scheduling": timings(stdout)}
            for kind, values in latencies.items():
                assert len(values) == sum(sent), "incomplete response accounting"
                ordered = sorted(values)
                metrics[kind] = {"responses": len(values), "max_ms": round(max(values)*1000, 3),
                                 "p95_ms": round(ordered[int((len(ordered)-1)*.95)]*1000, 3)}
        finally:
            if process.poll() is None:
                process.kill()
                process.wait(timeout=5)
            process.stdout.close()
            process.stderr.close()
    assert not Path(directory).exists(), "harness fixture remained"
    print(json.dumps({"local_terminals": metrics, "cleanup": True}, sort_keys=True))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    args = parser.parse_args()
    try:
        run(args.binary.resolve(strict=True))
    except Exception as failure:
        # Deliberately omit exception text, subprocess output and terminal buffers.
        print("FAIL local terminals", type(failure).__name__)
        raise SystemExit(1) from None
