"""Offline checks for delayed and interrupted private output frames."""
import os
from pathlib import Path
import tempfile
import unittest

from build_invited import stage
from test_idle import evidence
import reader
from verified_reader import cases, check_report

DRAIN = 'invited-live-drain'
STALL = 'invited-live-stall'


def capture(data, mode):
    read, write = os.pipe()
    with os.fdopen(read, 'rb') as source:
        with os.fdopen(write, 'wb') as target:
            target.write(data)
        return reader.output_article(source, mode)


class OutputTests(unittest.TestCase):
    def test_output_keeps_prior_matrix(self):
        self.assertEqual(cases('587'), cases('585') + [(DRAIN, True), (STALL, True)])

    def test_output_target(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder).resolve()
            (root / 'OWNED').write_bytes(b'585\n')
            with self.assertRaises(AssertionError):
                stage(root, live=True, member_output=True)
            (root / 'OWNED').write_bytes(b'587\n')
            self.assertTrue((stage(root, live=True, member_output=True) / 'link.rs').is_file())

    def test_only_the_announced_prefix_can_precede_expiry_eof(self):
        self.assertEqual(capture(b'512\n220 ', STALL), (None, 512))
        for data in (b'512\n', b'512\n220 x', b'512\n221 ', b'4\n220 ', b'32769\n220 '):
            with self.assertRaises(AssertionError):
                capture(data, STALL)

    def test_healthy_requires_complete_response(self):
        self.assertEqual(capture(b'10\n220 x\r\n.\r\n', DRAIN), (b'220 x\r\n.\r\n', 10))
        for data in (b'10\n220 ', b'10\n220 x\r\ny\r\n', b'10\n502 x\r\n.\r\n'):
            with self.assertRaises(AssertionError):
                capture(data, DRAIN)

    def test_output_counts_and_discard_required(self):
        for mode, silent in [(DRAIN, False), (STALL, True)]:
            rows = evidence(silent).splitlines()
            result = b'expired 14950 4 512' if silent else b'complete 16001 512 512'
            proof = b'output587=' + result
            report = b'\n'.join(rows[:-2] + [proof, rows[-1]])
            check_report(mode, report, 512)
            for bad in (report.replace(proof, b''), report + b'\n' + proof,
                        report.replace(b'receiver', b'publisher'), report.replace(b' 512', b' 513'),
                        report.replace(b' 4 ', b' 5 ') if silent else report.replace(b'16001', b'100')):
                with self.assertRaises(AssertionError):
                    check_report(mode, bad, 512)

    def test_early_close_cannot_stand_in_for_a_stall_across_two_probes(self):
        rows = evidence(True).splitlines()
        report = b'\n'.join(rows[:-2] + [b'output587=expired 1 4 512', rows[-1]])
        with self.assertRaises(AssertionError):
            check_report(STALL, report, 512)

    def test_healthy_display_requires_one_response_and_one_transfer(self):
        header = reader.ORIGIN + b' Invited577Subject'
        marker = b'Transfer581-1234567890abcdef'
        screen = b' '.join([header, *reader.NOTICE, marker, b'First577Line .Dot577Line Last577Line'])
        trace = [('AUTHINFO PASS', 281), ('POST', 440), ('GROUP', 211), ('HEAD', 221), ('ARTICLE', 220)]
        reader.validate(DRAIN, screen, trace, reader.ORIGIN, marker)
        for data, events in [(screen + marker, trace), (screen, trace + [('ARTICLE', 220)])]:
            with self.assertRaises(AssertionError):
                reader.validate(DRAIN, data, events, reader.ORIGIN, marker)


class MemberTlsStageTests(unittest.TestCase):
    def test_incremental_tls_requires_distinct_marked_carrier(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder).resolve()
            (root / 'OWNED').write_bytes(b'587\n')
            with self.assertRaises(AssertionError):
                stage(root, live=True, member_tls=True)
            (root / 'OWNED').write_bytes(b'593\n')
            with self.assertRaises(AssertionError):
                stage(root, member_tls=True)
            source = stage(root, live=True, member_tls=True)
            self.assertTrue((source / 'member_tls.rs').is_file())
            self.assertIn('mod member_tls;', (source / 'tests.rs').read_text())
