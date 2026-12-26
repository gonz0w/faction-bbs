"""Offline oracles for the isolated slrn run."""
import unittest

from reader import validate, describe


class ReaderTests(unittest.TestCase):
    def test_do_not_log_credentials_or_arbitrary_arguments(self):
        self.assertEqual(describe(b'AUTHINFO PASS PRIVATE\r\n'), 'AUTHINFO PASS')
        self.assertEqual(describe(b'unsupported PRIVATE\r\n'), 'OTHER')

    def test_exact_reader_output_and_delivery(self):
        author = b'author-abc@authors.faction.invalid'
        screen = b'Faction570Subject ' + author + b' First570Line\r\n.Dot570Line\r\nLast570Line'
        trace = [('AUTHINFO PASS', 281), ('POST', 440), ('GROUP', 211), ('ARTICLE', 220)]
        validate('approved', screen, trace, author)
        with self.assertRaises(AssertionError):
            validate('approved', screen, [pair for pair in trace if pair[0] != 'POST'], author)
        for bad in (screen.replace(b'.Dot', b'..Dot'), screen.replace(author, b'other'),
                    screen + b' hidden570', screen.replace(b'Last570Line', b'')):
            with self.assertRaises(AssertionError):
                validate('approved', bad, trace, author)
        with self.assertRaises(AssertionError):
            validate('approved', screen, trace[:-1], author)

    def test_denials_must_be_observed(self):
        for mode, trace in [('pending', [('AUTHINFO PASS', 481)]),
                            ('revoked', [('AUTHINFO PASS', 481)]),
                            ('after-group', [('GROUP', 211), ('XOVER', 502)]),
                            ('other', [('GROUP', 411)])]:
            validate(mode, b'', trace, b'')
            for output, commands in [(b'', []), (b'First570Line', trace),
                                     (b'', trace + [('ARTICLE', 220)])]:
                with self.assertRaises(AssertionError):
                    validate(mode, output, commands, b'')

    def test_cached_header_is_not_a_body(self):
        trace = [('HEAD', 221), ('ARTICLE', 502)]
        validate('after-head', b'Faction570Subject', trace, b'')
        for screen, events in [(b'First570Line', trace), (b'', trace[:1]),
                               (b'Faction570Subject', [('HEAD', 221), ('ARTICLE', 220)])]:
            with self.assertRaises(AssertionError):
                validate('after-head', screen, events, b'')

    def test_hidden_metadata_is_never_visible(self):
        for marker in (b'Hidden570Body', b'Hidden570Room', b'Earlier570Read'):
            with self.assertRaises(AssertionError):
                validate('other', marker, [('GROUP', 411)], b'')

    def test_stalled_or_cut_short_frames_are_bounded(self):
        import os
        from types import SimpleNamespace
        from reader import response
        r, w = os.pipe()
        with os.fdopen(r, 'rb') as source, os.fdopen(w, 'wb', buffering=0) as sink:
            sink.write(b'20\n200 ')
            with self.assertRaisesRegex(AssertionError, 'adapter timeout'):
                response(SimpleNamespace(stdout=source), timeout=0.05)
