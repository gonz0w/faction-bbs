"""#570. One isolated slrn connection per case. Requires private loopback approval."""
import argparse
import errno
import fcntl
import os
from pathlib import Path
import pty
import re
import secrets
import select
import socket
import struct
import subprocess
import tempfile
import termios
import time


def require(ok, reason):
    if not ok:
        raise AssertionError(reason)


def describe(line):
    words = line.split()
    if words[:2] in ([b'AUTHINFO', b'USER'], [b'AUTHINFO', b'PASS']):
        return b' '.join(words[:2]).decode('ascii')
    if words and words[0] in b'MODE CAPABILITIES LIST GROUP XOVER OVER XHDR HEAD BODY ARTICLE POST QUIT LISTGROUP'.split():
        return words[0].decode('ascii')
    return 'OTHER'


def check_private(data):
    lower = data.lower()
    require(not any(s in lower for s in (b'hidden570', b'sysop570', b'x555', b'earlier570read')),
            'unexpected disclosure')


def discovery_command(line):
    return line.removesuffix(b'\r').upper()


def observe_discovery(line, data, listed):
    line = discovery_command(line)
    require(b'faction.local.r2' not in data.lower(), 'other group exposed')
    if line.split()[0] in (b'GROUP', b'LISTGROUP'):
        require(listed, 'selection before discovery')
    if data.startswith(b'215 '):
        listing = data.split(b'\r\n', 1)[1]
        if line in (b'LIST', b'LIST ACTIVE', b'LIST ACTIVE *'):
            require(listing == b'faction.local.r1 1 1 n\r\n.\r\n', 'wrong active list')
            return True
        if line.startswith(b'LIST NEWSGROUPS'):
            require(listing == b'faction.local.r1 Fixture570Room\r\n.\r\n', 'wrong descriptions')
        if line == b'LIST SUBSCRIPTIONS':
            require(listing == b'.\r\n', 'server supplied subscriptions')
    return listed


DRAIN = 'invited-live-drain'
STALL = 'invited-live-stall'
OUTPUT_MODES = (DRAIN, STALL)
EARLY = 'invited-live-early'
WAIT = 'invited-live-wait'
SPLIT = 'invited-live-split'
INPUT_MODES = (EARLY, WAIT, SPLIT)
IDLE_MODES = ('invited-live-idle', 'invited-live-silent')
ORIGIN = b'anonymous@blackout.invalid'
NOTICE = (b'Either operator can read this. Blackout may misstate authorship or consent.',
          b'Session only. Shared text can disappear. Anyone can keep a copy.')


def invited_private(data):
    check_private(data)
    require(not any(word in data.lower() for word in
                    (b'p541', b'private key', b'begin certificate', b'author-', b'raven', b'first570line', b'faction570subject')),
            'local or peer detail in invited projection')


def validate_invited(mode, screen, trace, author, probe=False):
    invited_private(screen)
    lines = (b'First577Line', b'.Dot577Line', b'Last577Line')
    subject = b'Invited577Subject'
    if mode == 'invited':
        require(author == ORIGIN and ORIGIN in screen and subject in screen,
                'missing paired origin or subject')
        require(('AUTHINFO PASS', 281) in trace and ('POST', 340 if probe else 440) in trace
                and ('GROUP', 211) in trace and ('ARTICLE', 220) in trace, 'incomplete receipt')
        positions = [screen.find(marker) for marker in (*NOTICE, *lines)]
        require(-1 not in positions and positions == sorted(positions) and b'..Dot577Line' not in screen,
                'missing trust notice or receipt text')
        return
    require(not any(line in screen for line in lines)
            and not any(code in (220, 222) for _, code in trace), 'receipt body after denial')
    if mode in ('invited-expired', 'invited-revoked'):
        require(subject in screen and ('HEAD', 221) in trace
                and ('ARTICLE', 502) in trace[trace.index(('HEAD', 221))+1:], 'missing receipt denial')
        return
    require(subject not in screen and ORIGIN not in screen, 'hidden receipt headers')
    if mode == 'invited-hidden':
        require(('AUTHINFO PASS', 281) in trace and trace[-1][1] == 502, 'missing visibility denial')
    else:
        require(mode == 'invited-pending' and ('AUTHINFO PASS', 481) in trace, 'missing pending denial')


