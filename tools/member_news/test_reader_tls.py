"""Offline oracles for the staged ordinary reader and one receiving board."""
from pathlib import Path
import ssl
import tempfile
import unittest
from unittest.mock import Mock

from build_invited import stage


class ReaderTlsTests(unittest.TestCase):
    def test_separate_target_with_existing_controls(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            (root / 'OWNED').write_bytes(b'593\n')
            with self.assertRaises(AssertionError):
                stage(root, live=True, reader_tls=True)
            (root / 'OWNED').write_bytes(b'599\n')
            with self.assertRaises(AssertionError):
                stage(root, reader_tls=True)
            src = stage(root, live=True, reader_tls=True)
            self.assertTrue((src / 'reader_tls.rs').is_file())
            member = (src / 'member_tls.rs').read_text()
            self.assertIn('mod reader_tls;', member)
            self.assertIn('fn verified_member_delivery_and_expiry()', member)

    def test_incremental_responses_require_exact_termination(self):
        from reader_tls import receive
        for parts in ([b'201 ready\r', b'\n'], [b'215 groups\r\nx\r\n.', b'\r\n'],
                      [b'220 ', b'1 article\r\n..Dot\r\n.\r\n']):
            stream = Mock()
            stream.recv.side_effect = parts
            self.assertEqual(receive(stream), b''.join(parts))
        for bad in (b'220 ', b'220 article\r\n', b'220 a\r\n.\r\nextra\r\n',
                    b'220 a\r\n.\r\n.\r\n', b'221 x\r\n' + b'x' * 32768,
                    b'481 denied\r\n201 hi\r\n', b'not a response\r\n'):
            stream = Mock()
            stream.recv.side_effect = [bad, b'']
            with self.assertRaises(AssertionError):
                receive(stream)

    def test_only_aborted_status_prefix_is_expected_on_expiry(self):
        from reader_tls import receive
        stream = Mock()
        stream.recv.side_effect = [b'22', b'0 ', ssl.SSLEOFError()]
        self.assertIsNone(receive(stream, expired=True))
        for parts in ([b'220 ', b''], [b'220 x', ssl.SSLEOFError()],
                      [b'220 ', TimeoutError()], [b'220 x\r\n.\r\n']):
            stream.recv.side_effect = parts
            with self.assertRaises((AssertionError, TimeoutError)):
                receive(stream, expired=True)

    def test_evidence_requires_matching_counts_and_current_state(self):
        from reader_tls import verify
        from reader import DRAIN, STALL
        from test_idle import evidence
        for mode in (DRAIN, STALL):
            silent = mode == STALL
            rows = evidence(silent).splitlines()
            accepted = 4 if silent else 619
            proof = f'reader599={accepted} 619 52'.encode()
            report = b'\n'.join(rows[:-2] + [proof, rows[-1]])
            verify(mode, report, accepted)
            for bad in (report.replace(proof, b''), report + b'\n' + proof,
                        report.replace(b' 52', b' 0'), report.replace(b'receiver', b'publisher'),
                        report.replace(b'cursor=unchanged', b'')):
                with self.assertRaises(AssertionError):
                    verify(mode, bad, accepted)
            with self.assertRaises(AssertionError):
                verify(mode, report, accepted + 1)
