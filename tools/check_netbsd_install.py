#!/usr/bin/env python3
"""Passively check the durable NetBSD first-install layout (Python 3.10+).

Metadata only: no file payloads, private-state traversal or service commands.
Return 0 for matches, 1 for drift, or 2 for incomplete/unsupported inspection.
"""
from __future__ import annotations

import argparse
from dataclasses import dataclass
import os
import stat
import sys


@dataclass(frozen=True)
class Finding:
    resource: str
    status: str
    expected: str
    observed: str
    reason: str
    mode_only: bool = False


@dataclass(frozen=True)
class Report:
    findings: tuple[Finding, ...]

    @property
    def exit_code(self) -> int:
        if any(item.status == 'incomplete' for item in self.findings):
            return 2
        return int(any(item.status == 'drift' for item in self.findings))


# (fixed path, kind, owner identity, group identity or unspecified, exact mode).
# write() in install_netbsd.py pins root ownership but not the creating group.
RESOURCES = (
    ('/home/factiond', 'directory', 'factiond', 'factionipc', 0o700),
    ('/home/factionterm', 'directory', 'root', 'wheel', 0o755),
    ('/var/db/faction', 'directory', 'factiond', 'factionipc', 0o700),
    ('/usr/local', 'directory', 'root', 'wheel', 0o755),
    ('/usr/local/libexec', 'directory', 'root', 'wheel', 0o755),
    ('/etc/faction', 'directory', 'root', 'wheel', 0o755),
    ('/etc/ssh/faction', 'directory', 'root', 'wheel', 0o755),
    ('/etc/rc.conf.d', 'directory', 'root', 'wheel', 0o755),
    *((f'/usr/local/libexec/{name}', 'file', 'root', 'wheel', 0o755) for name in (
        'faction', 'faction-member', 'faction-broker', 'faction-service',
        'faction-tty', 'faction-daemon')),
    *((f'/etc/rc.d/{name}', 'file', 'root', 'wheel', 0o555) for name in (
        'faction_broker', 'faction_sshd')),
    *((f'/etc/rc.conf.d/{name}', 'file', 'root', None, 0o644) for name in (
        'faction_broker', 'faction_sshd')),
    ('/etc/ssh/faction/authorized_keys', 'file', 'root', None, 0o644),
    ('/etc/ssh/faction/sshd_config', 'file', 'root', None, 0o600),
    ('/etc/faction/service.toml', 'file', 'root', None, 0o644),
    ('/var/log/faction-broker.log', 'file', 'root', None, 0o600),
)


class UnsafePath(Exception):
    """An ancestor or endpoint cannot be inspected without unsafe traversal."""


def _trusted_parent(info) -> bool:
    return stat.S_ISDIR(info.st_mode) and info.st_uid == 0 and not info.st_mode & 0o022


def safe_metadata(path: str):
    """Stat a fixed endpoint without following any symlink or reading payloads.

    Hold each parent descriptor while resolving its child, and validate the opened
    descriptor too. Never open the endpoint (including the private state dir).
    """
    if not hasattr(os, 'O_NOFOLLOW') or not hasattr(os, 'O_DIRECTORY'):
        raise NotImplementedError
    flags = os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW
    descriptors = []
    try:
        current = os.open('/', flags)
        descriptors.append(current)
        if not _trusted_parent(os.fstat(current)):
            raise UnsafePath
        parts = path.strip('/').split('/')
        for part in parts[:-1]:
            before = os.stat(part, dir_fd=current, follow_symlinks=False)
            if not _trusted_parent(before):
                raise UnsafePath
            child = os.open(part, flags, dir_fd=current)
            descriptors.append(child)
            after = os.fstat(child)
            if (not _trusted_parent(after)
                    or (before.st_dev, before.st_ino) != (after.st_dev, after.st_ino)):
                raise UnsafePath
            current = child
        return os.stat(parts[-1], dir_fd=current, follow_symlinks=False)
    finally:
        for descriptor in reversed(descriptors):
            os.close(descriptor)


def _number(value) -> str:
    # UID/GID values are bounded kernel identifiers; never render arbitrary data.
    return str(value) if type(value) is int and 0 <= value <= 0xffffffff else 'unknown'


def _kind(mode: int) -> str:
    if stat.S_ISDIR(mode):
        return 'directory'
    if stat.S_ISREG(mode):
        return 'file'
    if stat.S_ISLNK(mode):
        return 'symlink'
    return 'other'


