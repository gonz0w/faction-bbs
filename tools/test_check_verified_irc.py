"""Offline controls for #471. Never start the service during discovery."""
import base64
import io
import ssl
import unittest
from unittest.mock import Mock
import check_verified_irc as irc


class ProfileTests(unittest.TestCase):
    def test_private_profile(self):
        settings = irc.policy(51300)
        self.assertIn('"127.0.0.1:51300"', settings["server.listeners"])
        self.assertIn("tls:", settings["server.listeners"])
        self.assertNotIn("password", settings)
        self.assertEqual(settings["accounts.require-sasl.enabled"], "true")
        self.assertEqual(settings["accounts.require-sasl.exempted"], "[]")
        for key in ("accounts.registration.enabled", "accounts.multiclient.enabled",
                    "accounts.login-via-pass-command", "history.enabled",
                    "languages.enabled", "server.relaymsg.enabled", "api.enabled",
                    "webpush.enabled", "allow-environment-overrides"):
            self.assertEqual(settings[key], "false")
        self.assertEqual(settings["accounts.multiclient.always-on"], '"disabled"')
        self.assertEqual(settings["accounts.nick-reservation.method"], "strict")
        for port in (80, 65536, "localhost"):
            with self.assertRaises(ValueError):
                irc.policy(port)

    def test_rewrite_replaces_whole_mapping_and_requires_exact_paths(self):
        fixture = "server:\n    listeners:\n        unsafe: {}\n    name: test\n"
        self.assertEqual(irc.rewrite(fixture, {"server.listeners": "{}"}),
                         "server:\n    listeners: {}\n    name: test\n")
        for bad in ("", fixture + fixture):
            with self.assertRaises(ValueError):
                irc.rewrite(bad, {"server.listeners": "{}"})

    def test_each_account_has_its_own_plain_token(self):
        for name in ("blackbbs", "vaultbbs"):
            self.assertEqual(base64.b64decode(irc.token(name, "synthetic")),
                             (name + "\0" + name + "\0synthetic").encode())
        for name in ("BlackBBS", "other", "vaultbbs\n"):
            with self.assertRaises(ValueError):
                irc.token(name, "synthetic")

    def test_tls_required_and_no_untrusted_control_or_local_data(self):
        ctx = irc.client_context()
        self.assertTrue(ctx.check_hostname)
        self.assertEqual(ctx.verify_mode, ssl.CERT_REQUIRED)
        self.assertGreaterEqual(ctx.minimum_version, ssl.TLSVersion.TLSv1_2)
        for frame in (b"WPOST\r\nQUIT\r\n", b"WA\n", b"W" + b"x"*511 + b"\r\n",
                      b"WPRIVMSG #shared :PRIVATE471\r\n", b"WWHO\r\n",
                      b"WPRIVMSG #other :hidden\r\n", b"WPRIVMSG #shared :faction-file:x\r\n"):
            socket = Mock()
            with self.assertRaises(ValueError):
                irc.pump(socket, io.BytesIO(frame), io.BytesIO())
            socket.sendall.assert_not_called()
        socket = Mock()
        socket.makefile.return_value = io.BytesIO(b"PING :ready\r\n")
        out = io.BytesIO()
        irc.pump(socket, io.BytesIO(b"WPONG :ok\r\nR\n"), out)
        socket.sendall.assert_called_once_with(b"PONG :ok\r\n")
        self.assertEqual(out.getvalue(), b"PING :ready\r\n")

    def test_ergo_bootstrap_requires_account_created(self):
        from unittest.mock import MagicMock, patch
        with patch.object(irc, "connect") as tls:
            conn = MagicMock()
            tls.return_value.__enter__.return_value = conn
            conn.makefile.return_value = io.BytesIO(
                b":ergo.test 001 blackbbs :welcome\r\n:NickServ NOTICE blackbbs :Account created\r\n")
            irc.bootstrap(51400, None, {"blackbbs": "synthetic"}, "gate")
            self.assertEqual(conn.sendall.call_args.args[0], b"QUIT :done\r\n")

    def test_reconnect_roster_is_only_for_explicit_channel(self):
        sock = Mock()
        irc.pump(sock, io.BytesIO(b"WNAMES #shared\r\n"), io.BytesIO())
        sock.sendall.assert_called_once_with(b"NAMES #shared\r\n")
        with self.assertRaises(ValueError):
            irc.pump(sock, io.BytesIO(b"WNAMES #private\r\n"), io.BytesIO())
        sock.sendall.assert_called_once()
