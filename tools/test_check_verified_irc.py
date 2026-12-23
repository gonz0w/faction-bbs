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

class F1Tests(unittest.TestCase):
    A = b"0123456789abcdef0123456789abcdef"
    B = b"fedcba9876543210fedcba9876543210"

    def pump(self, payload, f1=True):
        sock = Mock()
        irc.pump(sock, io.BytesIO(b"WPRIVMSG #shared :" + payload + b"\r\n"), io.BytesIO(), f1=f1)
        return sock

    def test_f1_only_allows_the_exact_synthetic_exchange(self):
        for payload in (b"F1 OFFER " + self.A, b"F1 ACCEPT " + self.A + b" " + self.B,
                        b"F1 READY " + self.A + b" " + self.B + b" O",
                        b"F1 READY " + self.A + b" " + self.B + b" S",
                        b"F1 WITHDRAW " + self.A + b" " + self.B + b" O",
                        b"F1 TEXT " + self.A + b" " + self.B + b" O 1 raven live owner",
                        b"F1 TEXT " + self.A + b" " + self.B + b" S 1 raven live subscriber"):
            with self.subTest(payload=payload):
                self.pump(payload).sendall.assert_called_once_with(b"PRIVMSG #shared :" + payload + b"\r\n")
        bad = (b"F1 OFFER " + self.A.upper(), b"F1 OFFER " + self.A + b" extra",
               b"F1 ACCEPT " + self.A + b" " + self.A,
               b"F1 WITHDRAW " + self.A + b" " + self.B + b" S",
               b"F1 TEXT " + self.A + b" " + self.B + b" O 1 raven private",
               b"F1 TEXT " + self.A + b" " + self.B + b" O 2 raven live owner",
               b"F1 TEXT " + self.A + b" " + self.B + b" O 1 other live owner",
               b"F1 TEXT " + self.A + b" " + self.B + b" S 1 raven live owner",
               b"F471 " + self.A + b" owner 1 same live owner", b"OFFER " + self.A)
        for payload in bad:
            with self.subTest(payload=payload), self.assertRaises(ValueError):
                self.pump(payload)

    def test_default_f471_still_rejects_f1(self):
        with self.assertRaises(ValueError):
            self.pump(b"F1 OFFER " + self.A, f1=False)
        payload = b"F471 " + self.A + b" owner 1 same live owner"
        self.pump(payload, f1=False).sendall.assert_called_once()

    def test_f1_selects_only_the_independent_ignored_rust_test(self):
        import tempfile
        from pathlib import Path
        from unittest.mock import patch
        for f1, test in ((False, 'journey::board_adapter'),
                         (True, 'shared_chat::independent::tests::service::board_adapter')):
            with tempfile.TemporaryDirectory() as directory, patch.object(irc.sp, 'Popen', side_effect=RuntimeError('stop')) as spawn:
                with self.assertRaisesRegex(RuntimeError, 'stop'):
                    irc.boards(Path(directory), '/fixture', 51400, '/cert', {'blackbbs':'synthetic'}, f1=f1)
                self.assertEqual(spawn.call_args.args[0], ['/fixture', '--ignored', '--exact', test])

    def test_stream_f1_preserves_the_verified_server_line(self):
        from unittest.mock import MagicMock, patch
        raw = b'@account=vaultbbs :vaultbbs!user@host PRIVMSG #shared :F1 OFFER ' + self.A + b'\r\n'
        conn = MagicMock()
        conn.makefile.return_value = io.BytesIO(raw)
        source, sink = Mock(), Mock()
        source.buffer, sink.buffer = io.BytesIO(b'R\n'), io.BytesIO()
        with patch.object(irc.sys, 'argv', ['runner', '--stream', '--f1']), patch.object(irc.sys, 'stdin', source), patch.object(irc.sys, 'stdout', sink), patch.dict(irc.os.environ, {'FACTION_IRC_PORT':'51400','FACTION_IRC_CERT':'/cert'}), patch.object(irc, 'connect') as tls:
            tls.return_value.__enter__.return_value = conn
            irc.main()
        self.assertEqual(sink.buffer.getvalue(), b'READY\n' + raw)
        tls.assert_called_once_with(51400, '/cert')

    def test_service_checks_closed_listener_after_a_failed_journey(self):
        import tempfile
        from pathlib import Path
        from unittest.mock import MagicMock, patch
        proc = Mock(pid=123)
        proc.poll.return_value = None
        probe = MagicMock()
        probe.__enter__.return_value.connect_ex.return_value = 0
        with tempfile.TemporaryDirectory() as directory, patch.object(irc.sp, 'Popen', return_value=proc), patch.object(irc.sp, 'run', return_value=Mock(stdout=b'n127.0.0.1:51400\n', returncode=0)), patch.object(irc, 'stop') as stop, patch.object(irc.socket, 'socket', return_value=probe):
            with self.assertRaisesRegex(RuntimeError, 'listener remained'):
                with irc.service(Path(directory), '/daemon', 51400):
                    raise ValueError('journey failed')
            stop.assert_called_once_with(proc)
            probe.__enter__.return_value.connect_ex.assert_called_once_with(('127.0.0.1', 51400))

