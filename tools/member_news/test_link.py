"""Offline checks of #581 transfer binding, peer denial and private staging."""
from pathlib import Path
import tempfile
import unittest

from build_invited import stage
from reader import NOTICE, ORIGIN, validate
from verified_reader import cases


class LinkTests(unittest.TestCase):
    def test_peer_trial_keeps_every_reader_regression(self):
        self.assertEqual(cases('581'), cases('579') + [
            ('invited-live' + suffix, True) for suffix in
            ('', '-pending', '-hidden', '-revoked', '-lost', '-untrusted')])

    def test_explicit_private_staging(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp).resolve()
            (root / 'OWNED').write_bytes(b'579\n')
            with self.assertRaises(AssertionError):
                stage(root, live=True)
            (root / 'OWNED').write_bytes(b'581\n')
            src = stage(root, live=True)
            self.assertIn('mod native;', (src / 'single.rs').read_text())
            self.assertIn('mod link;', (src / 'single_tls.rs').read_text())

    def test_exact_transfer_required_on_screen(self):
        marker = b'Transfer581-1234567890abcdef'
        screen = b' '.join([ORIGIN, b'Invited577Subject', *NOTICE, marker,
                            b'First577Line .Dot577Line Last577Line'])
        trace = [('AUTHINFO PASS', 281), ('POST', 440), ('GROUP', 211), ('HEAD', 221), ('ARTICLE', 220)]
        validate('invited-live', screen, trace, ORIGIN, marker)
        for invalid in (screen.replace(marker, b''), screen.replace(marker, marker[:-1] + b'0'),
                        screen + b'X555 PULL', screen + b'-----BEGIN PRIVATE KEY-----'):
            with self.assertRaises(AssertionError):
                validate('invited-live', invalid, trace, ORIGIN, marker)

    def test_lost_link_denies_new_content_after_header(self):
        marker = b'Transfer581-1234567890abcdef'
        trace = [('HEAD', 221), ('ARTICLE', 502)]
        screen = b'Invited577Subject'
        validate('invited-live-lost', screen, trace, ORIGIN, marker)
        for bad, events in [(screen + marker, trace), (screen, trace[:-1]),
                            (screen, [('HEAD', 221), ('ARTICLE', 220)])]:
            with self.assertRaises(AssertionError):
                validate('invited-live-lost', bad, events, ORIGIN, marker)

    def test_no_offline_fallback_or_unconfirmed_loss(self):
        from verified_reader import check_report
        ordinary = b'cursor=unchanged'
        live = b'peer581=verified\n' + ordinary
        check_report('invited-live', live)
        check_report('invited-live-lost', live + b'\npeer581=lost')
        check_report('invited-live-untrusted', b'peer581=rejected')
        for mode, report in [('invited-live', ordinary), ('invited-live-lost', live),
                             ('invited-live-untrusted', live + b'\npeer581=rejected')]:
            with self.assertRaises(AssertionError):
                check_report(mode, report)
