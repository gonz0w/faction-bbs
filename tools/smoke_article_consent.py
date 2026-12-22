"""Real 40x18 PTYs for the opt-in local article consent fixture. No transcript output."""
import argparse
from contextlib import ExitStack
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

NEXT = b'Type NEXT or Enter to cancel> '
SHARE = b'Type SHARE or Enter to cancel> '


class Screen:
    def __init__(self, stack, rows=18, columns=40, eof=False):
        self.master, slave = pty.openpty()
        stack.callback(os.close, self.master)
        stack.callback(os.close, slave)
        self.path = os.ttyname(slave)
        tty.setraw(slave)
        if eof:
            settings = termios.tcgetattr(slave)
            settings[3] |= termios.ICANON
            settings[3] &= ~termios.ECHO
            termios.tcsetattr(slave, termios.TCSANOW, settings)
        fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack('HHHH', rows, columns, 0, 0))
        self.pending = b''
        self.seen = b''
        self.pages = []

    def wait(self, choices):
        deadline = time.monotonic() + 10
        while True:
            for choice in choices:
                if choice in self.pending:
                    page, self.pending = self.pending.split(choice, 1)
                    self.pages.append(page + choice)
                    return choice
            if time.monotonic() >= deadline:
                raise AssertionError('missing bounded terminal response')
            if select.select([self.master], [], [], .1)[0]:
                chunk = os.read(self.master, 8192)
                if not chunk or len(self.seen) + len(chunk) > 32768:
                    raise AssertionError('terminal closed or output bound')
                self.pending += chunk
                self.seen += chunk

    def send(self, data):
        os.write(self.master, data)


def audit(screen, ansi, complete):
    allowed = screen.seen.replace(b'\x1b[2J\x1b[H', b'') if ansi else screen.seen
    assert b'\x1b' not in allowed
    assert all(byte in (10,13) or 32 <= byte <= 126 for byte in allowed)
    for page in screen.pages:
        if b'Article preview' not in page:
            continue
        plain = page.replace(b'\x1b[2J\x1b[H', b'')
        lines = plain.split(b'\r\n')
        assert len(lines) <= 18
        assert all(len(line) <= 40 for line in lines)
    if complete:
        # Wrapped fields can span rows. Joining content rows preserves each exact value.
        lines = [line for page in screen.pages for line in page.replace(b'\x1b[2J\x1b[H',b'').split(b'\r\n')]
        text = b''.join(lines)
        content = b''.join(line[2:] for line in lines if line.startswith(b'| '))
        for label in (b'Peer',b'Peer ID',b'From',b'Message-ID',b'Subject',b'Date',b'Path',b'Newsgroups',b'References',b'Body'):
            assert label in text
        for value in (b'harbor',b'ab'*16,b'operators',b'retain',b'Night\\ssample',
                      b'one\\s\\stwo\\s\\nback\\\\slash\\scaf\\u{e9}\\n'):
            assert value in text or value in content
        assert screen.seen.count(b'Article preview ') >= 2


def run(binary, ansi, scenario):
    with tempfile.TemporaryDirectory(prefix='faction501-OWNED-') as directory, ExitStack() as stack:
        root = Path(directory)
        root.chmod(0o700)
        (root/'OWNED').write_bytes(b'501\n')
        screen = Screen(stack, columns=39 if scenario == 'geometry' else 40, eof=scenario == 'eof')
        env = dict(os.environ, TMPDIR=directory, ARTICLE_PTY=screen.path,
                   ARTICLE_MODE='ansi' if ansi else 'plain', ARTICLE_SCENARIO=scenario)
        test = subprocess.Popen([binary,'--ignored','--exact','article_terminal'], env=env,
                                stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
        try:
            if scenario == 'geometry':
                screen.wait([b'Unavailable\r\n'])
            else:
                complete = False
                for page in range(20):
                    if scenario == 'midpage' and page == 2:
                        screen.wait([b'Article preview 3/3\r\n'])
                        screen.send(b'SHARE\n')
                        screen.wait([SHARE])
                        screen.send(b'\n')
                        if test.wait(timeout=5):
                            result = test.stdout.read()
                            if b'left: "midpage"' in result and b'right: "success"' in result:
                                raise AssertionError('granted from input during display')
                            raise AssertionError('unexpected terminal exit')
                        screen.wait([b'Declined\r\n'])
                        complete = True
                        break
                    marker = screen.wait([NEXT, SHARE])
                    if page == 0 and scenario in ('early','decline','interrupt','eof','timeout'):
                        if scenario != 'timeout':
                            screen.send({'early':b'SHARE\n','decline':b'\n','interrupt':b'\x03','eof':b'\x04'}[scenario])
                        screen.wait([b'Declined\r\n'])
                        break
                    if page == 0 and scenario == 'prequeue':
                        screen.send(b'NEXT\nNEXT\nSHARE\n')
                        screen.wait([NEXT])
                        # The buffered answers must be discarded before the next display.
                        time.sleep(.1)
                        if select.select([screen.master], [], [], 0)[0]:
                            screen.pending += os.read(screen.master,8192)
                        assert SHARE not in screen.pending
                        screen.send(b'\n')
                        screen.wait([b'Declined\r\n'])
                        break
                    if marker == NEXT:
                        screen.send(b'NEXT\n')
                        continue
                    complete = True
                    screen.send(b'SHARE\n')
                    if scenario == 'success':
                        screen.wait([b'Type WITHDRAW to remove consent> '])
                        screen.send(b'WITHDRAW\n')
                        screen.wait([b'Withdrawn\r\n'])
                    else:
                        screen.wait([b'Unavailable\r\n'])
                    break
                else:
                    raise AssertionError('page bound')
                audit(screen, ansi, complete)
            if test.wait(timeout=5) or b'test result: ok. 1 passed;' not in test.stdout.read():
                raise AssertionError('fixture rejected journey')
            assert sorted(p.name for p in root.iterdir()) == ['OWNED', 'board']
            assert (root/'board').is_dir() and not (root/'board').is_symlink()
        finally:
            if test.poll() is None:
                test.kill()
                test.wait(timeout=5)
            test.stdout.close()
    assert not Path(directory).exists()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('binary', type=Path)
    args = parser.parse_args()
    binary = args.binary.resolve(strict=True)
    for ansi in (False, True):
        for scenario in ('success','early','decline','interrupt','eof','timeout','replace','hold','revoke','geometry','prequeue','midpage'):
            try:
                run(binary, ansi, scenario)
            except Exception as failure:
                import traceback
                locations = [frame.lineno for frame in traceback.extract_tb(failure.__traceback__) if frame.filename == __file__]
                print('FAIL', 'ANSI' if ansi else 'plain', scenario, type(failure).__name__, locations)
                return 1
        print('PASS', 'ANSI' if ansi else 'plain', 'consent, withdrawal, denials, 40x18 paging and teardown')
    return 0


if __name__ == '__main__':
    raise SystemExit(main())