class SetupEvidence(unittest.TestCase):
    def test_missing_or_ambiguous_setup_is_not_a_measured_refusal(self):
        marker = b"SETUP517 prefix-differs invite=tagged\n"
        ok = b"test result: ok. 1 passed;"
        self.assertEqual(irc.setup_result(marker + ok, "vaultbbs"), "tagged")
        for report in (ok, marker, marker + marker + ok, marker.replace(b"tagged", b"other") + ok):
            with self.assertRaises(ValueError):
                irc.setup_result(report, "vaultbbs")

class TerminalEvidence(unittest.TestCase):
    def test_terminal_decisions_require_one_bounded_marker_and_success(self):
        import irc_terminal as terminal
        ok = b'\ntest result: ok. 1 passed; 0 failed;\n'
        self.assertEqual(terminal.result(b'PASS524\n' + ok), ('pass',))
        self.assertEqual(terminal.result(b'REFUSE524 event=12 kind=331\n' + ok), ('refuse', 12, '331'))
        self.assertEqual(terminal.result(b'PEER524\n' + ok), ('peer',))
        for marker in (b'', b'PASS524\nPASS524\n', b'REFUSE524 event=0 kind=331\n',
                       b'REFUSE524 event=66 kind=PING\n', b'REFUSE524 event=2 kind=private\n',
                       b'REFUSE524 event=2 kind=331 :secret\n', b'PEER524\nPASS524\n'):
            with self.subTest(marker=marker), self.assertRaises(ValueError):
                terminal.result(marker + ok)
        with self.assertRaises(ValueError):
            terminal.result(b'PASS524\n')

    def test_refusal_releases_both_boards_without_terminal_input(self):
        import irc_terminal as terminal
        import tempfile
        from contextlib import ExitStack
        from pathlib import Path
        from unittest.mock import patch
        with tempfile.TemporaryDirectory() as directory, ExitStack() as stack:
            paths = [Path(directory) / name for name in irc.NAMES]
            for path, value in zip(paths, (b'pass', b'refuse')):
                path.mkdir()
                (path/'decision').write_bytes(value)
            with patch.object(terminal, 'Screen') as screen:
                driver = terminal.Driver(stack, 'plain')
                self.assertTrue(driver.before_release(4, paths))
                driver.after_release(4)
                self.assertTrue(all((path/'abort').is_file() for path in paths))
                self.assertTrue(all(not s.send.called and not s.wait.called for s in driver.screens.values()))

    def test_terminal_mode_selects_only_the_524_runner(self):
        import tempfile
        import irc_terminal as terminal
        from pathlib import Path
        from unittest.mock import patch
        with tempfile.TemporaryDirectory() as directory, patch.object(terminal, 'boards') as run:
            irc.boards(Path(directory), '/fixture', 51400, '/cert', {'blackbbs':'synthetic'}, terminal='ansi')
            run.assert_called_once_with(Path(directory), '/fixture', 51400, '/cert', {'blackbbs':'synthetic'}, 'ansi')

    def test_successful_rounds_require_fresh_terminal_joins(self):
        import irc_terminal as terminal
        from contextlib import ExitStack
        from unittest.mock import patch, call
        with ExitStack() as stack, patch.object(terminal, 'Screen', side_effect=[Mock(),Mock()]), patch.object(terminal, 'join') as join, patch.object(terminal, 'step') as step:
            driver = terminal.Driver(stack, 'ansi')
            for phase in (4,5,11,12):
                driver.after_release(phase)
            self.assertEqual(driver.rounds,2)
            a,b = driver.screens.values()
            self.assertEqual(join.call_args_list, [call(a),call(b),call(a),call(b)])
            self.assertEqual(step.call_args_list[:4], [
                call(a,b'live owner\n',terminal.SHARED,b'Queued'),
                call(b,b'live subscriber\n',terminal.SHARED,b'Queued'),
                call(a,b'/poll\n',terminal.SHARED,b'raven@vault: live subscriber'),
                call(b,b'/poll\n',terminal.SHARED,b'raven@blackout: live owner')])
            a.wait.assert_has_calls([call([terminal.LOCAL]),call([terminal.LOCAL])])

    def test_terminal_audit_rejects_missing_or_private_output(self):
        import irc_terminal as terminal
        from contextlib import ExitStack
        from unittest.mock import patch
        with ExitStack() as stack, patch.object(terminal, 'Screen', side_effect=[Mock(),Mock()]):
            driver = terminal.Driver(stack, 'plain')
            driver.rounds = 1
            a,b = driver.screens.values()
            a.seen,b.seen = b'raven@vault: live subscriber\r\n', b'raven@blackout: live owner\r\n'
            driver.audit()
            saved = a.seen
            a.seen = b''
            with self.assertRaises(AssertionError):
                driver.audit()
            a.seen = saved
            for bad in (b'private only', terminal.CLEAR, b'raven@other'):
                a.seen = b'raven@vault: live subscriber\r\n' + bad
                with self.subTest(bad=bad), self.assertRaises(AssertionError):
                    driver.audit()
