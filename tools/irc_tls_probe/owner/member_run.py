"""Drive the actual staged service member TTY and a second local Client."""
import os
from pathlib import Path
import re
import subprocess
import sys
import time
from types import SimpleNamespace
sys.path.insert(0, str(Path(__file__).resolve().parents[2]))
import check_verified_irc as irc
import irc_terminal as terminal
from smoke_endpoint_chat import Screen, LOCAL, SHARED, CONFIRM, SCOPE

def plain(data):
    return re.sub(b'\\x1b\\[[0-9;?]*[A-Za-z]', b'', data)

def step(screen, text, prompt, expected=b''):
    screen.send(text)
    if expected and expected != SCOPE:
        # Client redraws the current label while it edits ANSI input.
        # Require the command result before accepting the following prompt.
        needle = b'Choose /local or /shared;' if expected == b'not sent' else expected
        screen.wait([needle])
        screen.wait([prompt])
        page = plain(screen.pages[-2] + screen.pages[-1])
        assert expected in b''.join(page.split(b'\r\n'))
        return
    screen.wait([prompt])
    page = plain(screen.pages[-1])
    assert expected in b''.join(page.split(b'\r\n'))

class MemberDriver(terminal.Driver):

    def __init__(self, stack, mode):
        super().__init__(stack, mode)
        self.local = {name: Screen(stack) for name in irc.NAMES}
        for name, screen in self.local.items():
            os.environ['LOCAL_' + name] = screen.path

    def before_release(self, phase, paths):
        self.paths = {path.name: path for path in paths}
        return super().before_release(phase, paths)

    def after_release(self, phase):
        try:
            self.drive(phase)
        except BaseException:
            for name, screen in self.screens.items():
                print(name, 'member terminal bytes', len(screen.seen), flush=True)
            raise

    def drive(self, phase):
        print('released member phase', phase, flush=True)
        if phase in (4, 11):
            for name in irc.NAMES:
                marker = self.paths[name] / 'paired-ready'
                deadline = time.monotonic() + 4
                while not marker.is_file():
                    if time.monotonic() >= deadline:
                        raise RuntimeError('F1 pairing did not complete')
                    time.sleep(0.005)
                marker.unlink()
            for name, screen in self.screens.items():
                screen.wait([LOCAL])
                if phase == 4:
                    step(screen, b'local before\r', LOCAL, b'raven> local before')
                step(screen, b'/shared\rJOIN\r', CONFIRM, SCOPE)
                step(screen, b'\r', b'chat[choose]> ', b'declined')
                step(screen, b'UNCONFIRMED-' + name.encode() + b'\r', b'chat[choose]> ', b'not sent')
                step(screen, b'/shared\r', CONFIRM, SCOPE)
                step(screen, b'JOIN\r', SHARED, SCOPE)
        elif phase in (5, 12):
            for screen in self.screens.values():
                step(screen, b'/poll\r', SHARED, b'No shared line ready.')
            for name, body in zip(irc.NAMES, (b'live owner', b'live subscriber')):
                step(self.screens[name], body + b'\r', SHARED, b'Queued')
            for name, local in self.local.items():
                marker = self.paths[name] / 'local-ready'
                deadline = time.monotonic() + 4
                while not marker.is_file():
                    if time.monotonic() >= deadline:
                        raise RuntimeError('no stalled member writer')
                    time.sleep(0.005)
                marker.unlink()
                local.send(b'local during retry\r')
            for local in self.local.values():
                local.wait([b'raven> local during retry'])
            for name in irc.NAMES:
                marker = self.paths[name] / 'display-ready'
                deadline = time.monotonic() + 4
                while not marker.is_file():
                    if time.monotonic() >= deadline:
                        raise RuntimeError('shared receive did not complete')
                    time.sleep(0.005)
                marker.unlink()
            for name, expected in zip(irc.NAMES, (b'raven@vault: live subscriber', b'raven@blackout: live owner')):
                step(self.screens[name], b'/poll\r', SHARED, expected)
            self.rounds += 1
        elif phase == 6:
            for name, screen in self.screens.items():
                marker = self.paths[name] / 'return-ready'
                deadline = time.monotonic() + 4
                while not marker.is_file():
                    if time.monotonic() >= deadline:
                        raise RuntimeError('no deliberate return')
                    time.sleep(0.005)
                marker.unlink()
                step(screen, b'/local\r', LOCAL, b'Local chat restored')
            for name, screen in self.screens.items():
                step(screen, b'local restored\r', LOCAL, b'raven> local restored')
                (self.paths[name] / 'local-returned').touch(exist_ok=False)
        elif phase == 13:
            root = self.paths['vaultbbs']
            deadline = time.monotonic() + 4
            for marker in ('local-ready', 'waiting'):
                path = root / marker
                while not path.is_file():
                    if time.monotonic() >= deadline:
                        raise RuntimeError('member wait did not progress ' + marker)
                    time.sleep(0.005)
                path.unlink()
                if marker == 'local-ready':
                    self.local['vaultbbs'].send(b'local during retry\r')
                    self.local['vaultbbs'].wait([b'raven> local during retry'])
            (self.paths['blackbbs'] / 'release-owner').touch(exist_ok=False)
        elif phase == 14 and self.mode == 'ansi':
            for screen in (*self.screens.values(), *self.local.values()):
                screen.wait([b'\x1b[0m\x1b[?25h\r\n'])

    def audit(self):
        for name, screen in self.screens.items():
            for tty in (screen, self.local[name]):
                if self.mode == 'ansi':
                    assert b'\x1b[2K' in tty.seen
                    assert b'\x1b[0m\x1b[?25h\r\n' in tty.seen
                else:
                    assert b'\x1b' not in tty.seen
                assert all(byte in (10, 13) or 32 <= byte <= 126 for byte in plain(tty.seen))
            data = plain(screen.seen)
            expected = b'raven@vault' if name == 'blackbbs' else b'raven@blackout'
            assert data.count(expected) == self.rounds
            assert data.count(b'raven@') == self.rounds
            for marker in (b'private only', b'local during retry', b'stale'):
                assert marker not in data
            other = 'vaultbbs' if name == 'blackbbs' else 'blackbbs'
            assert b'UNCONFIRMED-' + other.encode() not in data
            local = plain(self.local[name].seen)
            assert b'raven@' not in local and b'live owner' not in local and (b'live subscriber' not in local)
            assert b'local before' not in local and b'local restored' not in local
            assert local.count(b'raven> local during retry') == (3 if name == 'vaultbbs' else 2)
