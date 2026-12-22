"""Drive two independent F1 members. Report only decisions, never transcripts."""
import argparse
from contextlib import ExitStack
import os
from pathlib import Path
import subprocess
import tempfile

from smoke_article_consent import Screen

LOCAL = b"chat[#shared]> "
CHOICE = b"chat[choose]> "
CONFIRM = b"Join shared?> "
SHARED = b"shared[#shared]> "
SCOPE = (b"Shared #shared | Owner blackout | Invited board vault | "
         b"Text is visible to participants and both operators")
CLEAR = b"\x1b[2J\x1b[H"
TEST = "shared_chat::independent::tests::terminal::two_terminals"


def step(screen, data, prompt, expected=b""):
    screen.send(data)
    screen.wait([prompt])
    page = screen.pages[-1].replace(CLEAR, b"")
    rows = page.split(b"\r\n")
    assert len(rows) <= 18 and all(len(row) <= 40 for row in rows)
    assert expected in b"".join(rows)
    if prompt == CONFIRM:
        assert SCOPE in b"".join(rows) and b"Type JOIN" in b"".join(rows)


def join(screen):
    step(screen, b"/shared\n", CONFIRM)
    step(screen, b"JOIN\n", SHARED, SCOPE)


def journey(a, b):
    a.wait([LOCAL])
    b.wait([LOCAL])
    step(a, b"/shared\nJOIN\n", CONFIRM)
    step(a, b"\n", CHOICE, b"declined")
    step(a, b"UNCONFIRMED\n", CHOICE, b"not sent")
    step(a, b"/shared\n", CONFIRM)
    step(a, b"\x03", CHOICE, b"declined")
    # The test writer interrupts this preview after a single row.
    step(a, b"/shared\n", CHOICE, b"Preview interrupted")
    assert b"Shared #shared" in a.pages[-1] and CONFIRM not in a.pages[-1]
    step(a, b"JOIN\n", CHOICE, b"not sent")
    join(a)
    step(a, b"NO-PEER\n", SHARED, b"refused")
    join(b)
    step(a, b"first\n", SHARED, b"Queued")
    step(b, b"/poll\n", SHARED, b"raven@blackout: first")
    step(b, b"reply\n", SHARED, b"Queued")
    step(a, b"/poll\n", SHARED, b"raven@vault: reply")
    for reason in (b"part", b"revoke", b"loss", b"withdraw", b"expiry", b"lease"):
        for screen in (a, b):
            notice = b"not sent" if screen is a and reason == b"revoke" else b"unavailable"
            step(screen, b"STALE\n", CHOICE, notice)
            join(screen)
        step(a, b"STALLED\n", SHARED, b"Queued")
        step(a, b"REPLACE\n", SHARED, b"refused")
        if reason == b"part":
            step(a, b"/part\n", CHOICE, b"Left shared")
            step(a, b"STALE\n", CHOICE, b"not sent")
            # a is already detached for the next iteration.
    for screen in (a, b):
        step(screen, b"STALE\n", CHOICE, b"unavailable")
        step(screen, b"/local\n", LOCAL, b"Local draft restored")
        step(screen, b" kept\n", LOCAL, b"Local sent")


def run(binary, ansi):
    with tempfile.TemporaryDirectory(prefix="faction508-OWNED-") as directory, ExitStack() as stack:
        root = Path(directory)
        (root / "OWNED").write_bytes(b"508\n")
        a, b = Screen(stack), Screen(stack)
        env = dict(os.environ, TMPDIR=directory, OWNER_PTY=a.path, SUBSCRIBER_PTY=b.path,
                   ENDPOINT_MODE="ansi" if ansi else "plain")
        with subprocess.Popen([binary, "--ignored", "--exact", TEST], env=env,
                              stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                              stderr=subprocess.STDOUT) as test:
            try:
                try:
                    journey(a, b)
                except Exception:
                    print("Completed prompts", len(a.pages), len(b.pages))
                    raise
                if test.wait(timeout=5) or b"1 passed;" not in test.stdout.read():
                    raise AssertionError("endpoint checks failed")
            finally:
                if test.poll() is None:
                    test.kill()
                    test.wait(timeout=5)
        for screen, origin in ((a, b"raven@vault"), (b, b"raven@blackout")):
            data = screen.seen
            assert (CLEAR in data) == ansi
            assert all(c in (10, 13) or 32 <= c <= 126 for c in data.replace(CLEAR, b""))
            assert data.count(origin) == 1 and data.count(b"raven@") == 1
            for marker in (b"private only", b"DRAFT", b"UNCONFIRMED", b"NO-PEER",
                           b"STALE", b"STALLED", b"REPLACE"):
                assert marker not in data
        assert list(root.iterdir()) == [root / "OWNED"]
    assert not root.exists()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    binary = parser.parse_args().binary.resolve(strict=True)
    for mode in (False, True):
        run(binary, mode)
        print("PASS", "ANSI" if mode else "plain", "40x18, both directions, loss and teardown")
