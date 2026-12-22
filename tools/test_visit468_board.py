"""Offline controls for the disposable #468 board policy."""
import unittest
from unittest.mock import patch
import subprocess
import visit468_board as v


class BoardPolicy(unittest.TestCase):
    def test_gateway_has_only_loopback_exact_bindings_and_forced_frontend(self):
        text = v.gateway(1001)
        for value in ['ListenAddress 127.0.0.1', 'Port 22268',
                      'AllowUsers factionterm roam223468a roam223468wrong',
                      'AuthorizedKeysFile /etc/faction468/keys/%u',
                      'PasswordAuthentication no', 'DisableForwarding yes',
                      'ForceCommand /var/tmp/visit468/bin/faction-tty --socket /var/run/faction/terminal.sock --owner-uid 1001']:
            self.assertIn(value, text)
        self.assertNotIn('10.0.2.15', text)
        with self.assertRaises(ValueError):
            v.gateway(0)

    def test_service_preserves_defaults_and_opt_in_root_manifest(self):
        text = v.service_config(1002)
        for value in ['max_sessions = 8', 'launch_ms = 5000',
                      'experimental_capacity = false',
                      'experimental_roaming_manifest = "/etc/faction468/roaming.toml"']:
            self.assertIn(value, text)
        self.assertNotIn('files_uid', text)

    def test_authorization_is_exact_and_profile_keeps_distinct_credentials(self):
        text = v.ca_line('ssh-ed25519 AAAATEST synthetic')
        self.assertIn('principals="board-b/home-a/alice"', text)
        with self.assertRaises(ValueError):
            v.ca_line('ssh-ed25519 AAAATEST\nmalicious')
        text = v.profile()
        self.assertIn('[experimental_terminal]', text)
        self.assertIn('identity="/var/tmp/visit468/device468/files-key"', text)
        self.assertIn('identity="/var/tmp/visit468/device468/roam223468a-key"', text)

    def test_host_invocation_refused_before_any_mutation(self):
        with patch.object(v.platform, 'system', return_value='Darwin'):
            with self.assertRaises(RuntimeError):
                v.require_guest()

    def test_pending_denial_must_be_the_actual_authority_error(self):
        denied = subprocess.CompletedProcess([], 1, b'', b'Faction: action denied\n')
        with patch.object(v.subprocess, 'run', return_value=denied):
            self.assertEqual(v.command(['fixture'], False), '')
        unrelated = subprocess.CompletedProcess([], 127, b'', b'not found\n')
        with patch.object(v.subprocess, 'run', return_value=unrelated):
            with self.assertRaises(RuntimeError):
                v.command(['fixture'], False)

    def test_stop_refuses_changed_process_identity_before_signalling(self):
        with patch.object(v, 'require_guest'), patch.object(v, 'settings', return_value={
                'pids': [dict(label='gateway', pid=123)]}), \
                patch.object(v.os, 'getpgid', return_value=124), \
                patch.object(v.os, 'killpg') as kill:
            with self.assertRaises(RuntimeError):
                v.stop()
            kill.assert_not_called()


if __name__ == '__main__':
    unittest.main()
