"""#599 approved loopback trial. The reader side owns only the TLS client."""
import argparse
import errno
import os
from pathlib import Path
import re
import secrets
import select
import socket
import ssl
import subprocess
import sys
import tempfile
import time

from news_tls import certificate_set, client_context
from reader import DRAIN, STALL, interact, require, stop
from verified_reader import check_denial, check_schedule, session


def observed_alias(data, expected=None):
    rows = data.split(b'\r\n')
    status = re.fullmatch(rb'(220|221) 1 (<[0-9a-f]{32}@member\.faction\.invalid>)', rows[0])
    require(status is not None, 'missing opaque article status')
    alias = status[2]
    headers = rows[1:rows.index(b'') if b'' in rows else rows.index(b'.')]
    require([line for line in headers if line.lower().startswith(b'message-id:')] ==
            [b'Message-ID: ' + alias] and (expected is None or alias == expected),
            'article reference changed')
    return alias


def receive(stream, expired=False):
    """Buffer one bounded reply on the device. Never forward a partial article."""
    data = bytearray()
    end = time.monotonic() + 22
    while len(data) < 32768:
        remaining = end - time.monotonic()
        require(remaining > 0, 'TLS reply deadline')
        stream.settimeout(remaining)
        try:
            part = stream.recv(32768 - len(data))
        except ssl.SSLEOFError:
            require(expired and data == b'220 ', 'unexpected TLS truncation')
            return None
        require(part and len(data) + len(part) <= 32768, 'short or oversized reply')
        data.extend(part)
        if expired:
            require(b'220 '.startswith(data), 'unexpected data after prefix')
            continue
        if len(data) < 4:
            continue
        require(data[:3].isdigit() and data[3] == 32, 'invalid status')
        endmark = (b'\r\n.\r\n' if data[:3] in (b'101', b'215', b'220', b'221', b'224')
                   else b'\r\n')
        pos = data.find(endmark)
        if pos >= 0:
            require(pos + len(endmark) == len(data), 'extra reply bytes')
            return bytes(data)
    raise AssertionError('reply exceeded limit')


def verify(mode, report, received):
    def events(prefix):
        return [line[len(prefix):] for line in report.splitlines() if line.startswith(prefix)]

    proof = events(b'reader599=')
    if mode == 'wrong-name':
        require(proof == [b'denied-before-login'] and not events(b'peer581=') and not received,
                'unexpected login activity')
        return
    require(events(b'peer581=') == [b'verified'] and b'cursor=unchanged' in report,
            'missing verified receipt or state check')
    rows = events(b'idle583=')
    if mode == 'invited-live-pending':
        require(not proof and not received and not rows, 'unexpected pending delivery')
        return
    require(len(proof) == 1 and re.fullmatch(rb'\d+ \d+ \d+', proof[0]), 'missing delivery evidence')
    accepted, total, waits = map(int, proof[0].split())
    require(0 < waits <= 2048 and 4 < total <= 32768 and
            received == accepted == (4 if mode == STALL else total), 'invalid byte counts')
    check_schedule(mode == STALL, rows)


def followup_report(report, bound_case=None, local=False):
    if local:
        posts = 3 if bound_case == 'current' else 2
        intact = [row for row in report.splitlines() if row.startswith(b'intact posts=')]
        require(len(intact) == 1 and
                re.fullmatch(rb'intact posts=' + str(posts).encode() + rb' cursor=unchanged value=\d+', intact[0]),
                'unexpected local post count')
    proof = ([b'followup601=empty rejected', b'followup601=matched rejected zero-exports']
             if bound_case is None else
             [b'followup601=empty rejected',
              (b'followup607=' if local else b'followup605=') + bound_case.encode() +
              (b' accepted zero-exports' if local and bound_case == 'current' else b' rejected zero-exports')])
    require(b'cursor=unchanged' in report and b'peer581=verified' in report and
            [row for row in report.splitlines() if row.startswith((b'followup601=', b'followup605=', b'followup607='))] == proof,
            'missing followup evidence')


