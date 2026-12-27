"""Bounded member-device TLS connector for the isolated #573 reader trial."""
from concurrent.futures import ThreadPoolExecutor
from contextlib import contextmanager, ExitStack
import errno
import select
import socket
import ssl

from news_tls import client_context, server_context
from reader import require


def exact(stream, size):
    result = bytearray()
    while len(result) < size:
        part = stream.recv(size - len(result))
        require(bool(part), 'truncated TLS response')
        result.extend(part)
    return bytes(result)


class Transport:
    """Pass the fixture's reader traffic through the established TLS session."""
    def __init__(self, peer, client, server):
        self.peer, self.client, self.server = peer, client, server
        self.client_bytes = self.server_bytes = 0
        self.tls_version = client.version()

    def fileno(self):
        return self.peer.fileno()

    def settimeout(self, timeout):
        for side in (self.peer, self.client, self.server):
            side.settimeout(timeout)

    def recv(self, size):
        require(0 < size <= 32768, 'TLS read limit')
        data = self.peer.recv(size)
        if not data:
            return data
        self.client.sendall(data)
        decoded = exact(self.server, len(data))
        require(decoded == data, 'TLS command mismatch')
        self.client_bytes += len(decoded)
        return decoded

    def sendall(self, data):
        require(len(data) <= 32768, 'TLS frame limit')
        self.server.sendall(data)
        decoded = exact(self.client, len(data))
        require(decoded == data, 'TLS response mismatch')
        self.peer.sendall(decoded)
        self.server_bytes += len(decoded)


@contextmanager
def pair(ca, identity):
    """Open one verified loopback TLS connection and prove listener teardown."""
    client_config, server_config = client_context(ca), server_context(identity)
    address = None
    try:
        with ExitStack() as owned:
            listener = owned.enter_context(socket.socket())
            listener.settimeout(2)
            listener.bind(('127.0.0.1', 0))
            listener.listen(1)
            address = listener.getsockname()

            def accept():
                raw, _ = listener.accept()
                raw.settimeout(2)
                try:
                    return server_config.wrap_socket(raw, server_side=True)
                except BaseException:
                    raw.close()
                    raise

            with ThreadPoolExecutor(max_workers=1) as worker:
                accepted = worker.submit(accept)
                raw = owned.enter_context(socket.socket())
                raw.settimeout(2)
                raw.connect(address)
                try:
                    client = owned.enter_context(client_config.wrap_socket(
                        raw, server_hostname='127.0.0.1'))
                except ssl.SSLCertVerificationError:
                    # The server must observe a TLS failure without application data.
                    try:
                        denied = owned.enter_context(accepted.result(timeout=3))
                        denied.recv(1)
                    except ssl.SSLError:
                        pass
                    else:
                        raise AssertionError('server did not observe TLS rejection')
                    raise
                server = owned.enter_context(accepted.result(timeout=3))
            listener.close()
            yield client, server
    finally:
        if address is not None:
            with socket.socket() as check:
                check.settimeout(1)
                require(check.connect_ex(address) == errno.ECONNREFUSED,
                        'TLS listener still reachable')


@contextmanager
def tunnel(peer, ca, identity):
    """Withhold all NNTP traffic until the intended TLS server is verified."""
    def waiting():
        require(not select.select([peer], [], [], 0)[0],
                'reader sent data before TLS verification')
    waiting()
    with pair(ca, identity) as (client, server):
        waiting()
        yield Transport(peer, client, server)
