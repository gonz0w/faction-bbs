"""Offline checks for the negative reader cases."""
import ssl
import unittest
from unittest.mock import Mock

from verified_reader import check_denial


class Denial(unittest.TestCase):
    def test_only_expected_certificate_error_and_silent_eof_pass(self):
        error = ssl.SSLCertVerificationError()
        error.verify_code = 64
        peer = Mock()
        peer.recv.return_value = b''
        check_denial(peer, 'wrong-name', error)
        for case in ('trusted', 'untrusted'):
            with self.assertRaises(AssertionError):
                check_denial(peer, case, error)
        peer.recv.return_value = b'A'
        with self.assertRaises(AssertionError):
            check_denial(peer, 'wrong-name', error)
