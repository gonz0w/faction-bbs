"""Synthetic contract tests; never inspect an installed board."""
import io
import os
import stat
from types import SimpleNamespace as Record
import unittest
from unittest.mock import patch

import check_netbsd_install as check


# Independent first-install expectations, not generated from the checker table.
DIRECTORIES = {
    '/home/factiond': (1001, 1003, 0o700),
    '/home/factionterm': (0, 0, 0o755),
    '/var/db/faction': (1001, 1003, 0o700),
    '/usr/local': (0, 0, 0o755),
    '/usr/local/libexec': (0, 0, 0o755),
    '/etc/faction': (0, 0, 0o755),
    '/etc/ssh/faction': (0, 0, 0o755),
    '/etc/rc.conf.d': (0, 0, 0o755),
}
FILES = {
    **{f'/usr/local/libexec/{name}': (0, 0, 0o755) for name in (
        'faction', 'faction-member', 'faction-broker', 'faction-service',
        'faction-tty', 'faction-daemon')},
    '/etc/rc.d/faction_broker': (0, 0, 0o555),
    '/etc/rc.d/faction_sshd': (0, 0, 0o555),
    '/etc/rc.conf.d/faction_broker': (0, 42, 0o644),
    '/etc/rc.conf.d/faction_sshd': (0, 42, 0o644),
    '/etc/ssh/faction/authorized_keys': (0, 42, 0o644),
    '/etc/ssh/faction/sshd_config': (0, 42, 0o600),
    '/etc/faction/service.toml': (0, 42, 0o644),
    '/var/log/faction-broker.log': (0, 42, 0o600),
}


def metadata(kind, uid=0, gid=0, mode=0o755):
    return Record(st_mode=kind | mode, st_uid=uid, st_gid=gid, st_dev=1, st_ino=2)


class Layout:
    def __init__(self):
        self.accounts = {
            'factiond': Record(pw_uid=1001, pw_gid=1003, pw_dir='/home/factiond', pw_shell='/bin/sh'),
            'factionterm': Record(pw_uid=1002, pw_gid=1003, pw_dir='/home/factionterm', pw_shell='/bin/sh'),
        }
        self.groups = {'factionipc': Record(gr_gid=1003), 'wheel': Record(gr_gid=0)}
        self.paths = {p: metadata(stat.S_IFDIR, *values) for p, values in DIRECTORIES.items()}
        self.paths.update({p: metadata(stat.S_IFREG, *values) for p, values in FILES.items()})
        self.requests = []

    def lookup(self, table, name):
        value = table.get(name, KeyError('SECRET\x1b[31m'))
        if isinstance(value, Exception):
            raise value
        return value

    def read_metadata(self, path):
        self.requests.append(path)
        if path not in self.paths:
            raise FileNotFoundError('SECRET')
        return self.lookup(self.paths, path)

    def inspect(self, platform='netbsd10'):
        return check.inspect_install(
            platform=platform,
            user_lookup=lambda name: self.lookup(self.accounts, name),
            group_lookup=lambda name: self.lookup(self.groups, name),
            metadata_lookup=self.read_metadata,
        )


def by_resource(report):
    return {item.resource: item for item in report.findings}


