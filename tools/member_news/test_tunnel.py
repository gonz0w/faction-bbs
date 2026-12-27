"""Offline transport ordering and byte-forwarding checks for #573."""
import ssl
import unittest
from contextlib import contextmanager
from unittest.mock import Mock, patch

from tunnel import Transport, tunnel


class TunnelTests(unittest.TestCase):
    def test_both_directions_cross_tls_and_partial_reads(self):
        peer, client, server = Mock(), Mock(), Mock()
        peer.recv.return_value = b'AUTHINFO PASS synthetic\r\n'
        server.recv.side_effect = [b'AUTHINFO ', b'PASS synthetic\r\n']
        client.recv.side_effect = [b'201 ', b'ready\r\n']
        transport = Transport(peer, client, server)
        self.assertEqual(transport.recv(1024), b'AUTHINFO PASS synthetic\r\n')
        client.sendall.assert_called_once_with(b'AUTHINFO PASS synthetic\r\n')
        transport.sendall(b'201 ready\r\n')
        server.sendall.assert_called_once_with(b'201 ready\r\n')
        peer.sendall.assert_called_once_with(b'201 ready\r\n')
        self.assertEqual(transport.client_bytes, 25)
        self.assertEqual(transport.server_bytes, 11)

    def test_truncation_never_reaches_plaintext_reader(self):
        peer, client, server = Mock(), Mock(), Mock()
        client.recv.side_effect = [b'201', b'']
        with self.assertRaisesRegex(AssertionError, 'truncated TLS'):
            Transport(peer, client, server).sendall(b'201 ready\r\n')
        peer.sendall.assert_not_called()

    def test_descriptor_and_timeout_follow_the_reader_socket(self):
        peer, client, server = Mock(), Mock(), Mock()
        peer.fileno.return_value = 19
        transport = Transport(peer, client, server)
        self.assertEqual(transport.fileno(), 19)
        transport.settimeout(2)
        for side in (peer, client, server):
            side.settimeout.assert_called_once_with(2)

    def test_excess_response_and_command_are_rejected(self):
        peer, client, server = Mock(), Mock(), Mock()
        transport = Transport(peer, client, server)
        with self.assertRaisesRegex(AssertionError, 'TLS frame limit'):
            transport.sendall(b'x' * 32769)
        with self.assertRaisesRegex(AssertionError, 'TLS read limit'):
            transport.recv(32769)
        server.sendall.assert_not_called()
        peer.recv.assert_not_called()

    def test_no_plaintext_before_verification(self):
        peer = Mock()
        with patch('tunnel.select.select', return_value=([peer], [], [])), \
                patch('tunnel.pair') as pair:
            with self.assertRaisesRegex(AssertionError, 'reader sent data before TLS'):
                with tunnel(peer, 'ca', 'identity'):
                    self.fail('unverified transport yielded')
        pair.assert_not_called()
        peer.sendall.assert_not_called()

    def test_invalid_identity_never_yields_or_sends_a_greeting(self):
        peer = Mock()
        @contextmanager
        def rejected(*args):
            raise ssl.SSLCertVerificationError(1, 'test certificate refused')
            yield
        with patch('tunnel.select.select', return_value=([], [], [])), \
                patch('tunnel.pair', rejected):
            with self.assertRaises(ssl.SSLCertVerificationError):
                with tunnel(peer, 'ca', 'identity'):
                    self.fail('unverified transport yielded')
        peer.sendall.assert_not_called()
        peer.recv.assert_not_called()

    def test_recheck_waiting_reader_before_yield(self):
        peer, client, server = Mock(), Mock(), Mock()
        closed = []
        @contextmanager
        def connected(*args):
            try:
                yield client, server
            finally:
                closed.append(True)
        with patch('tunnel.select.select', side_effect=[([], [], []), ([peer], [], [])]), \
                patch('tunnel.pair', connected):
            with self.assertRaisesRegex(AssertionError, 'reader sent data before TLS'):
                with tunnel(peer, 'ca', 'identity'):
                    self.fail('early reader data was accepted')
        self.assertEqual(closed, [True])
        peer.sendall.assert_not_called()
