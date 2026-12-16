"""Exercise the opt-in two-PTY shared chat fixture. Never log terminal content."""
import argparse
import fcntl
import os
from pathlib import Path
import pty
import select
import struct
import subprocess
import tempfile
import termios
import time
import tty
from contextlib import ExitStack

LOCAL = "chat[#shared]> "
CHOICE = "chat[choose]> "
CONFIRM = "Join shared?> "
SHARED = "shared[#shared]> "


def audit(data, ansi, private, forbidden=(b"DRAFT-B", b"FAILED-LINE", b"UNCONFIRMED", b"faction-file:")):
    for marker in (private, *forbidden):
        if marker in data:
            raise AssertionError("private data crossed destinations")
    plain = data.replace(b"\x1b[2K", b"") if ansi else data
    if b"\x1b" in plain:
        raise AssertionError("unexpected terminal control")


class Screen:
    def __init__(self, stack, ansi):
        self.master, slave = pty.openpty()
        stack.callback(os.close, self.master)
        stack.callback(os.close, slave)
        self.path = os.ttyname(slave)
        self.resize(80)
        if ansi:
            tty.setraw(slave)
        self.pending = b""
        self.seen = b""

    def resize(self, columns):
        fcntl.ioctl(self.master, termios.TIOCSWINSZ, struct.pack("HHHH", 24, columns, 0, 0))

    def read(self, timeout):
        if not select.select([self.master], [], [], timeout)[0]:
            return
        chunk = os.read(self.master, 8192)
        if not chunk or len(self.seen) + len(chunk) > 131072:
            raise AssertionError("closed terminal or output budget exceeded")
        self.pending += chunk
        self.seen += chunk

    def expect(self, text):
        end = time.monotonic() + 5
        while text.encode() not in self.pending:
            if time.monotonic() > end:
                raise AssertionError("missing terminal response")
            self.read(.1)
        self.pending = self.pending.split(text.encode(), 1)[1]

    def type(self, body):
        os.write(self.master, body.encode())

    def command(self, line, response):
        self.type(line + "\n")
        self.expect(response)

    def preview(self):
        self.command("/shared", "Shared #shared")
        for item in ("Owner blackout", "Invited board vault", "both operators", "Type JOIN", CONFIRM):
            self.expect(item)

    def join(self):
        self.preview()
        self.command("JOIN", SHARED)


def exchange(a, b, control, ansi):
    for screen, marker in ((a, "PRIVATE-A"), (b, "PRIVATE-B")):
        screen.expect(LOCAL)
        screen.command("/join #shared", "Local channel")
        screen.expect(LOCAL)
        screen.command(marker, "Local sent")
        screen.expect(LOCAL)
    for answer in ("", "no", "/cancel"):
        a.preview()
        a.command(answer, CHOICE)
        a.command("UNCONFIRMED", CHOICE)
    a.preview()
    control(b"r")  # replace the binding while the question is still visible
    a.command("JOIN", CHOICE)
    a.command("/local", LOCAL)
    a.join()
    b.join()
    a.command("hello across boards", "Handed off")
    a.expect(SHARED)
    if not ansi:
        b.read(.15)
        assert b"hello across boards" not in b.pending
        b.type("/poll\n")
    b.expect("raven@blackout: hello across boards")
    b.expect(SHARED)
    b.command("reply from vault", "Handed off")
    b.expect(SHARED)
    if not ansi:
        a.type("\n")
    a.expect("raven@vault: reply from vault")
    a.expect(SHARED)
    for denied in ("faction-file:bad", "/history", "/who", "/join #shared"):
        a.command(denied, SHARED)
    a.command("/part", CHOICE)
    a.command("/local", LOCAL)
    if ansi:
        # A separate explicit action while the local editor holds a draft.
        a.type("DRAFT-A")
        a.expect(LOCAL + "DRAFT-A")
        control(b"p")
        a.expect("Shared #shared")
        a.expect(CONFIRM)
        a.command("JOIN", SHARED)
        a.command("/part", CHOICE)
        a.command("/local", LOCAL + "DRAFT-A")
        a.type("\x7f" * 7)
        a.expect(LOCAL)
        a.pending = b""
    a.join()
    a.resize(40)
    a.command("/poll", SHARED)
    a.type("FAILED-LINE")
    if ansi:
        a.expect(SHARED + "FAILED-LINE")
    control(b"d")
    a.command("", CHOICE)
    a.command("UNCONFIRMED", CHOICE)
    b.command("/poll", CHOICE)
    control(b"r")
    a.join()
    b.join()
    a.command("/quit", "Chat closed")
    control(b"v")  # revisit while keeping the same social lease
    a.expect(LOCAL)
    a.join()
    control(b"k")
    a.command("/poll", CHOICE)
    control(b"g")
    a.join()
    b.command("/part", CHOICE)
    b.command("/local", LOCAL)
    b.type("DRAFT-B")
    a.command("/quit", "Chat closed")
    if ansi:
        b.expect(LOCAL + "DRAFT-B")
        b.resize(30)
        b.expect("Chat closed")
    else:
        b.type("\x15/quit\n")  # erase the cooked draft before quitting
        b.expect("Chat closed")
    audit(a.seen, ansi, b"PRIVATE-B", (b"DRAFT-B",))
    audit(b.seen, ansi, b"PRIVATE-A", (b"DRAFT-A", b"FAILED-LINE", b"UNCONFIRMED", b"faction-file:"))


def run(binary, ansi):
    with ExitStack() as stack:
        directory = stack.enter_context(tempfile.TemporaryDirectory(prefix="chat478-"))
        Path(directory, "OWNED").write_text("478\n")
        a, b = Screen(stack, ansi), Screen(stack, ansi)
        env = dict(TMPDIR=directory, OWNER_PTY=a.path, SUBSCRIBER_PTY=b.path,
                   CHAT_MODE="ansi" if ansi else "plain")
        test = subprocess.Popen([binary, "--ignored", "--exact", "two_terminals", "--nocapture"],
                                env=env, cwd=directory, stdin=subprocess.PIPE,
                                stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, bufsize=0)
        try:
            def control(action):
                test.stdin.write(action)
                end = time.monotonic() + 3
                while time.monotonic() < end:
                    if select.select([test.stdout], [], [], .1)[0]:
                        line = test.stdout.readline(256)
                        if line.endswith(b"SYNC\n"):
                            return
                        if not line:
                            break
                raise AssertionError("fixture control failed")

            exchange(a, b, control, ansi)
            control(b"q")
            if test.wait(timeout=5) or b"1 passed" not in test.stdout.read():
                raise AssertionError("fixture failed")
        finally:
            if test.poll() is None:
                test.kill()
                test.wait(timeout=5)
            test.stdin.close()
            test.stdout.close()
    if Path(directory).exists():
        raise AssertionError("temporary state remained")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    args = parser.parse_args()
    for mode in (False, True):
        try:
            run(args.binary.resolve(strict=True), mode)
        except Exception as failure:
            import traceback
            print("FAIL", "ANSI" if mode else "plain", type(failure).__name__,
                  [f.lineno for f in traceback.extract_tb(failure.__traceback__) if f.filename == __file__])
            raise SystemExit(1) from None
        print("PASS", "ANSI" if mode else "plain", "two terminals, consent, privacy and teardown")