def validate(mode, screen, trace, author, marker=None):
    followup = mode == 'invited-live-followup'
    if followup:
        mode = 'invited-live'
    if mode == DRAIN:
        require(trace.count(('ARTICLE', 220)) == 1, 'expected one delayed article')
        mode = WAIT
    if mode in INPUT_MODES:
        mode = IDLE_MODES[1 if mode == SPLIT else 0]
    if mode in IDLE_MODES:
        require(('HEAD', 221) in trace and ('ARTICLE', 502 if mode == IDLE_MODES[1] else 220)
                in trace[trace.index(('HEAD', 221))+1:], 'missing article after idle')
        mode = 'invited-live' if mode == IDLE_MODES[0] else 'invited-live-lost'
    if mode.startswith('invited-live'):
        require(marker is not None and re.fullmatch(rb'Transfer581-[0-9a-f]{16}', marker),
                'missing transfer identity')
        if mode == 'invited-live':
            require(screen.count(marker) == 1 and
                    screen.find(NOTICE[-1]) < screen.find(marker) < screen.find(b'First577Line'),
                    'reader did not display this transfer')
        else:
            require(b'Transfer581-' not in screen, 'transfer exposed after denial')
        mode = mode.replace('invited-live', 'invited').replace('invited-lost', 'invited-expired')
    if mode.startswith('invited'):
        return validate_invited(mode, screen, trace, author, followup)
    check_private(screen)
    delivered = ('ARTICLE', 220) in trace or ('BODY', 222) in trace
    if mode == 'approved':
        # slrn probes POST after AUTHINFO on a read-only server.
        require(('POST', 440) in trace, 'no read-only rejection')
        require(('AUTHINFO PASS', 281) in trace and ('GROUP', 211) in trace and delivered,
                'no authenticated retrieval')
        require(author and author in screen and b'Faction570Subject' in screen, 'article headers missing')
        first = screen.find(b'First570Line')
        dot = screen.find(b'.Dot570Line', first)
        last = screen.find(b'Last570Line', dot)
        require(0 <= first < dot < last and b'..Dot570Line' not in screen, 'article text mismatch')
        return
    require(not delivered and not any(s in screen for s in
            (b'First570Line', b'Dot570Line', b'Last570Line')), 'article body exposed after denial')
    if mode == 'after-head':
        require(b'Faction570Subject' in screen and ('HEAD', 221) in trace
                and ('ARTICLE', 502) in trace[trace.index(('HEAD', 221))+1:],
                'no refusal of body after header')
        return
    require(b'Faction570Subject' not in screen and b'@authors.faction.invalid' not in screen,
            'article metadata exposed after denial')
    if mode == 'after-list':
        require(('AUTHINFO PASS', 281) in trace and ('LIST ACTIVE', 215) in trace
                and trace.index(('AUTHINFO PASS', 281)) < trace.index(('LIST ACTIVE', 215))
                and trace[-1][1] == 502 and not any(code == 211 for _, code in trace),
                'expected discovery followed by refusal before selection')
    elif mode == 'after-group':
        require(('GROUP', 211) in trace and any(code == 502 for _, code in trace[trace.index(('GROUP', 211))+1:]),
                'no revocation after selection')
    elif mode == 'other':
        require(('GROUP', 411) in trace, 'no refusal of other room')
    else:
        require(('AUTHINFO PASS', 481) in trace, 'no membership denial')


def response(proc, timeout=5, harness=False):
    return read_frame(proc.stdout, timeout, harness)[0]


