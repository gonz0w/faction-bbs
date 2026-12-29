"""Offline checks for #611's separately consented peer delivery driver."""
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import Mock, patch

from test_reply_consent import ID, PEER, PREVIEW, WIRE


CASES = ('approve', 'cancel', 'mismatch', 'revoked', 'withdrawn', 'hidden')


def expected(case):
    if case == 'approve':
        return b'250 delivered to invited peer\r\n'
    if case in ('withdrawn', 'hidden'):
        return b'450 transfer stopped\r\n'
    return b'450 local only\r\n'


def proof(case):
    if case == 'approve':
        return b'delivered exports=1 visible=1'
    if case in ('withdrawn', 'hidden'):
        return b'stopped reserved=1 visible=0'
    return b'denied exports=0 visible=0'


class ReplyDeliveryTests(unittest.TestCase):
    def test_each_delivery_case_requires_its_exact_result_after_author_choice(self):
        from reply_consent import exchange
        for case in CASES:
            tls = Mock()
            with patch('builtins.print') as output:
                alias = exchange(tls, Mock(side_effect=[PREVIEW, expected(case)]), case, deliver=True)
            self.assertEqual(alias, b'<' + ID + b'@origin.invalid>')
            self.assertEqual(tls.sendall.call_args_list[0].args, (b'XPREVIEW\r\n',))
            answer = tls.sendall.call_args_list[1].args[0]
            if case == 'cancel':
                self.assertEqual(answer, b'CANCEL\r\n')
            else:
                self.assertTrue(answer.startswith(b'SHARE <' + ID + b'@origin.invalid> 3 1 '))
                self.assertEqual(answer.endswith(PEER + b'\r\n'), case != 'mismatch')
            self.assertFalse(any(PREVIEW in call.args or WIRE in call.args for call in output.call_args_list))
            for bad in (b'250 verified and withdrawn\r\n', expected(case) + b'extra',
                        b'250 delivered to another peer\r\n'):
                with self.assertRaises(AssertionError):
                    exchange(Mock(), Mock(side_effect=[PREVIEW, bad]), case, deliver=True)

    def test_consent_only_exchange_preserves_its_boundary(self):
        from reply_consent import exchange
        for case in ('withdrawn', 'hidden'):
            tls = Mock()
            with self.assertRaises(AssertionError):
                exchange(tls, Mock(), case)
            tls.sendall.assert_not_called()
        with self.assertRaises(AssertionError):
            exchange(Mock(), Mock(side_effect=[PREVIEW, expected('approve')]), 'approve')

    def test_delivery_proof_distinguishes_reserved_and_completed_exports(self):
        from reply_consent import check_report
        for case in CASES:
            row = b'delivery611=' + case.encode() + b' ' + proof(case) + b'\n'
            check_report(row, case, deliver=True)
            for bad in (b'', row + row, row.replace(case.encode(), b'other'),
                        row.replace(b'visible=1', b'visible=0') if case == 'approve' else
                        row.replace(b'visible=0', b'visible=1'),
                        row.replace(b'reserved=1', b'reserved=0') if case in ('withdrawn', 'hidden') else
                        row.replace(b'exports=', b'reserved='),
                        b'consent609=' + case.encode() + b' verified-withdrawn zero-exports\n',
                        row + b'consent609=approve verified-withdrawn zero-exports\n'):
                with self.assertRaises(AssertionError):
                    check_report(bad, case, deliver=True)

    def test_dedicated_flag_requires_611_and_six_current_local_sessions(self):
        import reader_tls
        with tempfile.TemporaryDirectory() as directory:
            target = Path(directory).resolve()
            (target / 'adapter').mkdir()
            (target / 'adapter/member-news').touch()
            reader = target / 'reader'
            reader.touch()
            argv = ['reader_tls.py', '--target', str(target), '--reader', str(reader), '--deliver-reply']
            with patch.object(sys, 'argv', argv), patch.object(sys, 'path', sys.path.copy()), \
                    patch('reader_tls.os.umask'), patch('builtins.print'), \
                    patch('reader_tls.certificate_set', return_value=(target / 'ca', None)), \
                    patch('reader_tls.run_case', side_effect=[(str(i).encode(), str(i).encode()) for i in range(6)]) as run, \
                    patch.dict(sys.modules, {'check_invited_news': Mock()}):
                for marker in (607, 609):
                    (target / 'OWNED').write_text(f'{marker}\n')
                    with self.assertRaises(AssertionError):
                        reader_tls.main()
                    run.assert_not_called()
                (target / 'OWNED').write_bytes(b'611\n')
                reader_tls.main()
                self.assertEqual([call.kwargs for call in run.call_args_list],
                                 [{'local': True, 'consent_case': case, 'deliver': True} for case in CASES])
                self.assertEqual([call.args[-2] for call in run.call_args_list], ['current'] * 6)
