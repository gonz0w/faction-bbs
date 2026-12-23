"""Bounded PTY control and sanitized decisions for the isolated #524 trial."""
from contextlib import ExitStack
import os
from pathlib import Path
import re
import signal
import subprocess as sp
import sys
import time

import check_verified_irc as irc
from smoke_endpoint_chat import Screen, join, step, LOCAL, SHARED, CLEAR

PHASES = (1,2,3,4,5,6,15,7,8,9,10,11,12,13,16,14)
TEST = 'shared_chat::independent::tests::service::connection::trial::terminal_board'


def result(report):
    """Accept exactly one structured decision from a passing Rust fixture."""
    markers = [line for line in report.splitlines()
               if any(token in line for token in (b'PASS524', b'REFUSE524', b'PEER524'))]
    if len(markers) != 1 or b'test result: ok. 1 passed;' not in report:
        raise ValueError('missing terminal decision')
    marker = markers[0]
    if marker == b'PASS524':
        return ('pass',)
    if marker == b'PEER524':
        return ('peer',)
    refusal = re.fullmatch(rb'REFUSE524 event=([1-9]|[1-5][0-9]|6[0-5]) kind=([A-Z]{1,16}|[0-9]{3})', marker)
    if refusal:
        return ('refuse', int(refusal[1]), refusal[2].decode('ascii'))
    raise ValueError('invalid terminal decision')


class Driver:
    def __init__(self, stack, mode):
        if mode not in ('plain', 'ansi'):
            raise ValueError('invalid terminal mode')
        self.mode = mode
        self.screens = {name: Screen(stack) for name in irc.NAMES}
        self.refused = False
        self.rounds = 0

    def before_release(self, phase, paths):
        if phase not in (4, 11):
            return True
        if not all((path/'decision').is_file() for path in paths):
            return False
        decisions = [(path/'decision').read_bytes() for path in paths]
        if any(value not in (b'pass', b'refuse') for value in decisions):
            raise ValueError('invalid setup decision file')
        self.refused = b'refuse' in decisions
        if self.refused:
            for path in paths:
                (path/'abort').touch(exist_ok=False)
        return True

    def after_release(self, phase):
        if self.refused:
            return
        if phase in (4, 11):
            for screen in self.screens.values():
                screen.wait([LOCAL])
                join(screen)
        if phase in (5, 12):
            for name, body in zip(irc.NAMES, (b'live owner', b'live subscriber')):
                step(self.screens[name], body + b'\n', SHARED, b'Queued')
            for name, expected in zip(irc.NAMES, (b'raven@vault: live subscriber', b'raven@blackout: live owner')):
                step(self.screens[name], b'/poll\n', SHARED, expected)
            self.rounds += 1

    def audit(self):
        for name, screen in self.screens.items():
            data = screen.seen
            if data or self.rounds:
                if (CLEAR in data) != (self.mode == 'ansi'):
                    raise AssertionError('terminal mode mismatch')
                if any(c not in (10, 13) and not 32 <= c <= 126 for c in data.replace(CLEAR, b'')):
                    raise AssertionError('unexpected terminal control')
                expected = b'raven@vault' if name == 'blackbbs' else b'raven@blackout'
                if data.count(expected) != self.rounds or data.count(b'raven@') != self.rounds:
                    raise AssertionError('terminal origin mismatch')
            for marker in (b'private only', b'DRAFT', b'UNCONFIRMED', b'STALE', b'STALLED', b'REPLACE'):
                if marker in data:
                    raise AssertionError('private terminal marker')


def boards(root, binary, port, cert, accounts, mode):
    children = []
    with ExitStack() as stack:
        driver = Driver(stack, mode)
        try:
            for name, password in accounts.items():
                directory = root/name
                directory.mkdir(mode=0o700)
                env = dict(TMPDIR=str(directory), FACTION_IRC_CERT=str(cert),
                           FACTION_IRC_PORT=str(port), FACTION_IRC_SIDE=name,
                           FACTION_IRC_AUTH=irc.token(name, password),
                           FACTION_IRC_PYTHON=sys.executable,
                           FACTION_IRC_TLS=str(Path(irc.__file__).resolve()),
                           ENDPOINT_PTY=driver.screens[name].path, ENDPOINT_MODE=mode)
                proc = sp.Popen([binary, '--ignored', '--exact', TEST, '--nocapture'],
                                env=env, cwd=directory, stdin=sp.DEVNULL,
                                stdout=sp.PIPE, stderr=sp.STDOUT, start_new_session=True)
                children.append((proc, directory))
            deadline = time.monotonic() + 90
            index = 0
            phase = PHASES[index]
            while time.monotonic() < deadline:
                if any(p.poll() not in (None, 0) for p, _ in children):
                    for proc, path in children:
                        if proc.poll() not in (None, 0):
                            report = proc.stdout.read(65537)
                            locations = re.findall(rb'(?:verified_irc/|independent/tests/)([a-z_/]+\.rs:\d+)', report)
                            print(path.name, 'phase', phase, locations[:3], flush=True)
                    raise RuntimeError('terminal board assertion')
                if all(p.poll() == 0 for p, _ in children):
                    break
                paths = [path for _, path in children]
                if all((path/f'ready-{phase}').is_file() for path in paths) and driver.before_release(phase, paths):
                    for path in paths:
                        (path/f'go-{phase}').touch(exist_ok=False)
                    driver.after_release(phase)
                    index += 1
                    phase = PHASES[index] if index < len(PHASES) else 0
                time.sleep(.02)
            else:
                raise RuntimeError('terminal board timeout')
            outcomes = []
            for proc, path in children:
                report = proc.stdout.read(65537)
                if len(report) > 65536:
                    raise RuntimeError('terminal report bound')
                outcome = result(report)
                outcomes.append(outcome)
                if any(path.iterdir()):
                    raise RuntimeError('leftover terminal board state')
                if outcome[0] == 'refuse':
                    print(path.name, 'setup refused at event', outcome[1], 'kind', outcome[2], flush=True)
            if driver.refused:
                if phase not in (5, 12) or not any(o[0] == 'refuse' for o in outcomes) or any(o[0] == 'pass' for o in outcomes):
                    raise RuntimeError('incomplete terminal refusal')
                print('configured setup refused before terminal handoff', flush=True)
            elif phase != 0 or outcomes != [('pass',), ('pass',)] or driver.rounds != 2:
                raise RuntimeError('incomplete terminal journey')
            else:
                print('both terminals passed two rounds with fresh consent', flush=True)
            driver.audit()
        finally:
            for proc, _ in children:
                if proc.poll() is None:
                    try:
                        os.killpg(proc.pid, signal.SIGTERM)
                    except ProcessLookupError:
                        pass
                irc.stop(proc)
                proc.stdout.close()
