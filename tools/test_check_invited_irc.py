"""Offline checks for the opt-in two-server IRC fixture."""
import subprocess
import tempfile
import unittest
from pathlib import Path
from unittest.mock import Mock

import check_invited_irc as irc


class FixtureTests(unittest.TestCase):
    def test_reciprocal_private_config(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            nodes = irc.configure(root, [41001, 41002, 41003, 41004])
            self.assertEqual([n.name for n in nodes], ["owner", "subscriber"])
            for node, peer in (nodes, nodes[::-1]):
                fields = [s.strip() for s in node.config.read_text().splitlines()]
                self.assertEqual([s for s in fields if s.startswith("Listen")], ["Listen = 127.0.0.1"])
                self.assertIn("DNS = no", fields)
                self.assertIn("SSLConnect = yes", fields)
                self.assertIn("SSLVerify = yes", fields)
                self.assertIn(f"CAFile = {root}/{peer.name}.crt", fields)
                self.assertIn(f"Name = {peer.name}.test", fields)
                self.assertIn(f"Ports = {node.port}", fields)
                self.assertIn(f"Ports = {node.tls}", fields)
                self.assertIn(f"Password = {node.password}", fields)
                self.assertNotEqual(node.password, peer.password)
                self.assertNotIn(node.password, repr(node))
                self.assertEqual(node.config.stat().st_mode & 0o777, 0o600)
                self.assertEqual((root / f"{node.name}.pass").stat().st_mode & 0o777, 0o600)
                self.assertEqual((root / f"{node.name}.port").read_text().strip(), str(node.port))
                self.assertNotIn("[Operator]", fields)
                outgoing = [s for s in fields if s.startswith("Host =")]
                self.assertEqual(outgoing, [] if node.name == "owner" else ["Host = 127.0.0.1"])
                if outgoing:
                    self.assertIn(f"Port = {peer.tls}", fields)
                mine = next(s.split(" = ")[1] for s in fields if s.startswith("MyPassword"))
                self.assertIn(f"PeerPassword = {mine}\n", peer.config.read_text())

    def test_invalid_ports_never_write_configuration(self):
        for ports in ([1, 2, 3, 4], [5000]*4, [5100, 5101, 5102, 65536], [5000]):
            with tempfile.TemporaryDirectory() as tmp:
                with self.assertRaises(ValueError):
                    irc.configure(Path(tmp), ports)
                self.assertFalse(list(Path(tmp).iterdir()))

    def test_cleanup_reaps_even_a_stuck_child(self):
        proc = Mock()
        proc.poll.return_value = None
        proc.wait.side_effect = [subprocess.TimeoutExpired("ngircd", 3), 0]
        irc.stop(proc)
        proc.terminate.assert_called_once()
        proc.kill.assert_called_once()
        self.assertEqual(proc.wait.call_count, 2)

    def test_requires_both_servers_and_capability_observation(self):
        lines = [b":owner.test CAP * LS :multi-prefix",
                 b":owner.test 001 audit :welcome",
                 b":owner.test 364 audit owner.test owner.test :0 local",
                 b":owner.test 364 audit subscriber.test owner.test :1 peer",
                 b":owner.test 365 audit * :End of LINKS"]
        self.assertTrue(irc.linked(lines))
        for i in range(len(lines)):
            self.assertFalse(irc.linked(lines[:i] + lines[i+1:]))
        lines[3] = b":owner.test NOTICE audit :subscriber.test"
        self.assertFalse(irc.linked(lines))

    def test_loopback_identity_covers_ngircd_hostname_verifier(self):
        self.assertEqual(irc.alt_names("owner"),
                         "subjectAltName=DNS:owner.test,IP:127.0.0.1,DNS:127.0.0.1")