if __name__ == '__main__':
    terminal.Driver = MemberDriver
    terminal.TEST = 'owner_trial::terminal_board'
    terminal.PHASES = (1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 16, 14)

    def launch(*args, **kwargs):
        env = kwargs.get('env') or {}
        if 'FACTION_IRC_SIDE' in env:
            command, = args
            args = (['/bin/sh', '-c', 'ulimit -n 64 && exec "$@"', 'board', *command],)
            env['LOCAL_PTY'] = os.environ['LOCAL_' + env['FACTION_IRC_SIDE']]
            env['IRC_TLS_FIXTURES'] = str(Path(kwargs['cwd']).parent)
        proc = subprocess.Popen(*args, **kwargs)
        if 'FACTION_IRC_SIDE' in env:

            class Capture:

                def __init__(self, stream):
                    self.stream = stream
                    self.data = b''

                def read(self, size):
                    data = self.stream.read(size)
                    self.data = (self.data + data)[:65537]
                    return data

                def close(self):
                    if proc.poll() is not None:
                        self.read(65537)
                    locations = re.findall(b'panicked at [^\\n]*?/src/([a-z_/]+\\.rs:\\d+)(?::\\d+)?', self.data)
                    if locations:
                        print(env['FACTION_IRC_SIDE'], 'assertion locations', locations[:3], flush=True)
                    self.stream.close()
            proc.stdout = Capture(proc.stdout)
        return proc
    terminal.sp = SimpleNamespace(Popen=launch, DEVNULL=subprocess.DEVNULL, PIPE=subprocess.PIPE, STDOUT=subprocess.STDOUT)
    irc.main()
