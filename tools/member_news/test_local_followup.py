"""Offline checks for the #607 local followup driver."""
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import Mock, patch

from followup import check_events


def events(code=240):
    return [('AUTHINFO PASS', 281), ('POST', 340), ('OTHER', 441),
            ('LIST ACTIVE', 215), ('GROUP', 211), ('HEAD', 221), ('ARTICLE', 220),
            ('POST', 340), ('submission', code)]


class LocalFollowupTests(unittest.TestCase):
    def test_only_deliberate_submission_can_succeed(self):
        check_events(events(), accepted=True)
        for bad in (events(441), events()[:-1], events() + events()[-2:],
                    [('AUTHINFO PASS', 281), ('POST', 340), ('OTHER', 240)] + events()[3:]):
            with self.assertRaises(AssertionError):
                check_events(bad, accepted=True)
        with self.assertRaises(AssertionError):
            check_events(events())

    def test_exact_local_result_is_forwarded_and_recorded(self):
        from followup import forward_result
        peer = Mock()
        trace = events()[:-1]
        receive = Mock(return_value=b'240 saved locally only\r\n')
        forward_result(peer, object(), trace, receive, accepted=True)
        peer.sendall.assert_called_once_with(b'240 saved locally only\r\n')
        self.assertEqual(trace, events())
        for response in (b'441 rejected by private trial\r\n', b'240 shared\r\n',
                         b'240 saved locally only\r\nextra'):
            peer.reset_mock()
            receive.return_value = response
            with self.assertRaises(AssertionError):
                forward_result(peer, object(), events()[:-1], receive, accepted=True)
            peer.sendall.assert_not_called()

    def test_board_proof_distinguishes_local_write_from_rejecting_control(self):
        from reader_tls import followup_report
        prefix = b'peer581=verified\nintact posts=3 cursor=unchanged value=1\nfollowup601=empty rejected\n'
        followup_report(prefix + b'followup607=current accepted zero-exports\n', 'current', True)
        for case in ('stale', 'revoked'):
            denied = prefix + b'followup607=' + case.encode() + b' rejected zero-exports\n'
            followup_report(denied.replace(b'posts=3', b'posts=2'), case, True)
            with self.assertRaises(AssertionError):
                followup_report(denied, case, True)
        with self.assertRaises(AssertionError):
            followup_report(prefix.replace(b'posts=3', b'posts=2') +
                            b'followup607=current accepted zero-exports\n', 'current', True)
        for bad in (prefix + b'followup607=current rejected zero-exports\n',
                    prefix + b'followup605=current rejected zero-exports\n',
                    prefix + b'followup607=current accepted exports=1\n'):
            with self.assertRaises(AssertionError):
                followup_report(bad, 'current', True)

    def test_local_flag_requires_607_and_runs_three_local_cases(self):
        import reader_tls
        with tempfile.TemporaryDirectory() as directory:
            target = Path(directory).resolve()
            (target / 'adapter').mkdir()
            (target / 'adapter/member-news').touch()
            reader = target / 'reader'
            reader.touch()
            argv = ['reader_tls.py', '--target', str(target), '--reader', str(reader), '--local-followup']
            with patch.object(sys, 'argv', argv), patch.object(sys, 'path', sys.path.copy()), \
                    patch('reader_tls.os.umask'), patch('builtins.print'), \
                    patch('reader_tls.certificate_set', return_value=(target / 'ca', None)), \
                    patch('reader_tls.run_case', side_effect=[b'one', b'two', b'three']) as run, \
                    patch.dict(sys.modules, {'check_invited_news': Mock()}):
                (target / 'OWNED').write_bytes(b'605\n')
                with self.assertRaises(AssertionError):
                    reader_tls.main()
                run.assert_not_called()
                (target / 'OWNED').write_bytes(b'607\n')
                reader_tls.main()
                self.assertEqual([call.args[-2] for call in run.call_args_list], ['current', 'stale', 'revoked'])
                self.assertTrue(all(call.kwargs == {'local': True} for call in run.call_args_list))

    def test_reader_confirmation_requires_completed_post(self):
        from followup import posting_complete
        for screen in (b'Posting ...', b'240 saved locally only', b'Article rejected: 441'):
            self.assertFalse(posting_complete(screen))
        self.assertTrue(posting_complete(b'\x1b[40;1HPosting...done.\x1b[K'))
        self.assertTrue(posting_complete(b'Posting...\x1b[1mdone.\x1b[0m'))
        status = b'Posting ...\x1b[40;8H...done.'
        self.assertTrue(posting_complete(status))
        self.assertFalse(posting_complete(status.replace(b'40;8H', b'40;9H')))
        self.assertFalse(posting_complete(b'\x1b[40;8H...done.'))
        prompt = (b'Post the message? Yes, No, Edit, poStpone'
                  b'\x1b[40;5Hing ...\x1b[K\x1b[40;8H...done.')
        self.assertTrue(posting_complete(prompt))
        self.assertFalse(posting_complete(prompt.replace(b'40;5H', b'40;4H')))
        self.assertFalse(posting_complete(prompt.replace(b'Post the message?', b'No')))
        self.assertFalse(posting_complete(prompt.replace(b'40;8H', b'40;9H')))
