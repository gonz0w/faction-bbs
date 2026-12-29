"""#609 controlled author choice after slrn's independent local posting result."""
from dataclasses import dataclass
from io import BytesIO
import quopri
import re

from reader import require


PEER = b'ab' * 16
NOTICE = b'Both operators can read this article. Recipients can retain copies after withdrawal.'
LIMITS = b'Session only. Up to 16 articles of 4096 bytes per direction. Fresh consent after loss.'
CASES = ('approve', 'cancel', 'mismatch', 'revoked')
DELIVERY_CASES = CASES + ('withdrawn', 'hidden')


@dataclass(frozen=True)
class Offer:
    preview: bytes
    wire: bytes
    message_id: bytes
    post: int
    room: int
    peer: bytes


def parse_offer(data):
    require(0 < len(data) <= 8192 and data.endswith(b'\r\n.\r\n'), 'invalid consent preview bounds')
    require(all(32 <= byte <= 126 or byte in (10, 13) for byte in data) and
            b'\r' not in data.replace(b'\r\n', b'') and b'\n' not in data.replace(b'\r\n', b''),
            'unsafe consent preview text')
    require(b'\r\n\r\n' in data[:-3], 'missing consent article separator')
    envelope, wire = data[:-3].split(b'\r\n\r\n', 1)
    rows = envelope.split(b'\r\n')
    require(len(rows) == 6 and rows[:3] == [b'215 offer', b'Destination: harbor ' + PEER, b'Room: 1']
            and rows[4:] == [NOTICE, LIMITS], 'wrong consent destination or notices')
    post = re.fullmatch(rb'Local post: ([1-9][0-9]{0,9})', rows[3])
    require(post is not None, 'invalid local post')
    require(len(wire) <= 4096 and wire.count(b'\r\n\r\n') == 1, 'invalid consent article bounds')
    headers, body = wire.split(b'\r\n\r\n')
    lines = headers.split(b'\r\n')
    require(len(lines) == 9, 'wrong consent article headers')
    date = re.fullmatch(rb'Date: [0-9]{2} (Jan|Feb|Mar|Apr|May|Jun|Jul|Aug|Sep|Oct|Nov|Dec) '
                        rb'[0-9]{4} [0-9]{2}:[0-9]{2}:[0-9]{2} \+0000', lines[0])
    alias = re.fullmatch(rb'Message-ID: <([0-9a-f]{32})@origin\.invalid>', lines[2])
    require(date is not None and alias is not None, 'invalid consent article identity')
    require(lines[1] == b'From: author-' + alias[1] + b'@origin.invalid' and lines[3:] == [
        b'Newsgroups: faction.invited', b'Path: origin.invalid!not-for-mail',
        b'Subject: Re: Invited577Subject', b'MIME-Version: 1.0',
        b'Content-Type: text/plain; charset=utf-8', b'Content-Transfer-Encoding: quoted-printable']
        and body == b'Synthetic601Reply=\r\n', 'wrong exact reply article')
    return Offer(data, wire, b'<' + alias[1] + b'@origin.invalid>', int(post[1]), 1, PEER)


def ask_author(preview, output, read_answer):
    """Write only the validated synthetic profile to the author's private view."""
    offer = parse_offer(preview)
    body = quopri.decodestring(offer.wire.split(b'\r\n\r\n', 1)[1])
    output.write(preview.removeprefix(b'215 offer\r\n')[:-3])
    output.write(b'\nDecoded reply\n' + body + b'\n')
    output.write(b'Type SHARE to approve this reply for this destination. Enter cancels.\n')
    output.flush()
    return read_answer() == b'SHARE\n'


def decision(offer, author=None):
    """Present the whole offer to a separate injected author. Absence cancels."""
    require(parse_offer(offer.preview) == offer, 'choice differs from displayed offer')
    answer = False if author is None else author(offer.preview)
    require(type(answer) is bool, 'explicit author answer required')
    if not answer:
        return b'CANCEL\r\n'
    return (b'SHARE ' + offer.message_id + b' ' + str(offer.post).encode() + b' '
            + str(offer.room).encode() + b' ' + offer.peer + b'\r\n')


def exchange(tls, receive, case, deliver=False):
    require(case in (DELIVERY_CASES if deliver else CASES), 'invalid consent case')
    tls.sendall(b'XPREVIEW\r\n')
    offer = parse_offer(receive(tls))

    def controlled_author(shown):
        # This synthetic decision is independent of all slrn keystrokes.
        with BytesIO() as view:
            def answer():
                require(offer.wire in view.getvalue(), 'incomplete author view')
                return b'\n' if case == 'cancel' else b'SHARE\n'
            return ask_author(shown, view, answer)

    command = decision(offer, controlled_author)
    if case == 'mismatch':
        command = command.removesuffix(PEER + b'\r\n') + b'cd' * 16 + b'\r\n'
    tls.sendall(command)
    if deliver and case == 'approve':
        expected = b'250 delivered to invited peer\r\n'
    elif deliver and case in ('withdrawn', 'hidden'):
        expected = b'450 transfer stopped\r\n'
    else:
        expected = b'250 verified and withdrawn\r\n' if case == 'approve' else b'450 local only\r\n'
    require(receive(tls) == expected, 'unexpected separate consent result')
    print('Separate controlled author decision', case, flush=True)
    return offer.message_id


def check_report(report, case, deliver=False):
    require(case in (DELIVERY_CASES if deliver else CASES), 'invalid consent report case')
    if deliver:
        if case == 'approve':
            outcome = b'delivered exports=1 visible=1'
        elif case in ('withdrawn', 'hidden'):
            outcome = b'stopped reserved=1 visible=0'
        else:
            outcome = b'denied exports=0 visible=0'
        expected = b'delivery611=' + case.encode() + b' ' + outcome
    else:
        outcome = b'verified-withdrawn' if case == 'approve' else b'denied'
        expected = b'consent609=' + case.encode() + b' ' + outcome + b' zero-exports'
    require([row for row in report.splitlines() if row.startswith((b'consent609=', b'delivery611='))] ==
            [expected], 'missing separate consent evidence')