def output_article(source, mode):
    return read_frame(source, 22, False, mode)


def read_frame(source, timeout, harness, output_mode=None):
    deadline = time.monotonic() + timeout

    def read_part(limit, eof=False):
        remaining = deadline - time.monotonic()
        require(remaining > 0 and select.select([source], [], [], remaining)[0],
                'adapter timeout')
        part = os.read(source.fileno(), limit)
        require(part or eof, 'adapter closed mid-frame')
        return part

    if harness:
        for expected in b'\nrunning 1 test\n':
            require(read_part(1)[0] == expected, 'unexpected test driver banner')
    header = bytearray()
    while (digit := read_part(1)) != b'\n':
        require(len(header) < 5 and digit.isdigit(), 'invalid frame header')
        header.extend(digit)
    require(header and 0 < int(header) <= 32768, 'invalid response length')
    length = int(header)
    data = bytearray()
    if output_mode is not None:
        require(length > 4, 'short article frame')
        while len(data) < 4:
            data.extend(read_part(4 - len(data)))
        require(data == b'220 ', 'unexpected article prefix')
        if output_mode == STALL:
            require(not read_part(1, eof=True), 'bytes after stalled prefix')
            return None, length
    while len(data) < length:
        data.extend(read_part(length - len(data)))
    require(data.endswith(b'\r\n'), 'incomplete response')
    if output_mode is not None:
        require(data.endswith(b'\r\n.\r\n'), 'incomplete article')
    return data, length


def split_article(out, proc, command):
    # The complete slrn command already crossed member TLS. Fragment only the
    # private adapter input, and consume both private acknowledgments here.
    require(command.startswith(b'ARTICLE '), 'expected an ordinary article request')
    started = time.monotonic()
    out.write(command[:3])
    out.flush()
    require(response(proc, timeout=2) == b'partial\r\n', 'prefix not observed')
    require(response(proc, timeout=18) == b'discarded\r\n', 'missing session discard')
    held = time.monotonic() - started
    out.write(command[3:])
    out.flush()
    return held


