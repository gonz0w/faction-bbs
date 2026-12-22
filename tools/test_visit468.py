import unittest

from test_probe_menu_mail import dump
from visit468 import verify_visit, check_phase

class Visit(unittest.TestCase):
    def test_same_tty_required_and_private_bytes_absent(self):
        park = b'@MAIL1 park ' + b'a'*32 + b'\r'
        back = b'@MAIL1 back ' + b'b'*32 + b'\r'
        trace = dump(park) + dump(back) + dump(b'Menu', direction='wrote')
        private = [b'local-private']
        self.assertGreater(verify_visit(trace, private, [b'db'], [b'log'])['records'], 0)
        for bad in [dump(park), dump(back)+dump(park), dump(park)+dump(back, fd=9),
                    trace+dump(b'local-')+dump(b'private'), trace+dump(b'local-private',direction='wrote')]:
            with self.assertRaises((ValueError,AssertionError)):
                verify_visit(bad, private, [b'db'], [b'log'])
        for files, logs in [([], [b'log']), ([b'db'], []), ([b'local-private'],[b'log']),
                            ([b'db'],[b'local-private'])]:
            with self.assertRaises(ValueError):
                verify_visit(trace,private,files,logs)

    def test_only_in_order_requests_allowed(self):
        self.assertEqual(check_phase('linked','outage'),'offline')
        self.assertEqual(check_phase('offline','revoke'),'revoked')
        for phase, command in [('linked','revoke'), ('offline','outage'),('revoked','revoke'),('linked','shell')]:
            with self.assertRaises(ValueError):
                check_phase(phase,command)

    def test_actual_fixture_key_and_explicit_revocation_are_required(self):
        import base64
        from visit468 import audit, key_markers
        key = bytes(range(128))
        armored = b'-----BEGIN OPENSSH PRIVATE KEY-----\n'+base64.b64encode(key)+b'\n-----END OPENSSH PRIVATE KEY-----\n'
        markers = key_markers(armored)
        valid = dump(b'@MAIL1 park '+b'a'*32+b'\r@MAIL1 back '+b'b'*32+b'\r')
        denial = dump(b'Welcome, visitor468.\r\nAction failed: action denied',direction='wrote')
        audit(valid+denial, markers, [b'database'], [b'service log'])
        for leak in (key, key.hex().encode(), base64.b64encode(key)):
            with self.assertRaises(ValueError):
                audit(valid+denial+dump(leak),markers,[b'database'],[b'log'])
        with self.assertRaises(ValueError):
            audit(valid, markers, [b'database'], [b'log'])
        with self.assertRaises(ValueError):
            key_markers(b'not a key')
