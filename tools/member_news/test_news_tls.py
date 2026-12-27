"""Exercise the #573 certificate matrix without a listener or reader."""
import ssl
import tempfile
import unittest
from pathlib import Path

from news_tls import certificate_set, client_context, server_context


def handshake(client, server):
    incoming, outgoing = ssl.MemoryBIO(), ssl.MemoryBIO()
    received, sent = ssl.MemoryBIO(), ssl.MemoryBIO()
    reader = client.wrap_bio(incoming, outgoing, server_hostname='127.0.0.1')
    board = server.wrap_bio(received, sent, server_side=True)
    for _ in range(12):
        for side, output, other in ((reader, outgoing, received), (board, sent, incoming)):
            try:
                side.do_handshake()
            except ssl.SSLWantReadError:
                pass
            if output.pending:
                other.write(output.read())
        if reader.version() and board.version():
            return reader, board
    raise AssertionError('incomplete TLS handshake')


class MemberTransport(unittest.TestCase):
    def test_isolated_trust_and_address(self):
        with tempfile.TemporaryDirectory(prefix='news573-') as directory:
            ca, endpoints = certificate_set(Path(directory))
            client = client_context(ca)
            self.assertTrue(client.check_hostname)
            self.assertEqual(client.verify_mode, ssl.CERT_REQUIRED)
            self.assertEqual(len(client.get_ca_certs()), 1)
            reader, board = handshake(client, server_context(endpoints['trusted']))
            self.assertEqual(reader.version(), board.version())
            self.assertIn(reader.version(), ('TLSv1.2', 'TLSv1.3'))
            for case in ('wrong-name', 'untrusted'):
                with self.subTest(case=case), self.assertRaises(ssl.SSLCertVerificationError) as error:
                    handshake(client, server_context(endpoints[case]))
                self.assertEqual(error.exception.verify_code, 64 if case == 'wrong-name' else 20)
        self.assertFalse(Path(directory).exists())