def interact(master, peer, proc, mode, token, trace, discover=False, harness=False,
             marker=None, commands=None, output=None, sizes=None, native=None):
    out = proc.stdin if commands is None else commands
    header_time = None
    listed = False
    screen = bytearray()
    author = b''
    buf = bytearray()
    peer.settimeout(2)
    invited = mode.startswith('invited')
    subject = b'Invited577Subject' if invited else b'Faction570Subject'
    last = b'Last577Line' if invited else b'Last570Line'
    if native is not None:
        greeting = native(False)
    else:
        greeting = read_frame(output, 5, False)[0] if output is not None else response(proc, harness=harness)
    if mode == 'invited-live-untrusted':
        require(greeting == b'502 peer unavailable\r\n', 'invalid peer did not fail closed')
        peer.sendall(greeting)
        trace.append(('greeting', 502))
        return b''
    require(greeting.startswith(b'201 '), 'expected read-only greeting')
    peer.sendall(greeting)
    end = time.monotonic() + (36 if mode in IDLE_MODES + INPUT_MODES + OUTPUT_MODES else 15)
    step = 0
    while time.monotonic() < end:
        ready = select.select([peer, master], [], [], 0.2)[0]
        if peer in ready:
            part = peer.recv(1024)
            if not part:
                break
            buf.extend(part)
            while b'\n' in buf:
                line, _, rest = buf.partition(b'\n')
                buf = bytearray(rest)
                require(line.endswith(b'\r') and len(line) < 512 and len(trace) < 48, 'command limit')
                cmd = describe(bytes(line))
                if mode == SPLIT and cmd == 'ARTICLE':
                    require(trace[-1:] == [('HEAD', 221)], 'split without header')
                    held = split_article(out, proc, line + b'\n')
                    print(mode, 'prefix held milliseconds', int(held * 1000), flush=True)
                else:
                    out.write(line + b'\n')
                    out.flush()
                if (output is not None or native is not None) and cmd == 'ARTICLE' and mode != 'invited-live-followup':
                    require(not sizes and trace[-1:] == [('HEAD', 221)], 'unexpected output request')
                    started = time.monotonic()
                    if native is not None:
                        data = native(True)
                        length = 4 if data is None else len(data)
                    else:
                        data, length = output_article(output, mode)
                    elapsed = time.monotonic() - started
                    sizes.append(length)
                    print(mode, 'article wait ms', int(elapsed * 1000), 'TLS bytes' if native else 'announced bytes', length, flush=True)
                    if mode == STALL:
                        require(elapsed > 10 and data is None and b'Invited577Subject' in screen and
                                not any(x in screen for x in (b'Transfer581-', b'First577Line',
                                                               b'.Dot577Line', b'Last577Line')),
                                'unexpected stalled article display')
                        invited_private(screen)
                        trace.append(('ARTICLE', 'incomplete'))
                        return author
                    require(elapsed > 15, 'healthy stall not exercised')
                elif native is not None:
                    data = native(False)
                elif output is not None:
                    data = read_frame(output, 5, False)[0]
                else:
                    data = response(proc)
                if mode in INPUT_MODES and cmd == 'ARTICLE':
                    require(header_time is not None, 'missing header time')
                    elapsed = time.monotonic() - header_time
                    if mode == EARLY:
                        require(elapsed < 5, 'early read blocked')
                    if mode == WAIT:
                        require(elapsed > 15, 'healthy read too soon')
                    print(mode, 'header to article response ms', int(elapsed * 1000), flush=True)
                code = int(data[:3])
                if discover:
                    request = discovery_command(bytes(line))
                    seen = observe_discovery(request, data, listed)
                    if seen and not listed:
                        require(('AUTHINFO PASS', 281) in trace, 'discovery before authentication')
                        print('active list request', request.decode('ascii'), flush=True)
                        cmd = 'LIST ACTIVE'  # Normalized event, including a bare LIST.
                    elif request in (b'LIST SUBSCRIPTIONS', b'LIST NEWSGROUPS', b'LIST OVERVIEW.FMT'):
                        cmd = request.decode('ascii')
                    listed = seen
                trace.append((cmd, code))
                if code in (220, 221, 224):
                    match = re.search(rb'author-[a-z0-9]+@authors\.faction\.invalid', data)
                    if match:
                        author = match[0]
                if invited:
                    invited_private(data)
                    if code in (220, 221, 224) and ORIGIN in data:
                        author = ORIGIN
                check_private(data)
                require(token.encode() not in data, 'unexpected server disclosure')
                peer.sendall(data)
                if mode in INPUT_MODES and (cmd, code) == ('HEAD', 221):
                    header_time = time.monotonic()
                if code in (481, 502, 411):
                    validate(mode, screen, trace, author, marker)
                    return author
            require(len(buf) < 512, 'line limit')
        if master in ready:
            try:
                screen.extend(os.read(master, 8192))
            except OSError as exc:
                if exc.errno != errno.EIO:
                    raise
                break
            require(len(screen) <= 131072 and token.encode() not in screen, 'unsafe terminal output')
            if discover:
                require(b'faction.local.r2' not in screen.lower(), 'unexpected group on screen')
            ready_group = listed if discover else ('GROUP', 211) in trace
            if step == 0 and b'faction.local.r1' in screen and ready_group:
                os.write(master, b'\r')
                step = 1
            elif step == 1 and subject in screen:
                if mode == WAIT:
                    require(not buf and trace[-1:] == [('HEAD', 221)], 'unexpected pre-wait input')
                    require(not select.select([peer, proc.stdout], [], [], 16)[0],
                            'unexpected command or unsolicited response while waiting')
                if mode in IDLE_MODES:
                    require(not buf and trace[-1] == ('HEAD', 221), 'unexpected pre-idle command')
                    started = time.monotonic()
                    waiting = select.select([peer, proc.stdout], [], [], 20)[0]
                    require(peer not in waiting and proc.stdout in waiting, 'reader not idle or timer stalled')
                    result = response(proc, timeout=1)
                    elapsed = time.monotonic() - started
                    expected = b'healthy\r\n' if mode == IDLE_MODES[0] else b'expired\r\n'
                    require(result == expected and 15 < elapsed < 21, 'incorrect idle outcome or duration')
                    require(not select.select([peer], [], [], 0)[0], 'reader sent data before release')
                    print(mode, 'idle milliseconds before reader input', int(elapsed * 1000), flush=True)
                os.write(master, b' ')
                step = 2
            if step == 2 and last in screen and author and author in screen:
                validate(mode, screen, trace, author, marker)
                return author
    markers = [s.decode() for s in (b'faction.local.r1', b'Posting not allowed', b'Faction570Subject',
               b'First570Line', b'Last570Line', b'Password', b'Error', b'Press', b'Quit') if s in screen]
    raise RuntimeError(f'incomplete reader interaction at step {step}, observed {markers}')


