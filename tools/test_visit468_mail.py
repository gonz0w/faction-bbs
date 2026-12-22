import unittest

from visit468_mail import configuration, require_absent, require_exchange


class MailTests(unittest.TestCase):
    def test_configuration_is_closed_loopback_and_separate(self):
        a = configuration('a')
        b = configuration('b')
        self.assertIn('127.0.0.1', a)
        self.assertIn('/home/maila/visit468/data', a)
        self.assertIn('/home/mailb/visit468/data', b)
        self.assertNotIn('10.0.2.15', a+b)
        with self.assertRaises(ValueError):
            configuration('external')

    def test_private_scan_requires_evidence_and_finds_exact_canary(self):
        for captures in ([], [b''], [b'private body']):
            with self.assertRaises(ValueError):
                require_absent(captures, [b'private body'])
        require_absent([b'park-back'], [b'private body'])
        with self.assertRaises(ValueError):
            require_absent([b'ok'], [])

    def test_exact_message_once_requires_received_direction(self):
        row = dict(subject='subject', body='body', direction='received')
        require_exchange({'history':[row]}, 'subject', 'body')
        for rows in ([], [dict(row, direction='sent')], [row, row]):
            with self.assertRaises(ValueError):
                require_exchange({'history': rows}, 'subject', 'body')
