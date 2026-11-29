#!/usr/bin/env python3
"""Owned #401 worker proof through existing stdlib controlled TLS/MAM homes.

Never provisions a service or uses a saved playground. Synthetic private state
and raw failures stay in the supplied owner root; every child/listener is reaped.
"""
import argparse
import base64
import copy
import hashlib
import json
import os
from pathlib import Path
import select
import ssl
import subprocess
import time
from xml.etree import ElementTree as ET

import probe_foreground_conversation as fixture

PASS = 'owned synthetic worker checkpoint passphrase'
HOME = 'owned synthetic home password'
CASES = ('good', 'partial', 'dedup', 'tracking-off', 'revoked', 'recovered', 'full', 'expired', 'changed-config')


class ReceiveRelay(fixture.Relay):
    def request(self, actor, raw):
        request = fixture.element(raw)
        if actor != 1 or request.find('{' + fixture.MAM + '}query') is None:
            raise ValueError('worker emitted a non-MAM IQ or used wrong home')
        return super().request(actor, raw)

    def message(self, actor, raw):
        if getattr(self, 'receiving', False):
            raise ValueError('receive-only worker sent an application message')
        return super().message(actor, raw)


def command(binary, root, action, *arguments):
    result = subprocess.run([str(binary), action, str(root), *arguments], input=(PASS + '\n').encode(),
                            capture_output=True, timeout=15)
    (root / (action + '.stdout')).write_bytes(result.stdout)
    (root / (action + '.stderr')).write_bytes(result.stderr)
    if result.returncode or result.stderr:
        raise ValueError('synthetic native setup/inspection failed')
    return result.stdout


def bounded_line(process, timeout=10):
    if not select.select([process.stdout], [], [], timeout)[0]:
        raise TimeoutError('owned worker driver did not progress')
    line = process.stdout.readline(4097)
    if not line or len(line) > 4096:
        raise ValueError('missing or unbounded worker status')
    return line