def stop(child):
    if child.poll() is None:
        child.terminate()
    try:
        child.wait(timeout=2)
    except subprocess.TimeoutExpired:
        child.kill()
        child.wait(timeout=2)


def session(root, reader, adapter, mode, trace):
    token = secrets.token_hex(16)
    board = root / 'board'
    group = 'faction.local.r2' if mode == 'other' else 'faction.local.r1'
    (root / 'groups').write_text(group + ':\n')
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
                                      '-i', 'config', '-f', 'groups'], cwd=root, env=env,
                                     stdin=slave, stdout=slave, stderr=slave, preexec_fn=terminal)
        except BaseException:
            os.close(master)
            raise
        finally:
            os.close(slave)
        try:
            peer, _ = listener.accept()
            listener.close()
            with peer, subprocess.Popen([adapter, board, 'approved' if mode == 'other' else mode],
                    cwd=root, env=dict(env, MEMBER_NEWS_TOKEN=token), stdin=subprocess.PIPE,
                    stdout=subprocess.PIPE, stderr=subprocess.PIPE) as proc:
                try:
                    author = interact(master, peer, proc, mode, token, trace)
                finally:
                    proc.stdin.close()
                    try:
                        proc.wait(timeout=5)
                    finally:
                        stop(proc)
                report = proc.stderr.read()
                require(proc.returncode == 0 and b'cursor=unchanged' in report,
                        'adapter state verification failed')
                if mode == 'approved':
                    require(b'projection from=' + author + b' ' in report, 'wrong projected alias')
                require(not board.exists(), 'board remains')
        finally:
            stop(child)
            os.close(master)
    with socket.socket() as check:
        check.settimeout(1)
        require(check.connect_ex(address) == errno.ECONNREFUSED, 'listener still reachable')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--target', type=Path, required=True)
    parser.add_argument('--reader', type=Path, required=True)
    args = parser.parse_args()
    os.umask(0o077)
    target = args.target.resolve(strict=True)
    reader = args.reader.resolve(strict=True)
    adapter = (target / 'adapter/member-news').resolve(strict=True)
    require(not args.target.is_symlink() and not target.stat().st_mode & 0o077
            and (target / 'OWNED').read_bytes() == b'570\n'
            and reader.is_relative_to(target) and adapter.is_relative_to(target), 'private target required')
    for mode in ('approved', 'pending', 'revoked', 'after-group', 'after-head', 'other'):
        trace = []
        with tempfile.TemporaryDirectory(prefix='news570-', dir=target) as directory:
            try:
                session(Path(directory), reader, adapter, mode, trace)
            finally:
                print(mode, trace, flush=True)
        require(not Path(directory).exists(), 'profile remains')
    print('Six isolated reader cases passed, boards and profiles removed, listeners closed')


if __name__ == '__main__':
    main()
