"""Controlled slrn followups for disposable rejecting and local-only fixtures."""
import os
import re
import select
import time

from reader import NOTICE, require

REFERENCE = b'<receipt577@member.faction.invalid>'


def stale_reference(root, reference):
    require(re.fullmatch(rb'<[0-9a-f]{32}@member\.faction\.invalid>', reference),
            'invalid stale reference')
    (root / 'stale605').write_bytes(reference + b'\n')


def prepare(root):
    # Never run an editor chosen by a host profile or use the operator's identity.
    (root / 'edit601').write_text(
        'set -eu\ncp "$1" draft601\n'
        'if test -f stale605; then\n'
        '  IFS= read -r stale < stale605\n'
        '  sed "s/^References: .*/References: $stale/" draft601 | sed \'/^$/q\' > "$1"\n'
        'else\n'
        "  sed '/^$/q' draft601 > \"$1\"\n"
        'fi\n'
        "printf 'Synthetic601Reply\\n' >> \"$1\"\n")
    with (root / 'config').open('a') as config:
        config.write('set username "member570"\nset hostname "member.invalid"\n'
                     'set realname "Test Member"\nset cc_followup 0\n'
                     'set generate_message_id 0\nset abort_unmodified_edits 0\n'
                     'set post_editor_command "/bin/sh ./edit601 %s"\n')


def check_draft(draft, marker, reference=REFERENCE):
    headers, body = draft.split(b'\n\n', 1)
    lines = headers.splitlines()
    require(not any(row.startswith((b' ', b'\t')) for row in lines), 'folded draft header')
    for line in (b'Newsgroups: faction.local.r1', b'Subject: Re: Invited577Subject',
                 b'References: ' + reference):
        name = line.split(b':', 1)[0].lower() + b':'
        require([row for row in lines if row.lower().startswith(name)] == [line],
                'wrong draft headers')
    for item in (*NOTICE, marker, b'First577Line'):
        require(any(line.startswith(b'>') and item in line for line in body.splitlines()),
                'missing automatic quote')


def check_submission(data, marker, reference):
    headers = data.split(b'\r\n\r\n', 1)[0].split(b'\r\n')
    for name, value in ((b'Newsgroups:', b'faction.local.r1'), (b'References:', reference)):
        require([line for line in headers if line.lower().startswith(name.lower())] ==
                [name + b' ' + value], 'wrong submitted headers')
    require(data.endswith(b'\r\n\r\nSynthetic601Reply\r\n.\r\n') and marker not in data,
            'unexpected draft contents')


def check_events(events, accepted=False):
    expected = [('AUTHINFO PASS', 281), ('POST', 340), ('OTHER', 441),
                ('LIST ACTIVE', 215), ('GROUP', 211), ('HEAD', 221), ('ARTICLE', 220),
                ('POST', 340), ('submission', 240 if accepted else 441)]
    commands = {name for name, _ in expected}
    require([event for event in events if event[0] in commands] == expected,
            'expected empty probe, discovery, one article and one deliberate followup')


def forward_result(peer, tls, trace, receive, accepted=False):
    result = receive(tls)
    require(result == b'240 saved locally only\r\n' if accepted else result.startswith(b'441 '),
            'unexpected followup result')
    peer.sendall(result)
    trace.append(('submission', 240 if accepted else 441))
    check_events(trace, accepted)


def submit(root, master, peer, tls, marker, trace, receive, reference=REFERENCE,
           submitted_reference=None, accepted=False):
    # Only fixed keystrokes in response to the staged reader's known prompts.
    os.write(master, b'f')
    end = time.monotonic() + 12
    screen = bytearray()
    confirmed = False
    edited = False
    while time.monotonic() < end:
        ready = select.select([master, peer], [], [], 0.1)[0]
        if master in ready:
            screen.extend(os.read(master, 8192))
            require(len(screen) <= 65536, 'prompt output limit')
            if not confirmed and b'Are you sure you want to followup' in screen:
                os.write(master, b'y')
                confirmed = True
            if not edited and b'Post the message?' in screen:
                draft = root / 'draft601'
                require(draft.stat().st_size <= 8192, 'oversize editor draft')
                check_draft(draft.read_bytes(), marker, reference)
                os.write(master, b'y')
                edited = True
        if peer in ready:
            require(edited, 'submission before editor confirmation')
            break
    else:
        raise AssertionError(f'no followup request after confirmation={confirmed}, edit={edited}')
    with peer.makefile('rb') as source:
        require(source.readline(513) == b'POST\r\n', 'missing deliberate POST')
        tls.sendall(b'POST\r\n')
        control = receive(tls)
        require(control.startswith(b'340 '), 'missing continuation')
        trace.append(('POST', 340))
        peer.sendall(control)
        data = bytearray()
        while len(data) < 4096:
            line = source.readline(513)
            require(len(line) <= 512 and line.endswith(b'\r\n') and len(data)+len(line) <= 4096,
                    'bad followup length or framing')
            data.extend(line)
            if line == b'.\r\n':
                break
        check_submission(data, marker, reference if submitted_reference is None else submitted_reference)
        tls.sendall(data)
        forward_result(peer, tls, trace, receive, accepted)
    # slrn refreshes the status line before returning or offering a retry.
    if not accepted:
        screen.clear()
    end = time.monotonic() + 6
    while time.monotonic() < end:
        ready = select.select([master, peer], [], [], 0.1)[0]
        require(peer not in ready, 'unexpected reader request after submission')
        if master in ready:
            screen.extend(os.read(master, 8192))
            require(len(screen) <= 65536, 'posting output limit')
            if accepted and posting_complete(screen):
                require(not select.select([peer], [], [], 0.3)[0], 'unexpected request after local acceptance')
                print('Observed slrn posting confirmation', flush=True)
                return
            if not accepted and cancellation_ready(screen):
                os.write(master, b'c')
                require(not select.select([peer], [], [], 0.3)[0], 'unexpected repost')
                print('Observed rejection and selected Cancel', flush=True)
                return
    if accepted:
        raise AssertionError('missing slrn posting confirmation')
    raise AssertionError('missing rejection or retry menu')


def posting_complete(screen):
    # Reconstruct the 40x160 xterm status row. S-Lang can retain "Post"
    # from the question, write "ing ..." at column 5, then "...done." at 8.
    row = bytearray(b' ' * 160)
    column = 0
    for part in re.split(rb'(\x1b\[[0-9;?]*[a-zA-Z]|\x1b\(B|\r|\n)', screen):
        if part == b'\r':
            column = 0
        elif part == b'\n':
            row[:] = b' ' * 160
            column = 0
        elif part == b'\x1b[K' and column is not None:
            row[column:] = b' ' * (160 - column)
        elif part.startswith(b'\x1b'):
            if part.endswith((b'H', b'f')):
                pos = re.fullmatch(rb'\x1b\[40;([0-9]{1,3})[Hf]', part)
                column = int(pos[1]) - 1 if pos and 1 <= int(pos[1]) <= 160 else None
        elif column is not None:
            data = part[:160 - column]
            row[column:column + len(data)] = data
            column += len(data)
            if row.rstrip() == b'Posting...done.':
                return True
    return False


def cancellation_ready(screen):
    plain = re.sub(rb'\x1b\[[0-9;?]*[a-zA-Z]', b'', screen.replace(b'\x1b(B', b''))
    return re.search(rb'Article rejected:.*441 rejected by private trial.*Repost.*Edit.*Cancel',
                     plain, re.S) is not None