def case(binary, parent, name, openssl):
    root = parent / name
    root.mkdir(mode=0o700)
    (root / 'OWNED').write_bytes(fixture.MARKER)
    command(binary, root, 'seed', *(['tracking-off'] if name == 'tracking-off' else []))
    command(binary, root, 'inspect')
    before = (root / 'inspection.private').read_text()
    (root / 'before.private').write_text(before)
    relay = ReceiveRelay(root)
    relay.message(0, (root / 'bootstrap.xml').read_bytes())
    relay.message(1, (root / 'reply.xml').read_bytes())
    if name == 'dedup':
        # A recognized received duplicate and own sent echo have new server IDs.
        old = relay.archives[1][0][1]
        relay.archives[1].append(('fixture1-3', old))
    else:
        relay.message(0, (root / 'first.xml').read_bytes())
        second = (root / 'second.xml').read_bytes()
        if name == 'partial':
            stanza = ET.fromstring(second)
            payload = stanza.find('{' + fixture.OMEMO + '}encrypted/{' + fixture.OMEMO + '}payload')
            raw = bytearray(base64.b64decode(payload.text, validate=True)); raw[0] ^= 1
            payload.text = base64.b64encode(raw).decode()
            second = ET.tostring(stanza)
        relay.message(0, second)
    relay.receiving = True
    initial_messages = len(relay.messages)
    cert_root = root / 'cert'
    cert_root.mkdir(mode=0o700)
    pair, ca = fixture.certificates(cert_root, 'away.test', openssl)
    peer = fixture.LiveHome(root, 1, relay, pair, HOME)
    pin = hashlib.sha256(ssl.PEM_cert_to_DER_cert(pair[0].read_text())).hexdigest()
    config = root / 'receiver.toml'
    config.write_text('version = 1\naccount = "bob@away.test"\nendpoint = "127.0.0.1:' + str(peer.port)
                      + '"\ndomain = "away.test"\nca = ' + json.dumps(str(ca)) + '\npin = "' + pin + '"\n')
    config.chmod(0o600)
    process = None
    output = b''
    try:
        process = subprocess.Popen([str(binary), 'watch', str(root), name], stdin=subprocess.PIPE,
                                   stdout=subprocess.PIPE, stderr=subprocess.PIPE, bufsize=0)
        process.stdin.write((PASS + '\n' + HOME + '\n').encode()); process.stdin.flush()
        first = bounded_line(process)
        output += first
        if name in ('good', 'partial', 'dedup', 'tracking-off'):
            assert first == b'ready\n', first
            assert peer.connections == 0 and peer.authenticated == 0, 'admission connected before activation'
            process.stdin.write(b'activate\n'); process.stdin.flush()
            output += bounded_line(process)
        else:
            assert first != b'ready\n', 'inactive state became ready'
        process.stdin.close()
        process.wait(timeout=15)
        error = process.stderr.read(4097)
        assert process.returncode == 0 and not error
        assert b'Status' not in output or b'Finished' in output
        assert b'Finished' in output and b'attempts: ' in output
        assert PASS.encode() not in output and HOME.encode() not in output
        assert not any(marker in output for marker in (b'authenticated fresh body', b'home.test', b'away.test'))
        command(binary, root, 'inspect')
        after = (root / 'inspection.private').read_text()
        if name in ('good', 'partial', 'dedup', 'tracking-off'):
            assert peer.connections == peer.authenticated == peer.bindings == 1
            assert len(relay.queries) == 1 and len(relay.messages) == initial_messages
            assert 'received|owned bootstrap|authenticated bootstrap body|' in after
            assert 'sent|owned pending reply|authenticated reply body|' in after
            assert 'pending=' + '02' * 16 in after
            if name != 'tracking-off':
                assert 'Some(true)' in after, 'previous read decision changed'
            if name in ('good', 'tracking-off'):
                expected = 'None' if name == 'tracking-off' else 'Some(2)'
                assert 'received=3\nretained=4\nunread=' + expected in after
                assert 'cursor=fixture1-4' in after
                assert b'newly_retained: 2' in output and b'error: None' in output
            elif name == 'partial':
                assert 'received=2\nretained=3\nunread=Some(1)' in after
                assert 'cursor=fixture1-3' in after
                assert 'authenticated fresh body two' not in after
                assert b'newly_retained: 1' in output and b'Network(State)' in output
            else:
                assert 'received=1\nretained=2\nunread=Some(0)' in after
                assert 'cursor=fixture1-3' in after
                assert b'newly_retained: 0' in output and b'error: None' in output
        else:
            assert peer.connections == peer.authenticated == 0
            assert b'attempts: 0' in output
            if name in ('expired', 'changed-config'):
                assert before == after, 'pre-authentication refusal mutated canonical state'
        assert peer.failure is None, peer.failure
        return dict(case=name, result='pass', connections=peer.connections, authenticated=peer.authenticated,
                    mam_queries=len(relay.queries), worker_messages=0, publication=0, presence=0)
    finally:
        if process is not None and process.poll() is None:
            process.kill(); process.wait(timeout=5)
        peer.close()
        (root / 'watch.stdout').write_bytes(output)
        assert not peer.thread.is_alive() and (process is None or process.poll() is not None)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--binary', type=Path, required=True)
    parser.add_argument('--owned-root', type=Path, required=True)
    parser.add_argument('--openssl', default='/opt/homebrew/opt/openssl@3/bin/openssl')
    args = parser.parse_args()
    root = args.owned_root.resolve()
    if root.stat().st_uid != os.getuid() or root.stat().st_mode & 0o777 != 0o700 or not (root/'OWNED').is_file():
        raise ValueError('explicit marked private worker root required')
    outcomes = [case(args.binary.resolve(), root, name, args.openssl) for name in CASES]
    record = dict(result='pass', outcomes=outcomes, children_reaped=True, listeners_closed=True,
                  scope='owned-host-worker-controlled-TLS-MAM', netbsd_qualified=False,
                  private_synthetic_inputs_retained=True)
    (root/'results.json').write_text(json.dumps(record, indent=2)+'\n')
    print(json.dumps(record))


if __name__ == '__main__':
    main()
