"""#573. One isolated slrn connection per case. Requires private loopback approval."""
import argparse
import errno
import fcntl
import os
from pathlib import Path
import pty
import secrets
import socket
import ssl
import struct
import subprocess
import tempfile
import termios

from news_tls import certificate_set
from reader import interact, require, stop


def check_denial(peer, case, error):
    expected = {'wrong-name': 64, 'untrusted': 20}
    require(case in expected and error.verify_code == expected[case], 'unexpected TLS failure')
    peer.settimeout(3)
    peer.shutdown(socket.SHUT_WR)
    require(peer.recv(1) == b'', 'reader sent data before verification')


def check_report(mode, report):
    events = [line for line in report.splitlines() if line.startswith(b'peer581=')]
    if mode == 'invited-live-untrusted':
        require(events == [b'peer581=rejected'], 'missing peer rejection')
        return
    require(b'cursor=unchanged' in report, 'adapter state verification failed')
    if mode.startswith('invited-live'):
        expected = [b'peer581=verified']
        if mode == 'invited-live-lost':
            expected.append(b'peer581=lost')
        require(events == expected, 'unconfirmed peer transfer or loss')


def run_adapter(root, env, adapter, board, master, secure, mode, token, trace, discover,
                harness=False, peer_trust=None):
    selected = 'approved' if mode == 'other' else mode
    child_env = dict(env, MEMBER_NEWS_TOKEN=token)
    marker = None
    if mode.startswith('invited-live'):
        require(harness and peer_trust, 'explicit board credentials required')
        marker = b'Transfer581-' + secrets.token_hex(8).encode()
        child_env.update(PAIRED_PULL_FIXTURES=str(peer_trust), TRANSFER_MARKER=marker.decode())
    command = [adapter, board, selected]
    if harness:
        child_env.update(MEMBER_NEWS_ROOT=str(board), MEMBER_NEWS_MODE=selected)
        command = [adapter, '--exact', 'serve', '--ignored', '--quiet', '--nocapture']
    with subprocess.Popen(command,
            cwd=root, env=child_env, stdin=subprocess.PIPE,
            stdout=subprocess.PIPE, stderr=subprocess.PIPE) as proc:
        try:
            author = interact(master, secure, proc, mode, token, trace, discover, harness, marker)
        finally:
            proc.stdin.close()
            try:
                proc.wait(timeout=5)
            finally:
                stop(proc)
        report = proc.stderr.read()
        require(proc.returncode == 0, 'adapter failed')
        check_report(mode, report)
        if mode == 'approved':
            require(b'projection from=' + author + b' ' in report, 'wrong projected alias')
        require(not board.exists(), 'board remains')


def profile(root, mode, discover):
    if discover:
        require(not (root / 'groups').exists(), 'preexisting subscription file')
        return ['--create']
    group = 'faction.local.r2' if mode == 'other' else 'faction.local.r1'
    (root / 'groups').write_text(group + ':\n')
    return []


