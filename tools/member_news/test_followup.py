"""Offline tests for the rejecting slrn followup trial."""
from pathlib import Path
import tempfile
import unittest

from build_invited import stage
from reader import NOTICE


class FollowupTests(unittest.TestCase):
    def test_dedicated_staging(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder).resolve()
            (root / 'OWNED').write_bytes(b'599\n')
            with self.assertRaises(AssertionError):
                stage(root, live=True, followup=True)
            (root / 'OWNED').write_bytes(b'601\n')
            with self.assertRaises(AssertionError):
                stage(root, followup=True)
            src = stage(root, live=True, followup=True)
            self.assertTrue((src / 'followup.rs').is_file())
            self.assertIn('mod followup;', (src / 'reader_tls.rs').read_text())

    def test_real_draft_requires_reference_group_and_quoted_source(self):
        from followup import check_draft
        marker = b'Transfer581-1234567890abcdef'
        draft = (b'Newsgroups: faction.local.r1\nSubject: Re: Invited577Subject\n'
                 b'References: <receipt577@member.faction.invalid>\n\n'
                 + b'\n'.join(b'> ' + line for line in (*NOTICE, marker, b'First577Line')))
        check_draft(draft, marker)
        for key in (b'faction.local.r1', b'Re: Invited577Subject', b'receipt577', marker,
                    b'First577Line', *NOTICE):
            with self.assertRaises(AssertionError):
                check_draft(draft.replace(key, b'unknown'), marker)

    def test_probe_cannot_substitute_for_deliberate_followup(self):
        from followup import check_events
        events = [('AUTHINFO PASS', 281), ('POST', 340), ('OTHER', 441), ('LIST ACTIVE', 215),
                  ('GROUP', 211), ('HEAD', 221), ('ARTICLE', 220), ('POST', 340), ('submission', 441)]
        check_events(events)
        for bad in (events[:-2], events + events[-2:], events[:-1] + [('submission', 240)],
                    events[3:], events[:1] + events[3:] + events[1:3]):
            with self.assertRaises(AssertionError):
                check_events(bad)

    def test_cancel_requires_rejection_and_repost_menu(self):
        from followup import cancellation_ready
        rejection = b'Article rejected: 441 rejected by private trial'
        prompt = b'Select one: Repost, Edit, Cancel'
        self.assertFalse(cancellation_ready(prompt))
        self.assertFalse(cancellation_ready(rejection))
        self.assertFalse(cancellation_ready(prompt + rejection))
        self.assertTrue(cancellation_ready(rejection + b'\x1b[0m' +
                                           b'Select one: \x1b[7mR\x1b[0mepost, Edit, Cancel'))
        # xterm in slrn's -C- mode resets the character set after each bold key.
        self.assertTrue(cancellation_ready(
            rejection + b'\rSelect one: \x1b[1mR\x1b(B\x1b[mepost, '
            b'\x1b[1mE\x1b(B\x1b[mdit, \x1b[1mC\x1b(B\x1b[mancel'))