def exchange(master, peer, proc, ca, address, mode, token, marker, trace, root,
             bound_case=None, previous=None, local=False, consent_case=None, deliver=False):
    sizes = []
    aliases = []
    consent_id = None
    context = client_context(ca)
    with socket.create_connection(address, timeout=4) as raw:
        try:
            secure = context.wrap_socket(raw, server_hostname=address[0], suppress_ragged_eofs=False)
        except ssl.SSLCertVerificationError as error:
            check_denial(peer, mode, error)
            return 0
        with secure:
            require(mode != 'wrong-name' and secure.version() == 'TLSv1.3', 'invalid endpoint')
            def reply(article):
                data = receive(secure, article and mode == STALL)
                if article:
                    require(data is None or data.startswith(b'220 '), 'article refused')
                if bound_case is not None and data is not None and data[:3] in (b'220', b'221'):
                    aliases.append(observed_alias(data, aliases[0] if aliases else None))
                return data

            with secure.makefile('wb') as commands:
                interact(master, peer, proc, mode, token, trace, discover=True, marker=marker,
                         commands=commands, native=reply, sizes=sizes)
            if mode == 'invited-live-followup':
                from followup import submit
                if bound_case is None:
                    submit(root, master, peer, secure, marker, trace, receive)
                else:
                    require(len(aliases) == 2, 'expected HEAD and ARTICLE reference')
                    require(previous is None or aliases[0] != previous, 'session reference reused')
                    submit(root, master, peer, secure, marker, trace, receive,
                           reference=aliases[0],
                           submitted_reference=previous if bound_case == 'stale' else aliases[0],
                           accepted=local and bound_case == 'current')
                if consent_case is not None:
                    from reply_consent import exchange as author_exchange
                    consent_id = author_exchange(secure, receive, consent_case, deliver=deliver)
            if mode != STALL:
                secure.settimeout(3)
                require(secure.recv(1) == b'', 'unexpected trailing response')
    if mode == 'invited-live-followup':
        return (aliases[0], consent_id) if consent_case is not None else aliases[0] if bound_case is not None else None
    if mode == 'invited-live-pending':
        require(not sizes and trace[-1] == ('AUTHINFO PASS', 481), 'missing pending denial')
        return 0
    require(('LIST ACTIVE', 215) in trace and ('GROUP', 211) in trace and len(sizes) == 1,
            'missing discovery or article')
    return sizes[0]


