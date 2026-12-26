"""Build #561 offline receipt view and exercise controlled events on real PTYs."""
import argparse
import errno
import fcntl
import os
from pathlib import Path
import pty
import select
import shutil
import struct
import subprocess
import tempfile
import termios
import time


def build(target):
    repository = Path(__file__).resolve().parent.parent
    source = repository / "crates/faction-core/tests/article_session"
    staging = Path(tempfile.mkdtemp(prefix="reader561-source-", dir=target))
    for path in source.glob("*.rs"):
        shutil.copyfile(path, staging / path.name)
    with (staging / "single.rs").open("a") as out:
        out.write('\n#[path = "receipt_view.rs"]\nmod reader;\n')
    root = (source.parent / "article_session.rs").read_text()
    (staging / "lib.rs").write_text(root.replace("article_session/model.rs", "model.rs"))
    output = target / "release"
    command = ["rustc", "+1.96.0", "--edition=2024", "--test", "-D", "warnings", "-O",
               str(staging / "lib.rs"), "-L", "dependency=" + str(output / "deps")]
    for name in ("rustix", "faction_terminal", "faction_core", "faction_articles"):
        command += ["--extern", name + "=" + str(output / ("lib" + name + ".rlib"))]
    binary = staging / "receipt-view"
    subprocess.run(command + ["-o", str(binary)], cwd=repository, check=True, timeout=120)
    return binary


def pty_case(binary, target, ansi, event):
    name = 'model::independent::endpoint::single::reader::terminal_session'
    with tempfile.TemporaryDirectory(prefix='reader561-OWNED-', dir=target) as directory:
        master, slave = pty.openpty()
        try:
            fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack('HHHH', 18, 40, 0, 0))
            environment = dict(
                os.environ, RECEIPT_ANSI=str(int(ansi)), TMPDIR=directory,
                RECEIPT_EVENTS=str(Path(directory) / 'EVENT'),
            )
            child = subprocess.Popen(
                [binary, name, '--exact', '--ignored', '--nocapture'],
                stdin=slave, stdout=slave, stderr=slave, env=environment,
            )
        except BaseException:
            os.close(master)
            raise
        finally:
            os.close(slave)
        transcript = bytearray()
        def expect(marker):
            start = len(transcript)
            deadline = time.monotonic() + 10
            while marker not in transcript[start:]:
                if time.monotonic() >= deadline:
                    raise AssertionError('receipt PTY timeout')
                if select.select([master], [], [], .1)[0]:
                    try:
                        data = os.read(master, 8192)
                    except OSError as error:
                        if error.errno == errno.EIO:
                            raise AssertionError('receipt PTY exited early') from error
                        raise
                    if not data:
                        raise AssertionError('receipt PTY EOF')
                    transcript.extend(data)
                    if len(transcript) > 262144:
                        raise AssertionError("receipt transcript limit")
            return bytes(transcript[start:])
        def command(value):
            os.write(master, value.encode() + b'\n')
            return expect(b'READER561 READY')
        try:
            expect(b'READER561 START')
            first = command('open')
            assert b'anonymous@blackout' in first and b'Paired trust' in first
            assert b'Session only; copies can persist' in first
            assert (b'\x1b[2J\x1b[H' in first) == ansi
            def screen(frame):
                clear = b'\x1b[2J\x1b[H' if ansi else b'\r\n' * 18
                assert clear in frame, 'missing clear'
                visible = frame.split(clear, 1)[1].split(b'READER561 READY', 1)[0]
                visible += b'READER561 READY'
                assert b'\x1b' not in visible, 'unexpected terminal controls'
                visible = visible.replace(b'\r', b'')
                rows = visible.split(b'\n')
                assert all(len(row) <= 40 for row in rows), 'receipt width overflow'
                assert len(rows) + 1 <= 18, 'receipt height overflow including input row'
            screen(first)
            if event == 'complete':
                pages = first
                for _ in range(40):
                    if b'FINAL561' in pages:
                        break
                    continuation = command('next')
                    screen(continuation)
                    pages += continuation
                else:
                    raise AssertionError('receipt did not reach final page')
                for n in range(90):
                    assert pages.count(f'word{n:03}'.encode()) == 1
            else:
                staged_event = Path(directory) / 'NEXT'
                staged_event.write_text(event)
                staged_event.replace(Path(directory) / 'EVENT')
                ended = expect(b'READER561 READY')
                screen(ended)
                assert b'Shared view ended.' in ended and b'FINAL561' not in ended
                stale = command('next')
                screen(stale)
                assert b'Stale input denied.' in stale and b'word' not in stale
            os.write(master, b'quit\n')
            returned = expect(b'LOCAL RETURN561')
            local_marker = b'LOCAL ACCESS DENIED561' if event == 'revoke' else b'LOCAL READ561'
            assert local_marker in returned
            clear = b'\x1b[2J\x1b[H' if ansi else b'\r\n' * 18
            assert clear in returned
            child.wait(timeout=10)
            assert child.returncode == 0
        finally:
            if child.poll() is None:
                child.kill()
            child.wait(timeout=10)
            os.close(master)
    assert not Path(directory).exists()


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--target', type=Path, required=True)
    args = parser.parse_args()
    os.umask(0o077)
    target = args.target.resolve(strict=True)
    if (args.target.is_symlink()
            or (target / 'tmp/OWNED').read_bytes() != b'561\n'
            or target.stat().st_mode & 0o077):
        raise ValueError('private owned target required')
    binary = build(target)
    print(binary)
    with tempfile.TemporaryDirectory(prefix='reader561-tests-', dir=target) as directory:
        result = subprocess.run([binary, 'single::reader::', '--test-threads=1'],
                                env=dict(os.environ, TMPDIR=directory),
                                capture_output=True, text=True, timeout=60)
        print(result.stdout, end='')
        print(result.stderr, end='')
        expected = 'test result: ok. 5 passed; 0 failed; 1 ignored;'
        if result.returncode or expected not in result.stdout:
            raise RuntimeError('receipt contract test failure or unexpected test count')
    for ansi in (False, True):
        for event in ('complete', 'hide', 'revoke', 'expire', 'remove', 'restore'):
            pty_case(binary, target, ansi, event)
    print('12 real PTY cases passed, children reaped, private fixtures absent')


if __name__ == '__main__':
    main()