class InspectionTests(unittest.TestCase):
    def test_healthy_stopped_layout_is_complete_and_deterministic(self):
        layout = Layout()
        report = layout.inspect()
        self.assertEqual(report.exit_code, 0)
        self.assertEqual(report, layout.inspect())
        self.assertTrue(all(f.status == 'match' for f in report.findings))
        self.assertEqual(set(layout.requests), set(DIRECTORIES) | set(FILES))
        self.assertEqual(len(report.findings), len(DIRECTORIES) + len(FILES) + 4)
        self.assertNotIn('/var/run/faction', layout.requests)
        self.assertFalse(any(p.startswith('/var/db/faction/') for p in layout.requests))
        self.assertLess(len(check.render_report(report)), 900)

    def test_installer_unpinned_group_is_not_reported_as_drift(self):
        layout = Layout()
        layout.paths['/etc/faction/service.toml'].st_gid = 9999
        self.assertEqual(layout.inspect().exit_code, 0)
        finding = by_resource(layout.inspect())['/etc/faction/service.toml']
        self.assertIn('gid=unspecified', finding.expected)

    def test_missing_and_wrong_metadata_remain_independent(self):
        layout = Layout()
        del layout.paths['/usr/local/libexec/faction']
        layout.paths['/etc/ssh/faction/sshd_config'] = metadata(stat.S_IFDIR, mode=0o777)
        layout.paths['/home/factionterm'].st_uid = 1002
        report = layout.inspect()
        findings = by_resource(report)
        self.assertEqual(report.exit_code, 1)
        self.assertEqual(findings['/usr/local/libexec/faction'].reason, 'missing')
        self.assertEqual(findings['/etc/ssh/faction/sshd_config'].status, 'drift')
        self.assertEqual(findings['/home/factionterm'].status, 'drift')
        self.assertEqual(findings['/etc/faction/service.toml'].status, 'match')

    def test_accounts_reject_root_duplicate_group_home_and_shell(self):
        for field, value in [('pw_uid', 0), ('pw_gid', 99), ('pw_dir', '/SECRET'), ('pw_shell', '/SECRET')]:
            with self.subTest(field=field):
                layout = Layout()
                setattr(layout.accounts['factiond'], field, value)
                report = layout.inspect()
                self.assertEqual(report.exit_code, 1)
                self.assertEqual(by_resource(report)['factiond'].status, 'drift')
        layout = Layout()
        layout.accounts['factionterm'].pw_uid = 1001
        self.assertEqual(by_resource(layout.inspect())['account-separation'].status, 'drift')

    def test_group_drift_and_unresolved_owners_never_match(self):
        layout = Layout()
        del layout.groups['factionipc']
        report = layout.inspect()
        self.assertEqual(report.exit_code, 2)
        self.assertEqual(by_resource(report)['factionipc'].reason, 'missing')
        self.assertEqual(by_resource(report)['/var/db/faction'].status, 'incomplete')
        layout = Layout()
        layout.groups['wheel'] = OSError('SECRET')
        report = layout.inspect()
        self.assertEqual(report.exit_code, 2)
        self.assertEqual(by_resource(report)['/usr/local/libexec/faction'].status, 'incomplete')
        self.assertEqual(by_resource(report)['/etc/faction/service.toml'].status, 'match')

    def test_lookup_failure_and_denied_metadata_precede_drift(self):
        layout = Layout()
        layout.accounts['factiond'] = OSError('SECRET')
        layout.paths['/etc/faction/service.toml'] = PermissionError('SECRET')
        del layout.paths['/usr/local/libexec/faction']
        report = layout.inspect()
        self.assertEqual(report.exit_code, 2)
        findings = by_resource(report)
        self.assertEqual(findings['factiond'].reason, 'lookup-unavailable')
        self.assertEqual(findings['/etc/faction/service.toml'].reason, 'metadata-unavailable')
        self.assertEqual(findings['/usr/local/libexec/faction'].status, 'drift')
        self.assertEqual(findings['/etc/ssh/faction/sshd_config'].status, 'match')

    def test_unsafe_metadata_is_an_explicit_incomplete_observation(self):
        layout = Layout()
        layout.paths['/etc/faction/service.toml'] = check.UnsafePath()
        report = layout.inspect()
        self.assertEqual(report.exit_code, 2)
        self.assertEqual(by_resource(report)['/etc/faction/service.toml'].reason, 'unsafe-path')
        layout.paths['/etc/faction/service.toml'] = metadata(stat.S_IFLNK)
        self.assertEqual(by_resource(layout.inspect())['/etc/faction/service.toml'].reason, 'unsafe-path')

    def test_unsupported_platform_refuses_before_all_probes(self):
        def forbidden(*args):
            self.fail('unsupported host was probed')
        for platform in ('linux', 'darwin', 'freebsd14', 'openbsd7', 'sunos5', 'win32'):
            with self.subTest(platform=platform):
                report = check.inspect_install(platform=platform, user_lookup=forbidden,
                                               group_lookup=forbidden, metadata_lookup=forbidden)
                self.assertEqual(report.exit_code, 2)
                self.assertEqual(report.findings[0].reason, 'unsupported-platform')

    def test_privileged_or_wheel_group_is_drift(self):
        for group_id, wheel_id in [(0, 0), (1003, 1003)]:
            with self.subTest(group_id=group_id):
                layout = Layout()
                layout.groups['factionipc'].gr_gid = group_id
                layout.groups['wheel'].gr_gid = wheel_id
                for account in layout.accounts.values():
                    account.pw_gid = group_id
                report = layout.inspect()
                self.assertEqual(report.exit_code, 1)
                self.assertEqual(by_resource(report)['factionipc'].status, 'drift')

    def test_bad_arguments_do_not_echo_user_strings_or_probe(self):
        output = io.StringIO()
        with patch.object(check, 'inspect_install') as inspect, patch('sys.stderr', output):
            self.assertEqual(check.main(['--SECRET\x1b[31m']), 2)
        inspect.assert_not_called()
        self.assertNotIn('SECRET', output.getvalue())
        self.assertTrue(all(c == '\n' or ' ' <= c <= '~' for c in output.getvalue()))
        self.assertLess(len(output.getvalue()), 500)

    def test_no_payload_access_commands_or_mutation(self):
        layout = Layout()
        with patch('builtins.open', side_effect=AssertionError('payload access')), \
                patch('subprocess.run', side_effect=AssertionError('command')), \
                patch.object(check.os, 'chmod', side_effect=AssertionError('mutation')), \
                patch.object(check.os, 'unlink', side_effect=AssertionError('mutation')), \
                patch.object(check.os, 'mkdir', side_effect=AssertionError('mutation')):
            self.assertEqual(layout.inspect().exit_code, 0)

    def test_output_is_fixed_ascii_redacted_and_bounded(self):
        layout = Layout()
        layout.accounts['factiond'].pw_dir = '\x1b[31mSECRET' * 10000
        layout.accounts['factiond'].pw_shell = 'SECRET'
        layout.accounts['factionterm'] = OSError('SECRET' * 10000)
        report = layout.inspect()
        output = check.render_report(report)
        self.assertNotIn('SECRET', output)
        self.assertTrue(all(c == '\n' or ' ' <= c <= '~' for c in output))
        self.assertLess(len(output), 16000)
        self.assertIn('Summary:', output)
        self.assertIn('exit=2', output)
        self.assertIn('home=other', output)

    def test_main_emits_report_and_returns_semantic_code(self):
        report = Layout().inspect()
        output = io.StringIO()
        with patch.object(check, 'inspect_install', return_value=report), patch('sys.stdout', output):
            self.assertEqual(check.main([]), 0)
        self.assertEqual(output.getvalue(), check.render_report(report))


