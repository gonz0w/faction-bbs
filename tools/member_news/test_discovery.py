"""Offline checks for fresh profile discovery (#575)."""
import tempfile
import unittest
from pathlib import Path

from reader import observe_discovery, validate
from verified_reader import profile


class Discovery(unittest.TestCase):
    def test_create_does_not_seed_the_group(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            self.assertEqual(profile(root, 'approved', True), ['--create'])
            self.assertFalse((root / 'groups').exists())
            self.assertEqual(profile(root, 'approved', False), [])
            self.assertEqual((root / 'groups').read_bytes(), b'faction.local.r1:\n')
            with self.assertRaises(AssertionError):
                profile(root, 'approved', True)

    def test_require_real_listing_before_selection(self):
        data = b'215 active groups\r\nfaction.local.r1 1 1 n\r\n.\r\n'
        self.assertTrue(observe_discovery(b'LIST ACTIVE', data, False))
        self.assertTrue(observe_discovery(b"LIST\r", data, False))
        self.assertFalse(observe_discovery(b'LIST OVERVIEW.FMT', b'215 overview\r\n.\r\n', False))
        with self.assertRaises(AssertionError):
            observe_discovery(b'GROUP faction.local.r1', b'211 group\r\n', False)
        for line in (b'', b'faction.local.r2 1 1 n\r\n', b'faction.local.r1 1 1 n\r\nextra\r\n'):
            with self.assertRaises(AssertionError):
                observe_discovery(b'LIST', b'215 active groups\r\n' + line + b'.\r\n', False)
        with self.assertRaises(AssertionError):
            observe_discovery(b'LIST NEWSGROUPS', b'215 descriptions\r\nfaction.local.r2 hidden\r\n.\r\n', True)

    def test_revocation_precedes_selection(self):
        trace = [('AUTHINFO PASS', 281), ('LIST ACTIVE', 215), ('LIST SUBSCRIPTIONS', 502)]
        validate('after-list', b'', trace, b'')
        for bad in (trace[1:], trace[:-1], [trace[0], ('LIST', 215), trace[-1]],
                    trace[:-1] + [('GROUP', 211), trace[-1]]):
            with self.assertRaises(AssertionError):
                validate('after-list', b'', bad, b'')