def inspect_install(*, platform=None, user_lookup=None, group_lookup=None,
                    metadata_lookup=None) -> Report:
    """Return fresh fixed-name observations; injectable lookups support inert tests."""
    platform = sys.platform if platform is None else platform
    if not platform.startswith('netbsd'):
        return Report((Finding('platform', 'incomplete', 'NetBSD', 'unsupported',
                               'unsupported-platform'),))
    if user_lookup is None:
        import pwd
        user_lookup = pwd.getpwnam
    if group_lookup is None:
        import grp
        group_lookup = grp.getgrnam
    metadata_lookup = safe_metadata if metadata_lookup is None else metadata_lookup
    findings = []
    groups = {}
    group_errors = {}
    for name in ('factionipc', 'wheel'):
        try:
            value = group_lookup(name).gr_gid
            groups[name] = value if _number(value) != 'unknown' else None
            group_errors[name] = 'lookup-unavailable' if groups[name] is None else 'matches'
        except KeyError:
            groups[name], group_errors[name] = None, 'missing'
        except OSError:
            groups[name], group_errors[name] = None, 'lookup-unavailable'
    group = groups['factionipc']
    group_unresolved = group is None or groups['wheel'] is None
    group_safe = group != 0 and group != groups['wheel']
    group_status = 'incomplete' if group_unresolved else ('match' if group_safe else 'drift')
    group_reason = (group_errors['factionipc'] if group is None else
                    ('lookup-unavailable' if group_unresolved else
                     ('matches' if group_safe else 'identity-drift')))
    findings.append(Finding('factionipc', group_status,
                            'group=distinct-from-root-and-wheel', f'gid={_number(group)}', group_reason))
    users = {}
    for name in ('factiond', 'factionterm'):
        expected = f'uid=non-root gid={_number(group)} home=/home/{name} shell=/bin/sh'
        try:
            account = user_lookup(name)
        except (KeyError, OSError) as exc:
            reason = 'missing' if isinstance(exc, KeyError) else 'lookup-unavailable'
            users[name] = None
            findings.append(Finding(name, 'incomplete', expected, 'unknown', reason))
            continue
        uid = account.pw_uid
        users[name] = uid if _number(uid) != 'unknown' else None
        home_ok = account.pw_dir == f'/home/{name}'
        shell_ok = account.pw_shell == '/bin/sh'
        observed = (f'uid={_number(uid)} gid={_number(account.pw_gid)} '
                    f'home={"expected" if home_ok else "other"} '
                    f'shell={"expected" if shell_ok else "other"}')
        unresolved = group is None or users[name] is None or _number(account.pw_gid) == 'unknown'
        matches = uid != 0 and account.pw_gid == group and home_ok and shell_ok
        status = 'incomplete' if unresolved else ('match' if matches else 'drift')
        findings.append(Finding(name, status, expected, observed,
                                'owner-unresolved' if unresolved else ('matches' if matches else 'metadata-drift')))
    owner, terminal = users['factiond'], users['factionterm']
    unresolved = owner is None or terminal is None
    separate = owner != terminal and owner != 0 and terminal != 0
    findings.append(Finding('account-separation',
                            'incomplete' if unresolved else ('match' if separate else 'drift'),
                            'distinct-non-root-uids',
                            'unknown' if unresolved else ('distinct-non-root' if separate else 'invalid'),
                            'owner-unresolved' if unresolved else ('matches' if separate else 'identity-drift')))
    owners = {'root': 0, **users}
    for path, kind, owner_name, group_name, mode in RESOURCES:
        uid = owners[owner_name]
        gid = groups[group_name] if group_name else None
        expected = (f'type={kind} uid={_number(uid)} '
                    f'gid={_number(gid) if group_name else "unspecified"} mode={mode:04o}')
        try:
            info = metadata_lookup(path)
        except FileNotFoundError:
            findings.append(Finding(path, 'drift', expected, 'missing', 'missing'))
            continue
        except (OSError, KeyError, NotImplementedError, UnsafePath) as exc:
            reason = 'unsafe-path' if isinstance(exc, UnsafePath) else 'metadata-unavailable'
            findings.append(Finding(path, 'incomplete', expected, 'unknown', reason))
            continue
        actual_kind = _kind(info.st_mode)
        observed = (f'type={actual_kind} uid={_number(info.st_uid)} '
                    f'gid={_number(info.st_gid)} mode={stat.S_IMODE(info.st_mode):04o}')
        unresolved = (uid is None or (group_name and gid is None)
                      or _number(info.st_uid) == 'unknown' or _number(info.st_gid) == 'unknown')
        matches = (actual_kind == kind and info.st_uid == uid
                   and (group_name is None or info.st_gid == gid) and stat.S_IMODE(info.st_mode) == mode)
        if actual_kind == 'symlink':
            status, reason = 'incomplete', 'unsafe-path'
        elif unresolved:
            status, reason = 'incomplete', 'owner-unresolved'
        else:
            status, reason = ('match', 'matches') if matches else ('drift', 'metadata-drift')
        mode_only = (status == 'drift' and actual_kind == kind and info.st_uid == uid
                     and (group_name is None or info.st_gid == gid))
        findings.append(Finding(path, status, expected, observed, reason, mode_only))
    return Report(tuple(findings))


