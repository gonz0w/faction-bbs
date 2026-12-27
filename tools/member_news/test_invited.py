"""Offline contract for the #577 reader and model staging."""
from pathlib import Path
import tempfile
import unittest

from build_invited import stage
from reader import validate


class Invited(unittest.TestCase):
    def test_stage_private_model_without_editing_inputs(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory).resolve()
            with self.assertRaises(AssertionError):
                stage(root)
            (root / 'OWNED').write_bytes(b'577\n')
            with self.assertRaises(AssertionError):
                stage(root)
            (root / 'OWNED').write_bytes(b'579\n')
            src = stage(root)
            self.assertIn('mod invited;', (src / 'single.rs').read_text())
            self.assertIn('mod adapter;', (src / 'lib.rs').read_text())
            self.assertEqual((src / 'adapter.rs').read_bytes(),
                             Path(__file__).with_name('adapter.rs').read_bytes())
            with self.assertRaises(FileExistsError):
                stage(root)

    def test_trust_notice_and_origin_must_accompany_exact_text(self):
        author = b'anonymous@blackout.invalid'
        notice = b'Either operator can read this. Blackout may misstate authorship or consent.\nSession only. Shared text can disappear. Anyone can keep a copy.'
        screen = b'Invited577Subject ' + author + b' ' + notice + b' First577Line .Dot577Line Last577Line'
        trace = [('AUTHINFO PASS', 281), ('POST', 440), ('GROUP', 211), ('HEAD', 221), ('ARTICLE', 220)]
        validate('invited', screen, trace, author)
        for part in (*notice.split(b'\n'), author, b'Invited577Subject', b'.Dot577Line'):
            with self.assertRaises(AssertionError):
                validate('invited', screen.replace(part, b''), trace, author)
        for private in (b'X555 PULL', b'First570Line', b'Hidden570Body', b'author-xyz@authors.faction.invalid'):
            with self.assertRaises(AssertionError):
                validate('invited', screen + private, trace, author)

    def test_denials_withhold_text_even_after_visible_headers(self):
        for mode, trace, screen in [
            ('invited-pending', [('AUTHINFO PASS', 481)], b''),
            ('invited-hidden', [('AUTHINFO PASS', 281), ('LIST', 502)], b''),
            ('invited-expired', [('HEAD', 221), ('ARTICLE', 502)], b'Invited577Subject'),
            ('invited-revoked', [('HEAD', 221), ('ARTICLE', 502)], b'Invited577Subject'),
        ]:
            validate(mode, screen, trace, b'')
            for text, commands in [(screen + b'First577Line', trace), (screen, trace[:-1])]:
                with self.assertRaises(AssertionError):
                    validate(mode, text, commands, b'')

    def test_only_expected_test_harness_prefix_precedes_frame(self):
        import os
        from types import SimpleNamespace
        from reader import response
        for banner in (b'\nrunning 1 test\n', b'\nrunning 2 tests\n'):
            r, w = os.pipe()
            with os.fdopen(r, 'rb') as source, os.fdopen(w, 'wb', buffering=0) as sink:
                sink.write(banner + b'8\n201 ok\r\n')
                proc = SimpleNamespace(stdout=source)
                if b'1 test' in banner:
                    self.assertEqual(response(proc, harness=True), b'201 ok\r\n')
                else:
                    with self.assertRaises(AssertionError):
                        response(proc, harness=True)

    def test_invited_run_keeps_regressions_and_discovery(self):
        from verified_reader import cases
        baseline = cases('575')
        matrix = cases('579')
        self.assertEqual(len(baseline), 12)
        self.assertEqual(matrix[:12], baseline)
        self.assertEqual(matrix[12:], [(name, True) for name in
                         ('invited', 'invited-pending', 'invited-hidden',
                          'invited-expired', 'invited-revoked')])
