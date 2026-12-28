"""Offline checks for member-selected timing and split command delivery."""
import io
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

from build_invited import stage
import reader
from test_idle import evidence
from verified_reader import cases, check_report

EARLY, WAIT, SPLIT = ('invited-live-' + case for case in ('early', 'wait', 'split'))


class InputTests(unittest.TestCase):
    def test_input_matrix_retains_previous_cases(self):
        self.assertEqual(cases('585'), cases('583') + [(m, True) for m in (EARLY, WAIT, SPLIT)])

    def test_separate_build_marker(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder).resolve()
            (root / 'OWNED').write_bytes(b'583\n')
            with self.assertRaises(AssertionError):
                stage(root, live=True, member_input=True)
            (root / 'OWNED').write_bytes(b'585\n')
            self.assertTrue((stage(root, live=True, member_input=True) / 'link.rs').is_file())

    def test_require_original_transfer_after_healthy_wait_only(self):
        marker = b'Transfer581-1234567890abcdef'
        header = reader.ORIGIN + b' Invited577Subject'
        screen = b' '.join([header, *reader.NOTICE, marker, b'First577Line .Dot577Line Last577Line'])
        head = [('AUTHINFO PASS', 281), ('POST', 440), ('GROUP', 211), ('HEAD', 221)]
        for mode in (EARLY, WAIT):
            reader.validate(mode, screen, head + [('ARTICLE', 220)], reader.ORIGIN, marker)
        reader.validate(SPLIT, header, head + [('ARTICLE', 502)], reader.ORIGIN, marker)
        with self.assertRaises(AssertionError):
            reader.validate(SPLIT, screen, head + [('ARTICLE', 220)], reader.ORIGIN, marker)

    def test_no_fixed_idle_summary_or_false_discard(self):
        for mode, silent in [(WAIT, False), (SPLIT, True)]:
            rows = evidence(silent).splitlines()
            report = b'\n'.join(rows[:-2] + rows[-1:])
            check_report(mode, report)
            for bad in (evidence(silent), report.replace(b'receiver', b'publisher'),
                        b'peer581=verified\ncursor=unchanged'):
                with self.assertRaises(AssertionError):
                    check_report(mode, bad)

    def test_hold_remainder_until_adapter_confirms_both_discards(self):
        for replies in ([b'partial\r\n', b'discarded\r\n'], [b'discarded\r\n'],
                        [b'partial\r\n', b'220 body\r\n']):
            out = io.BytesIO()
            def control(*args, **kwargs):
                self.assertEqual(out.getvalue(), b'ART')
                return responses.pop(0)
            responses = list(replies)
            with patch.object(reader, 'response', side_effect=control):
                if replies[-1] == b'discarded\r\n' and len(replies) == 2:
                    reader.split_article(out, None, b'ARTICLE 1\r\n')
                    self.assertEqual(out.getvalue(), b'ARTICLE 1\r\n')
                else:
                    with self.assertRaises(AssertionError):
                        reader.split_article(out, None, b'ARTICLE 1\r\n')
                    self.assertEqual(out.getvalue(), b'ART')