class PreviewTests(unittest.TestCase):
    def invoke(self, layout, arguments):
        report = layout.inspect()
        output = io.StringIO()
        with patch.object(check, 'inspect_install', return_value=report) as inspect, \
                patch('sys.stdout', output):
            code = check.main(arguments)
        inspect.assert_called_once_with()
        return code, output.getvalue()

    def test_healthy_preview_and_unchanged_default(self):
        layout = Layout()
        default = ('NetBSD installation layout (metadata only).\n'
                   'Summary: match=26 drift=0 incomplete=0 exit=0\n')
        self.assertEqual(self.invoke(layout, []), (0, default))
        code, output = self.invoke(layout, ['--preview'])
        self.assertEqual(code, 0)
        self.assertTrue(output.startswith(default))
        self.assertIn('No layout changes indicated.', output)
        self.assertNotIn('HOLD:', output)
        self.assertNotIn('REVIEW:', output)
        self.assertIn('OS administrator (root)', output)
        self.assertIn('BBS sysop', output)
        self.assertIn('Outside inspection:', output)

    def test_mode_drift_groups_exact_resources_and_services_in_fixed_order(self):
        layout = Layout()
        for path in ('/etc/ssh/faction/authorized_keys', '/etc/faction/service.toml',
                     '/etc/rc.d/faction_broker'):
            layout.paths[path].st_mode = stat.S_IFREG | 0o640
        report = layout.inspect()
        output = check.render_preview(report)
        self.assertTrue(output.startswith(check.render_report(report)))
        self.assertEqual(report.exit_code, 1)
        self.assertIn('REVIEW: observed mode drift requires OS administrator review.', output)
        self.assertNotIn('HOLD:', output)
        self.assertIn('expected type=file uid=0 gid=unspecified mode=0644', output)
        self.assertIn('observed type=file uid=0 gid=42 mode=0640', output)
        guidance = output.split('Maintenance preview', 1)[1]
        self.assertEqual(guidance.count('/etc/faction/service.toml'), 1)
        self.assertEqual(guidance.count('/etc/rc.d/faction_broker'), 1)
        self.assertEqual(guidance.count('/etc/ssh/faction/authorized_keys'), 1)
        self.assertNotIn('/var/db/faction', guidance)
        self.assertLess(guidance.index('Board service/recovery (faction_broker)'),
                        guidance.index('Dedicated member SSH (faction_sshd)'))
        self.assertLess(guidance.index('/etc/faction/service.toml'),
                        guidance.index('/etc/rc.d/faction_broker'))
        self.assertEqual(output, check.render_preview(layout.inspect()))

    def test_maintenance_prerequisites_are_ordered_and_do_not_claim_execution(self):
        layout = Layout()
        layout.paths['/etc/faction/service.toml'].st_mode = stat.S_IFREG | 0o600
        output = check.render_preview(layout.inspect())
        required = ['Preserve administrator settings', 'separate administrative SSH access',
                    'close dedicated member SSH admission', 'drain sessions',
                    'verify the backend stopped', 'complete stopped backup',
                    'matching recovery files', 'tested restore procedure',
                    'Recheck fresh layout', 'before reopening admission']
        positions = [output.index(text) for text in required]
        self.assertEqual(positions, sorted(positions))
        self.assertIn('No upgrade or revert was tested by this preview.', output)
        for excluded in ('optional integrations', 'config contents', 'runtime health', 'board content'):
            self.assertIn(excluded, output)
        self.assertNotIn('chmod ', output)
        self.assertNotIn('chown ', output)
        self.assertNotIn('/etc/rc.d/faction_broker stop', output)

    def test_missing_denied_unsafe_identity_type_or_owner_requires_hold(self):
        for case in ('missing-file', 'missing-account', 'denied', 'unsafe', 'type', 'owner', 'identity'):
            with self.subTest(case=case):
                layout = Layout()
                if case == 'missing-file':
                    del layout.paths['/etc/faction/service.toml']
                elif case == 'missing-account':
                    del layout.accounts['factiond']
                elif case == 'denied':
                    layout.paths['/etc/faction/service.toml'] = PermissionError('SECRET')
                elif case == 'unsafe':
                    layout.paths['/etc/faction/service.toml'] = check.UnsafePath()
                elif case == 'type':
                    layout.paths['/etc/faction/service.toml'].st_mode = stat.S_IFDIR | 0o644
                elif case == 'owner':
                    layout.paths['/etc/faction/service.toml'].st_uid = 1002
                else:
                    layout.accounts['factionterm'].pw_uid = 0
                report = layout.inspect()
                output = check.render_preview(report)
                self.assertIn('HOLD:', output)
                self.assertIn('Investigate:', output)
                self.assertNotIn('REVIEW:', output)
                self.assertIn('No repair is authorized.', output)
                self.assertIn('OS administrator (root)', output)

    def test_unsupported_preview_holds_without_a_maintenance_sequence(self):
        report = Layout().inspect(platform='darwin')
        output = check.render_preview(report)
        self.assertEqual(report.exit_code, 2)
        self.assertIn('HOLD:', output)
        self.assertIn('intended NetBSD host', output)
        self.assertNotIn('1. ', output)

    def test_partial_and_mode_drift_still_hold_with_incomplete_exit(self):
        layout = Layout()
        layout.paths['/etc/faction/service.toml'] = PermissionError('SECRET')
        layout.paths['/etc/ssh/faction/authorized_keys'].st_mode = stat.S_IFREG | 0o600
        code, output = self.invoke(layout, ['--preview'])
        self.assertEqual(code, 2)
        self.assertIn('HOLD:', output)
        self.assertIn('incomplete=1 exit=2', output)
        self.assertIn('/etc/ssh/faction/authorized_keys', output)
        self.assertIn('/etc/faction/service.toml', output)

    def test_preview_is_fresh_on_every_invocation(self):
        layout = Layout()
        code, first = self.invoke(layout, ['--preview'])
        self.assertEqual(code, 0)
        del layout.paths['/usr/local/libexec/faction']
        code, second = self.invoke(layout, ['--preview'])
        self.assertEqual(code, 1)
        self.assertNotEqual(first, second)
        self.assertIn('HOLD:', second)
        self.assertIn('/usr/local/libexec/faction', second)

    def test_preview_redaction_bounds_and_no_payload_or_mutation(self):
        layout = Layout()
        layout.accounts['factiond'].pw_dir = 'SECRET\x1b[31m' * 10000
        layout.accounts['factionterm'] = OSError('SECRET')
        for path in layout.paths:
            layout.paths[path] = PermissionError('SECRET' * 10000)
        with patch('builtins.open', side_effect=AssertionError('payload')), \
                patch('subprocess.run', side_effect=AssertionError('command')), \
                patch.object(check.os, 'chmod', side_effect=AssertionError('write')), \
                patch.object(check.os, 'unlink', side_effect=AssertionError('write')), \
                patch.object(check.os, 'mkdir', side_effect=AssertionError('write')):
            code, output = self.invoke(layout, ['--preview'])
        self.assertEqual(code, 2)
        self.assertNotIn('SECRET', output)
        self.assertTrue(all(c == '\n' or ' ' <= c <= '~' for c in output))
        self.assertLess(len(output), 16000)

    def test_preview_only_accepts_full_option_without_echo(self):
        for args in (['--pre'], ['--preview=SECRET'], ['--preview', 'SECRET\x1b[31m']):
            with self.subTest(args=args):
                output = io.StringIO()
                with patch.object(check, 'inspect_install') as inspect, patch('sys.stderr', output):
                    self.assertEqual(check.main(args), 2)
                inspect.assert_not_called()
                self.assertNotIn('SECRET', output.getvalue())
                self.assertTrue(all(c == '\n' or ' ' <= c <= '~' for c in output.getvalue()))


