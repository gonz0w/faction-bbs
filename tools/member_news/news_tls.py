"""Disposable endpoint identities for the #573 private member reader trial."""
import ssl
import subprocess


def certificate_set(root):
    """Create two isolated test issuers and three endpoints in an owned tempdir."""
    def openssl(*args):
        subprocess.run(['openssl', *args], cwd=root, check=True, timeout=10,
                       stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)

    def request(name, *extra):
        openssl('req', '-new', '-newkey', 'rsa:2048', '-nodes', '-subj', f'/CN={name}.invalid',
                '-keyout', name + '.key', *extra)

    for issuer in ('local', 'other'):
        request(issuer, '-x509', '-days', '1', '-out', issuer + '.crt',
                '-addext', 'basicConstraints=critical,CA:TRUE',
                '-addext', 'keyUsage=critical,keyCertSign,cRLSign')

    endpoints = {}
    for name in ('trusted', 'wrong-name', 'untrusted'):
        issuer = 'other' if name == 'untrusted' else 'local'
        san = 'DNS:wrong.invalid' if name == 'wrong-name' else 'IP:127.0.0.1'
        request(name, '-out', name + '.csr')
        (root / 'extensions').write_text(
            'basicConstraints=critical,CA:FALSE\nextendedKeyUsage=serverAuth\n'
            f'subjectAltName={san}\n')
        openssl('x509', '-req', '-in', name + '.csr', '-CA', issuer + '.crt',
                '-CAkey', issuer + '.key', '-CAcreateserial', '-days', '1',
                '-extfile', 'extensions', '-out', name + '.crt')
        endpoints[name] = (root / (name + '.crt'), root / (name + '.key'))
    return root / 'local.crt', endpoints


def client_context(ca):
    context = ssl.SSLContext(ssl.PROTOCOL_TLS_CLIENT)
    context.minimum_version = ssl.TLSVersion.TLSv1_2
    context.load_verify_locations(cafile=ca)
    return context


def server_context(identity):
    context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    context.minimum_version = ssl.TLSVersion.TLSv1_2
    context.load_cert_chain(*identity)
    return context
