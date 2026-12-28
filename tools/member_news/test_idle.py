"""Offline acceptance for the post-HEAD idle trial."""
from pathlib import Path
import tempfile
import unittest

from build_invited import stage
from reader import NOTICE, ORIGIN, validate
from verified_reader import cases, check_report

HEALTHY = 'invited-live-idle'
SILENT = 'invited-live-silent'


def evidence(silent):
    rows = ['peer581=verified']
    for sent in ([5000, 10001] if silent else [5000, 10001, 15002]):
        for side in ('publisher', 'receiver'):
            rows.append(f'idle583={side} {sent} {15000 if silent else sent + 15000}')
    if silent:
        rows.extend(['idle583=discard publisher 15001', 'idle583=discard receiver 15002'])
    rows.append('idle583=expired 16000' if silent else 'idle583=healthy 16001')
    rows.append('cursor=unchanged')
    return '\n'.join(rows).encode()


class IdleTests(unittest.TestCase):
    def test_separate_trial_keeps_previous_cases(self):
        self.assertEqual(cases('583'), cases('581') + [(HEALTHY, True), (SILENT, True)])

    def test_private_target(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory).resolve()
            (root / 'OWNED').write_bytes(b'581\n')
            with self.assertRaises(AssertionError):
                stage(root, live=True, idle=True)
            (root / 'OWNED').write_bytes(b'583\n')
            self.assertTrue((stage(root, live=True, idle=True) / 'link.rs').is_file())

    def test_require_both_schedules_and_send_time_deadlines(self):
        for mode, silent in [(HEALTHY, False), (SILENT, True)]:
            report = evidence(silent)
            check_report(mode, report)
            for invalid in (evidence(not silent), report.replace(b'receiver', b'publisher'),
                            report.replace(b'5000 ', b'4999 ', 1),
                            report.replace(b'10001 ', b'14001 '),
                            report.replace(b' 15000\n', b' 20000\n') if silent else
                            report.replace(b' 20000\n', b' 20001\n'),
                            report.split(b'idle583=')[0] + b'cursor=unchanged'):
                with self.assertRaises(AssertionError):
                    check_report(mode, invalid)

    def test_only_healthy_idle_displays_transfer(self):
        marker = b'Transfer581-1234567890abcdef'
        header = ORIGIN + b' Invited577Subject'
        screen = b' '.join([header, *NOTICE, marker, b'First577Line .Dot577Line Last577Line'])
        head = [('AUTHINFO PASS', 281), ('POST', 440), ('GROUP', 211), ('HEAD', 221)]
        validate(HEALTHY, screen, head + [('ARTICLE', 220)], ORIGIN, marker)
        validate(SILENT, header, head + [('ARTICLE', 502)], ORIGIN, marker)
        with self.assertRaises(AssertionError):
            validate(SILENT, screen, head + [('ARTICLE', 220)], ORIGIN, marker)
        with self.assertRaises(AssertionError):
            validate(HEALTHY, screen, head[:-1] + [('ARTICLE', 220)], ORIGIN, marker)

    def test_silent_requires_observed_expiry_on_each_board(self):
        report = evidence(True)
        for bad in (report.replace(b'discard receiver 15002', b'discard receiver 14999'),
                    report.replace(b'idle583=discard publisher 15001', b''),
                    report.replace(b'discard publisher', b'discard receiver')):
            with self.assertRaises(AssertionError):
                check_report(SILENT, bad)
