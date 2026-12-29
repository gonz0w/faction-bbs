"""Offline checks for the separate #609 author decision."""
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import Mock, patch


ID = b'0123456789abcdef0123456789abcdef'
PEER = b'ab' * 16
WIRE = (b'Date: 29 Dec 2026 20:00:00 +0000\r\nFrom: author-' + ID + b'@origin.invalid\r\n'
        b'Message-ID: <' + ID + b'@origin.invalid>\r\nNewsgroups: faction.invited\r\n'
        b'Path: origin.invalid!not-for-mail\r\nSubject: Re: Invited577Subject\r\n'
        b'MIME-Version: 1.0\r\nContent-Type: text/plain; charset=utf-8\r\n'
        b'Content-Transfer-Encoding: quoted-printable\r\n\r\nSynthetic601Reply=\r\n')
PREVIEW = (b'215 offer\r\nDestination: harbor ' + PEER + b'\r\nRoom: 1\r\nLocal post: 3\r\n'
           b'Both operators can read this article. Recipients can retain copies after withdrawal.\r\n'
           b'Session only. Up to 16 articles of 4096 bytes per direction. Fresh consent after loss.\r\n'
           b'\r\n' + WIRE + b'.\r\n')


class ReplyConsentTests(unittest.TestCase):
    def test_exact_complete_safe_offer_is_required(self):
        from reply_consent import parse_offer
        offer = parse_offer(PREVIEW)
        self.assertEqual(offer.preview, PREVIEW)
        self.assertEqual(offer.wire, WIRE)
        self.assertEqual((offer.post, offer.room, offer.peer), (3, 1, PEER))
        self.assertEqual(offer.message_id, b'<' + ID + b'@origin.invalid>')
        for bad in (PREVIEW[:-3], PREVIEW + b'junk', PREVIEW.replace(PEER, b'cd' * 16),
                    PREVIEW.replace(b'Room: 1', b'Room: 2'),
                    PREVIEW.replace(b'Local post: 3', b'Local post: 0'),
                    PREVIEW.replace(b'Re: Invited577Subject', b'Other'),
                    PREVIEW.replace(b'Synthetic601Reply', b'> imported quote'),
                    PREVIEW.replace(b'Path: ', b'References: <other@invalid>\r\nPath: '),
                    PREVIEW.replace(b'Message-ID: ', b'Message-ID: <other@invalid>\r\nMessage-ID: '),
                    PREVIEW.replace(b'Both operators', b'Only you'),
                    PREVIEW.replace(b'4096', b'9999'),
                    PREVIEW.replace(b'harbor', b'\x1b[2Jharbor'),
                    PREVIEW.replace(b'\r\n', b'\n'), PREVIEW * 25,
                    PREVIEW.replace(b'\r\n\r\n', b'\r\n'),
                    PREVIEW.replace(b'@origin.invalid', b'@other.invalid', 1)):
            with self.assertRaises(AssertionError):
                parse_offer(bad)

    def test_separate_decision_defaults_to_cancel_and_binds_whole_offer(self):
        from reply_consent import decision, parse_offer
        offer = parse_offer(PREVIEW)
        self.assertEqual(decision(offer), b'CANCEL\r\n')
        self.assertEqual(decision(offer, lambda shown: False), b'CANCEL\r\n')
        seen = []
        def approve(shown):
            seen.append(shown)
            return True
        command = decision(offer, approve)
        self.assertEqual(seen, [PREVIEW])
        self.assertEqual(command, b'SHARE <' + ID + b'@origin.invalid> 3 1 ' + PEER + b'\r\n')
        with self.assertRaises(AssertionError):
            decision(offer, lambda shown: b'y')

    def test_private_exchange_requires_exact_result_and_does_not_log_preview(self):
        from reply_consent import exchange
        tls = Mock()
        for case in ('approve', 'cancel', 'mismatch', 'revoked'):
            result = b'250 verified and withdrawn\r\n' if case == 'approve' else b'450 local only\r\n'
            receive = Mock(side_effect=[PREVIEW, result])
            tls.reset_mock()
            with patch('builtins.print') as output:
                identity = exchange(tls, receive, case)
            self.assertEqual(identity, b'<' + ID + b'@origin.invalid>')
            self.assertEqual(tls.sendall.call_args_list[0].args, (b'XPREVIEW\r\n',))
            sent = tls.sendall.call_args_list[1].args[0]
            if case == 'cancel':
                self.assertEqual(sent, b'CANCEL\r\n')
            else:
                self.assertTrue(sent.startswith(b'SHARE <' + ID + b'@origin.invalid> 3 1 '))
                self.assertEqual(sent.endswith(PEER + b'\r\n'), case != 'mismatch')
            self.assertFalse(any(PREVIEW in call.args or WIRE in call.args for call in output.call_args_list))
        with self.assertRaises(AssertionError):
            exchange(tls, Mock(side_effect=[PREVIEW, b'250 shared\r\n']), 'approve')

    def test_report_requires_exact_consent_case_and_zero_exports(self):
        from reply_consent import check_report
        for case in ('approve', 'cancel', 'mismatch', 'revoked'):
            outcome = b'verified-withdrawn' if case == 'approve' else b'denied'
            row = b'consent609=' + case.encode() + b' ' + outcome + b' zero-exports\n'
            check_report(row, case)
            for bad in (b'', row + row, row.replace(b'zero-exports', b'exports=1'),
                        row.replace(case.encode(), b'other')):
                with self.assertRaises(AssertionError):
                    check_report(bad, case)

    def test_dedicated_flag_runs_four_fresh_current_local_sessions(self):
        import reader_tls
        with tempfile.TemporaryDirectory() as folder:
            target = Path(folder).resolve()
            (target / 'adapter').mkdir()
            (target / 'adapter/member-news').touch()
            reader = target / 'reader'
            reader.touch()
            argv = ['reader_tls.py', '--target', str(target), '--reader', str(reader), '--reply-consent']
            with patch.object(sys, 'argv', argv), patch.object(sys, 'path', sys.path.copy()), \
                    patch('reader_tls.os.umask'), patch('builtins.print'), \
                    patch('reader_tls.certificate_set', return_value=(target / 'ca', None)), \
                    patch('reader_tls.run_case', side_effect=[(b'one', b'offer1'), (b'two', b'offer2'), (b'three', b'offer3'), (b'four', b'offer4')]) as run, \
                    patch.dict(sys.modules, {'check_invited_news': Mock()}):
                (target / 'OWNED').write_bytes(b'607\n')
                with self.assertRaises(AssertionError):
                    reader_tls.main()
                run.assert_not_called()
                (target / 'OWNED').write_bytes(b'609\n')
                reader_tls.main()
                self.assertEqual([call.kwargs for call in run.call_args_list],
                                 [{'local': True, 'consent_case': case} for case in
                                  ('approve', 'cancel', 'mismatch', 'revoked')])
                self.assertEqual([call.args[-2] for call in run.call_args_list], ['current'] * 4)
                run.reset_mock(side_effect=True)
                run.side_effect = [(b'one', b'same'), (b'two', b'same')]
                with self.assertRaisesRegex(AssertionError, 'consent offer identity reused'):
                    reader_tls.main()
                self.assertEqual(run.call_count, 2)

    def test_author_sees_the_exact_offer_before_a_separate_choice(self):
        from io import BytesIO
        from reply_consent import ask_author
        for answer in (b'', b'\n', b'y\n', b'POST\r\n', b'SHARE extra\n', b'SHARE\n'):
            screen = BytesIO()
            def read():
                shown = screen.getvalue()
                self.assertIn(PREVIEW[11:-3], shown)
                self.assertIn(b'Decoded reply\nSynthetic601Reply\n', shown)
                self.assertTrue(shown.endswith(b'Type SHARE to approve this reply for this destination. Enter cancels.\n'))
                return answer
            self.assertEqual(ask_author(PREVIEW, screen, read), answer == b'SHARE\n')

    def test_command_cannot_disagree_with_the_displayed_offer(self):
        from dataclasses import replace
        from reply_consent import decision, parse_offer
        offer = parse_offer(PREVIEW)
        for altered in (replace(offer, post=4), replace(offer, room=2),
                        replace(offer, peer=b'cd' * 16), replace(offer, message_id=b'<other>'),
                        replace(offer, wire=WIRE + b'x')):
            with self.assertRaises(AssertionError):
                decision(altered, lambda shown: True)