def session(root, reader, adapter, mode, trace, ca, endpoints, discover, harness=False, peer_trust=None):
    from tunnel import tunnel

    case = mode if mode in endpoints else 'trusted'
    token = secrets.token_hex(16)
    board = root / 'board'
    options = profile(root, mode, discover)
    with socket.socket() as listener:
        listener.bind(('127.0.0.1', 0))
        listener.listen(1)
        listener.settimeout(5)
        address = listener.getsockname()
        host = f'127.0.0.1:{address[1]}'
        (root / 'config').write_text(f'nnrpaccess "{host}" "member570" "{token}"\n'
                                     'set force_authentication 1\nset read_active 0\n'
                                     'visible_headers "From:,Subject:,Newsgroups:"\n')
        env = dict(HOME=str(root), SLRNHOME=str(root), TMPDIR=str(root), TERM='xterm',
                   SLRN_SLANG_DIR=str(reader.parents[2] / 'macros'),
                   HOSTNAME='member.invalid', USER='member570', LOGNAME='member570',
                   LANG='C', PATH='/usr/bin:/bin')
        master, slave = pty.openpty()
        try:
            fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack('HHHH', 40, 160, 0, 0))
            def terminal():
                os.setsid()
                fcntl.ioctl(0, termios.TIOCSCTTY, 0)
            child = subprocess.Popen([reader, '--nntp', '-n', '-k', '-C-', '-h', host,
                                      '-i', 'config', '-f', 'groups', *options], cwd=root, env=env,
                                     stdin=slave, stdout=slave, stderr=slave, preexec_fn=terminal)
        except BaseException:
            os.close(master)
            raise
        finally:
            os.close(slave)
        try:
            peer, _ = listener.accept()
            listener.close()
            with peer:
                try:
                    with tunnel(peer, ca, endpoints[case]) as secure:
                        require(case == 'trusted', 'invalid server accepted')
                        run_adapter(root, env, adapter, board, master, secure, mode, token, trace,
                                    discover, harness, peer_trust)
                        if mode == 'invited-live-untrusted':
                            require(not secure.client_bytes and secure.server_bytes and
                                    trace == [('greeting', 502)], 'unexpected member exchange')
                        else:
                            require(secure.client_bytes and secure.server_bytes, 'empty TLS stream')
                        print(mode, secure.tls_version, secure.client_bytes, secure.server_bytes)
                except ssl.SSLCertVerificationError as error:
                    check_denial(peer, case, error)
                    require(not trace and not board.exists(), 'unexpected NNTP activity')
                    print(case, 'rejected', error.verify_code, 'zero reader bytes', flush=True)
        finally:
            stop(child)
            os.close(master)
    with socket.socket() as check:
        check.settimeout(1)
        require(check.connect_ex(address) == errno.ECONNREFUSED, 'listener still reachable')


def cases(issue):
    modes = ('wrong-name', 'untrusted', 'approved', 'pending', 'revoked',
             'after-group', 'after-head', 'other')
    matrix = [(mode, False) for mode in modes]
    if issue in ('575', '579', '581'):
        matrix.extend((mode, True) for mode in ('approved', 'pending', 'revoked', 'after-list'))
    if issue in ('579', '581'):
        matrix.extend((mode, True) for mode in ('invited', 'invited-pending', 'invited-hidden',
                                               'invited-expired', 'invited-revoked'))
    if issue == '581':
        matrix.extend(('invited-live' + suffix, True) for suffix in
                      ('', '-pending', '-hidden', '-revoked', '-lost', '-untrusted'))
    return matrix


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--target', type=Path, required=True)
    parser.add_argument('--reader', type=Path, required=True)
    trial = parser.add_mutually_exclusive_group()
    trial.add_argument('--peer-tls', action='store_true', help='include the live #581 board link')
    trial.add_argument('--invited', action='store_true', help='include offline receipt projections')
    trial.add_argument('--discover', action='store_true', help='start with no subscription file')
    args = parser.parse_args()
    issue = '581' if args.peer_tls else '579' if args.invited else '575' if args.discover else '573'
    os.umask(0o077)
    target = args.target.resolve(strict=True)
    reader = args.reader.resolve(strict=True)
    adapter = (target / 'adapter/member-news').resolve(strict=True)
    require(not args.target.is_symlink() and not target.stat().st_mode & 0o077
            and (target / 'OWNED').read_bytes() == (issue + '\n').encode()
            and reader.is_relative_to(target) and adapter.is_relative_to(target), 'private target required')
    with tempfile.TemporaryDirectory(prefix=f'trust{issue}-', dir=target) as trust:
        ca, endpoints = certificate_set(Path(trust))
        peer_trust = None
        if args.peer_tls:
            import sys
            sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
            from check_invited_news import credentials
            peer_trust = Path(trust) / 'boards'
            peer_trust.mkdir(mode=0o700)
            for side in ('owner', 'subscriber'):
                credentials(peer_trust, side)
        matrix = cases(issue)
        for mode, discover in matrix:
            trace = []
            with tempfile.TemporaryDirectory(prefix=f'news{issue}-', dir=target) as directory:
                try:
                    session(Path(directory), reader, adapter, mode, trace, ca, endpoints, discover,
                            args.invited or args.peer_tls, peer_trust)
                finally:
                    print('discovery' if discover else 'seeded', mode, trace, flush=True)
            require(not Path(directory).exists(), 'profile remains')
    require(not Path(trust).exists(), 'test identities remain')
    print(len(matrix), 'isolated cases passed, profiles, boards and trust removed, listeners closed')


if __name__ == '__main__':
    main()