def run_case(root, adapter, reader, trust, ca, mode, bound_case=None, previous=None, local=False, consent_case=None, deliver=False):
    trace = []
    result = []
    marker = b'Transfer581-' + secrets.token_hex(8).encode()
    data = root / 'boards'
    data.mkdir(mode=0o700)

    def native(master, peer, token):
        if bound_case == 'stale':
            from followup import stale_reference
            stale_reference(root, previous)
        env = dict(MEMBER_TLS_FIXTURES=str(trust), PAIRED_PULL_FIXTURES=str(trust / 'boards'),
                   MEMBER_NEWS_TEST_ROOT=str(data), TMPDIR=str(data), READER_CASE=mode,
                   MEMBER_NEWS_TOKEN=token, TRANSFER_MARKER=marker.decode())
        if bound_case is not None:
            env['BOUND_CASE'] = bound_case
        if local:
            env['LOCAL_FOLLOWUP'] = '1'
        if consent_case is not None:
            env['CONSENT_CASE'] = consent_case
        if deliver:
            env['DELIVER_REPLY'] = '1'
        followup = mode == 'invited-live-followup'
        with subprocess.Popen([adapter, '--ignored', '--nocapture', '--test-threads=1',
                               'serve_followup' if followup else 'serve_reader_tls'], cwd=data, env=env,
                              stdout=subprocess.DEVNULL, stderr=subprocess.PIPE) as proc:
            try:
                require(select.select([proc.stderr], [], [], 5)[0], 'adapter startup timeout')
                port = proc.stderr.readline(32)
                require(re.fullmatch(rb'port=\d+\n', port), 'missing private listener')
                address = ('127.0.0.1', int(port[5:]))
                received = exchange(master, peer, proc, ca, address, mode, token, marker, trace, root,
                                    bound_case, previous, local, consent_case, deliver)
                result.append(received)
                require(proc.wait(timeout=5) == 0, 'receiving board failed')
            finally:
                stop(proc)
            report = proc.stderr.read(16384)
            require(len(report) < 16384, 'unexpected diagnostic volume')
            if followup:
                followup_report(report, bound_case, local)
                if consent_case is not None:
                    from reply_consent import check_report
                    check_report(report, consent_case, deliver=deliver)
            else:
                verify(mode, report, received)
            for row in report.splitlines():
                if row.startswith((b'idle583=', b'reader599=')):
                    print(row.decode('ascii'))
        with socket.socket() as check:
            check.settimeout(1)
            require(check.connect_ex(address) == errno.ECONNREFUSED, 'board listener remained open')
        require(not list(data.iterdir()), 'board data remains')

    session(root, reader, adapter, mode, trace, ca, {}, True, native=native)
    print(consent_case or bound_case or mode, trace, flush=True)
    return result[0]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--target', type=Path, required=True)
    parser.add_argument('--reader', type=Path, required=True)
    trial = parser.add_mutually_exclusive_group()
    trial.add_argument('--followup', action='store_true', help='run the #601 rejecting trial')
    trial.add_argument('--bound-reader', action='store_true', help='run the #605 bound reference trial')
    trial.add_argument('--local-followup', action='store_true', help='run the #607 local acceptance trial')
    trial.add_argument('--reply-consent', action='store_true', help='run the #609 separate author decision trial')
    trial.add_argument('--deliver-reply', action='store_true', help='run the #611 invited peer delivery trial')
    args = parser.parse_args()
    os.umask(0o077)
    target = args.target.resolve(strict=True)
    reader = args.reader.resolve(strict=True)
    adapter = (target / 'adapter/member-news').resolve(strict=True)
    marker = b'611\n' if args.deliver_reply else b'609\n' if args.reply_consent else b'607\n' if args.local_followup else b'605\n' if args.bound_reader else b'601\n' if args.followup else b'599\n'
    require(not args.target.is_symlink() and not target.stat().st_mode & 0o077
            and (target / 'OWNED').read_bytes() == marker
            and reader.is_relative_to(target) and adapter.is_relative_to(target), 'private target required')
    sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
    from check_invited_news import credentials
    with tempfile.TemporaryDirectory(prefix='trust599-', dir=target) as folder:
        trust = Path(folder)
        ca, _ = certificate_set(trust)
        (trust / 'boards').mkdir(mode=0o700)
        for side in ('owner', 'subscriber'):
            credentials(trust / 'boards', side)
        bound = args.bound_reader or args.local_followup or args.reply_consent or args.deliver_reply
        modes = (('approve', 'cancel', 'mismatch', 'revoked', 'withdrawn', 'hidden') if args.deliver_reply else
                 ('approve', 'cancel', 'mismatch', 'revoked') if args.reply_consent else
                 ('current', 'stale', 'revoked') if bound else
                 ('invited-live-followup',) if args.followup else
                 ('wrong-name', 'invited-live-pending', DRAIN, STALL))
        previous = None
        observed = set()
        offers = set()
        for case in modes:
            mode = 'invited-live-followup' if bound else case
            bound_case = 'current' if args.reply_consent or args.deliver_reply else case if bound else None
            with tempfile.TemporaryDirectory(prefix='reader599-', dir=target) as tmp:
                extra = {'consent_case': case} if args.reply_consent or args.deliver_reply else {}
                if args.deliver_reply:
                    extra['deliver'] = True
                alias = run_case(Path(tmp), adapter, reader, trust, ca, mode,
                                 bound_case, previous, local=args.local_followup or args.reply_consent or args.deliver_reply, **extra)
                if args.reply_consent or args.deliver_reply:
                    alias, offer_id = alias
                    require(offer_id not in offers, 'consent offer identity reused')
                    offers.add(offer_id)
                if bound:
                    require(alias not in observed, 'session reference reused')
                    observed.add(alias)
                    if previous is None:
                        previous = alias
            require(not Path(tmp).exists(), 'profile remains')
    require(not trust.exists(), 'identities remain')
    print(len(modes), 'cases passed, boards and profiles removed, children reaped, listeners closed')


if __name__ == '__main__':
    main()
