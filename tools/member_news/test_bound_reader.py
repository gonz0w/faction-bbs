"""Offline checks for observed opaque references in the #605 reader trial."""
from pathlib import Path
import tempfile
import subprocess
import unittest

from reader import NOTICE


ALIAS = b'<0123456789abcdef0123456789abcdef@member.faction.invalid>'
OTHER = b'<fedcba9876543210fedcba9876543210@member.faction.invalid>'


def response(code, alias=ALIAS):
    return (str(code).encode() + b' 1 ' + alias + b'\r\nMessage-ID: ' + alias
            + b'\r\nSubject: Invited577Subject\r\n\r\nFirst577Line\r\n.\r\n')


class BoundReaderTests(unittest.TestCase):
    def test_status_and_header_must_have_the_same_opaque_alias(self):
        from reader_tls import observed_alias
        self.assertEqual(observed_alias(response(221)), ALIAS)
        self.assertEqual(observed_alias(response(220), ALIAS), ALIAS)
        invalid = (response(220).replace(b'Message-ID: ' + ALIAS, b'Message-ID: ' + OTHER),
                   response(220, OTHER), response(222),
                   response(220).replace(ALIAS, b'<receipt577@member.faction.invalid>'),
                   response(220).replace(b'Message-ID: ', b'Message-ID: ' + ALIAS + b'\r\nMessage-ID: '))
        for data in invalid:
            with self.assertRaises(AssertionError):
                observed_alias(data, ALIAS)

    def test_quote_checks_still_require_the_observed_reference(self):
        from followup import check_draft
        marker = b'Transfer581-1234567890abcdef'
        draft = (b'Newsgroups: faction.local.r1\nSubject: Re: Invited577Subject\n'
                 b'References: ' + ALIAS + b'\n\n'
                 + b'\n'.join(b'> ' + line for line in (*NOTICE, marker, b'First577Line')))
        check_draft(draft, marker, reference=ALIAS)
        for extra in (b'references: ' + OTHER, b' ' + OTHER):
            with self.assertRaises(AssertionError):
                check_draft(draft.replace(ALIAS, ALIAS + b'\n' + extra), marker, reference=ALIAS)
        with self.assertRaises(AssertionError):
            check_draft(draft, marker, reference=OTHER)
        with self.assertRaises(AssertionError):
            check_draft(draft.replace(NOTICE[0], b'missing'), marker, reference=ALIAS)

    def test_stale_editor_input_and_actual_submission_are_checked(self):
        from followup import stale_reference, check_submission
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            stale_reference(root, OTHER)
            self.assertEqual((root / 'stale605').read_bytes(), OTHER + b'\n')
            with self.assertRaises(AssertionError):
                stale_reference(root, b'<bad>\ncommand')
        data = b'Newsgroups: faction.local.r1\r\nReferences: ' + OTHER + b'\r\n\r\nSynthetic601Reply\r\n.\r\n'
        check_submission(data, b'marker', OTHER)
        for bad in (data.replace(OTHER, ALIAS), data.replace(b'faction.local.r1', b'faction.local.r2'),
                    data.replace(b'References: ', b'References: ' + OTHER + b'\r\nReferences: ')):
            with self.assertRaises(AssertionError):
                check_submission(bad, b'marker', OTHER)

    def test_controlled_editor_preserves_original_draft_before_reference_injection(self):
        from followup import prepare, stale_reference
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / 'config').write_text('')
            draft = b'Subject: Re: Invited577Subject\nReferences: ' + ALIAS + b'\n\n> original\n'
            (root / 'article').write_bytes(draft)
            prepare(root)
            stale_reference(root, OTHER)
            subprocess.run(['/bin/sh', './edit601', 'article'], cwd=root, check=True, timeout=2)
            self.assertEqual((root / 'draft601').read_bytes(), draft)
            self.assertEqual((root / 'article').read_bytes(),
                             draft.split(b'\n\n')[0].replace(ALIAS, OTHER) +
                             b'\n\nSynthetic601Reply\n')