class SafeMetadataTests(unittest.TestCase):
    def test_descriptor_relative_nonfollowing_walk_never_opens_payload(self):
        calls = []
        def opened(path, flags, **kwargs):
            calls.append(('open', path, flags, kwargs))
            return 10 + len(calls)
        def stated(path, **kwargs):
            calls.append(('stat', path, kwargs))
            return metadata(stat.S_IFDIR if path == 'etc' else stat.S_IFREG, mode=0o644 if path != 'etc' else 0o755)
        with patch.object(check.os, 'open', side_effect=opened), patch.object(check.os, 'stat', side_effect=stated), \
                patch.object(check.os, 'fstat', return_value=metadata(stat.S_IFDIR)), patch.object(check.os, 'close') as close:
            result = check.safe_metadata('/etc/service.toml')
        self.assertTrue(stat.S_ISREG(result.st_mode))
        self.assertEqual([c[1] for c in calls if c[0] == 'open'], ['/', 'etc'])
        for call in calls:
            if call[0] == 'open':
                self.assertTrue(call[2] & os.O_NOFOLLOW)
                self.assertTrue(call[2] & os.O_DIRECTORY)
                self.assertEqual(call[2] & os.O_ACCMODE, os.O_RDONLY)
            else:
                self.assertFalse(call[2]['follow_symlinks'])
                self.assertIn('dir_fd', call[2])
        self.assertEqual(close.call_count, 2)

    def test_symlink_or_writable_ancestor_stops_before_descending(self):
        for mode in [stat.S_IFLNK | 0o755, stat.S_IFDIR | 0o777, stat.S_IFREG | 0o644]:
            with self.subTest(mode=mode), patch.object(check.os, 'open', return_value=10) as opened, \
                    patch.object(check.os, 'stat', return_value=metadata(mode)), \
                    patch.object(check.os, 'fstat', return_value=metadata(stat.S_IFDIR)), patch.object(check.os, 'close'):
                with self.assertRaises(check.UnsafePath):
                    check.safe_metadata('/etc/service.toml')
                self.assertEqual(opened.call_count, 1)

    def test_replaced_parent_is_rechecked_after_open(self):
        with patch.object(check.os, 'open', side_effect=[10, 11]), \
                patch.object(check.os, 'stat', return_value=metadata(stat.S_IFDIR)), \
                patch.object(check.os, 'fstat', side_effect=[metadata(stat.S_IFDIR), metadata(stat.S_IFDIR, uid=1001)]), \
                patch.object(check.os, 'close') as close:
            with self.assertRaises(check.UnsafePath):
                check.safe_metadata('/etc/service.toml')
        self.assertEqual(close.call_count, 2)

    def test_denied_walk_closes_descriptors_and_propagates_only_metadata_error(self):
        with patch.object(check.os, 'open', return_value=10), \
                patch.object(check.os, 'fstat', return_value=metadata(stat.S_IFDIR)), \
                patch.object(check.os, 'stat', side_effect=PermissionError('SECRET')), patch.object(check.os, 'close') as close:
            with self.assertRaises(PermissionError):
                check.safe_metadata('/etc/service.toml')
        close.assert_called_once_with(10)


if __name__ == '__main__':
    unittest.main()