def render_report(report: Report) -> str:
    lines = ['NetBSD installation layout (metadata only).']
    for finding in report.findings:
        if finding.status != 'match':
            lines.append(f'{finding.status.upper()} {finding.resource}: {finding.reason}')
            lines.append(f'  expected {finding.expected}')
            lines.append(f'  observed {finding.observed}')
    counts = {status: sum(f.status == status for f in report.findings)
              for status in ('match', 'drift', 'incomplete')}
    lines.append(f'Summary: match={counts["match"]} drift={counts["drift"]} '
                 f'incomplete={counts["incomplete"]} exit={report.exit_code}')
    return '\n'.join(lines) + '\n'


def _impact(resource: str) -> str:
    if resource in ('factionipc', 'factiond', 'factionterm', 'account-separation',
                    '/usr/local', '/usr/local/libexec', '/etc/rc.conf.d',
                    '/var/log/faction-broker.log'):
        return 'Board and dedicated member SSH'
    if (resource.startswith('/etc/ssh/faction') or resource in (
            '/home/factionterm', '/etc/rc.d/faction_sshd',
            '/etc/rc.conf.d/faction_sshd', '/usr/local/libexec/faction-tty')):
        return 'Dedicated member SSH (faction_sshd)'
    return 'Board service/recovery (faction_broker)'


def render_preview(report: Report) -> str:
    """Explain fresh observations, without turning them into repair authority."""
    lines = [render_report(report).rstrip(), '',
             'Maintenance preview (fresh observations). No changes made.',
             'Authority: OS administrator (root) reviews host resources.',
             'The BBS sysop coordinates members. That role grants no OS privileges.']
    changed = [finding for finding in report.findings if finding.status != 'match']
    if not changed:
        lines.append('No layout changes indicated.')
    elif any(finding.resource == 'platform' for finding in changed):
        lines.extend(('HOLD: unsupported inspection. No maintenance sequence available.',
                      'Investigate: run the checker on the intended NetBSD host.'))
    else:
        if any(not finding.mode_only for finding in changed):
            lines.extend((
                'HOLD: resolve incomplete, missing, identity, type or ownership findings first.',
                'Investigate: OS administrator must verify accounts and path metadata locally.',
                'Do not follow unsafe links or change resources with unresolved metadata.',
            ))
        else:
            lines.append('REVIEW: observed mode drift requires OS administrator review.')
        for impact in ('Board and dedicated member SSH',
                       'Board service/recovery (faction_broker)',
                       'Dedicated member SSH (faction_sshd)'):
            resources = [finding.resource for finding in changed if _impact(finding.resource) == impact]
            if resources:
                lines.append(f'{impact} - OS administrator (root):')
                lines.extend(f'  {resource}' for resource in sorted(resources))
        lines.extend((
            'Prerequisites for separately approved maintenance',
            '1. Preserve administrator settings and verify separate administrative SSH access.',
            '2. Notify members, close dedicated member SSH admission, drain sessions,',
            '   then verify the backend stopped. Never remove live locks.',
            '3. Verify a complete stopped backup and matching recovery files',
            '   (binaries, config, state and schema), with a tested restore procedure.',
            '4. Recheck fresh layout, configuration and service health',
            '   before reopening admission.',
        ))
    lines.extend((
        'No repair is authorized. No upgrade or revert was tested by this preview.',
        'Outside inspection: optional integrations, config contents, runtime health,',
        'board content, backup completeness and restore validity.',
    ))
    return '\n'.join(lines) + '\n'


class _Parser(argparse.ArgumentParser):
    def error(self, message):
        # argparse's normal error includes arbitrary caller-controlled tokens.
        raise ValueError


def main(argv=None) -> int:
    parser = _Parser(prog='check_netbsd_install.py', description=__doc__, allow_abbrev=False)
    parser.add_argument('--preview', action='store_true',
                        help='explain maintenance prerequisites. Never apply changes.')
    try:
        args = parser.parse_args(argv)
    except ValueError:
        print('Unsupported arguments. Use --help. No inspection performed. exit=2', file=sys.stderr)
        return 2
    report = inspect_install()
    print(render_preview(report) if args.preview else render_report(report), end='')
    return report.exit_code


if __name__ == '__main__':
    sys.exit(main())
