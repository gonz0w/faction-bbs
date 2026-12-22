"""Guest-only disposable #468 board. Invoke explicitly as NetBSD guest root.

Raw metadata and synthetic credentials remain in settings.private.json.
The caller freezes these inputs, records observations and owns final VM teardown.
"""
import argparse
import grp
import json
import os
from pathlib import Path
import platform
import pwd
import secrets
import shlex
import shutil
import signal
import socket
import stat
import subprocess
import time

from roaming_native_fixture import Binding, authorized_ca, certificate_argv, client_profile, sshd_config

ROOT = Path('/var/tmp/visit468')
BIN = ROOT/'bin'
ETC = Path('/etc/faction468')
BOARD = Path('/var/db/faction468')
DEVICE = ROOT/'device468'
SOCKET = Path('/var/run/faction/terminal.sock')
PORT = 22268
ALICE = Binding('roam223468a', 42268, 'home-a', 'alice', 'board-b/home-a/alice')
WRONG = Binding('roam223468wrong', 42269, 'home-a', 'wrong', 'board-b/home-a/wrong')


def gateway(owner_uid):
    if not isinstance(owner_uid, int) or owner_uid <= 0:
        raise ValueError('positive owner UID required')
    return (sshd_config('b', PORT, owner_uid, [ALICE, WRONG])
            .replace('ListenAddress 10.0.2.15', 'ListenAddress 127.0.0.1')
            .replace('/etc/ssh/faction223-b/keys/', '/etc/faction468/keys/')
            .replace('/etc/ssh/ssh_host_ed25519_key', '/etc/faction468/host-key')
            .replace('/var/run/faction223-b-sshd.pid', '/etc/faction468/sshd.pid')
            .replace('/usr/local/libexec/faction-tty', str(BIN/'faction-tty')))


def service_config(terminal_uid):
    if not isinstance(terminal_uid, int) or terminal_uid <= 0:
        raise ValueError('positive terminal UID required')
    return f'''version = 1
terminal_uid = {terminal_uid}
socket = "/var/run/faction/terminal.sock"
state_dir = "/var/db/faction468"
theme = "/var/db/faction468/theme"
experimental_roaming_manifest = "/etc/faction468/roaming.toml"
max_sessions = 8
launch_ms = 5000
session_seconds = 1800
ansi = true
experimental_capacity = false
'''


def ca_line(public_ca):
    return authorized_ca(ALICE, public_ca)


def profile():
    return client_profile('127.0.0.1', PORT, 22269, str(DEVICE), ALICE)


def require_guest():
    if platform.system() != 'NetBSD' or os.geteuid() != 0:
        raise RuntimeError('explicit disposable NetBSD guest root required')
    marker = Path('/root/owned468')
    if marker.is_symlink() or marker.read_text().strip() != '468':
        raise RuntimeError('owned468 marker missing')
    if ROOT.is_symlink() or not ROOT.is_dir():
        raise RuntimeError('owned guest root missing')


def command(argv, ok=True):
    result = subprocess.run([str(x) for x in argv], capture_output=True, timeout=45)
    if (result.returncode == 0) != ok:
        raise RuntimeError('disposable board command failed: '+str(argv[0]))
    if not ok and (result.returncode != 1 or result.stderr != b'Faction: action denied\n'):
        raise RuntimeError('pending control did not produce the expected authority denial')
    return result.stdout.decode()


def as_owner(argv, ok=True):
    return command(['/usr/bin/su', '-m', 'factiond', '-c',
                    shlex.join([str(x) for x in argv])], ok)


def fixture(*args, ok=True):
    return json.loads(as_owner([BIN/'roaming_owner_fixture', BOARD, *args], ok)) if ok else as_owner(
        [BIN/'roaming_owner_fixture', BOARD, *args], False)


def owner(*args, ok=True):
    return as_owner([BIN/'faction', '--state-dir', BOARD, 'roaming', *args], ok)


def write(path, data, mode=0o600, user='root', group='wheel'):
    # All generated policy and state files are new. Never overwrite an input.
    fd = os.open(path, os.O_WRONLY | os.O_CREAT | os.O_EXCL, mode)
    with os.fdopen(fd, 'w') as stream:
        stream.write(data)
        os.fchmod(stream.fileno(), mode)
    os.chown(path, pwd.getpwnam(user).pw_uid, grp.getgrnam(group).gr_gid)


def settings():
    return json.loads((ETC/'settings.private.json').read_text())


def save_settings(data):
    path = ETC/'settings.private.json'
    if path.exists():
        assert not path.is_symlink() and path.stat().st_uid == 0
        path.write_text(json.dumps(data))
    else:
        write(path, json.dumps(data))


def prepare():
    require_guest()
    assert not ETC.exists() and not BOARD.exists() and not DEVICE.exists()
    assert not SOCKET.exists(), 'existing service socket must be investigated'
    for binding in (ALICE, WRONG):
        for lookup, value in [(pwd.getpwnam, binding.login), (pwd.getpwuid, binding.uid)]:
            try:
                lookup(value)
            except KeyError:
                pass
            else:
                raise RuntimeError('test account or UID already exists')
    # Guest-local accounts are confined by an independent, exact sshd policy.
    for binding in (ALICE, WRONG):
        command(['/usr/sbin/useradd', '-u', binding.uid, '-g', 'factionipc',
                 '-d', '/nonexistent', '-s', '/bin/sh', binding.login])
    ETC.mkdir(mode=0o700)
    (ETC/'keys').mkdir(mode=0o700)
    for directory in (ETC, ETC/'keys'):
        directory.chmod(0o711)
    BOARD.mkdir(mode=0o700)
    os.chown(BOARD, pwd.getpwnam('factiond').pw_uid, grp.getgrnam('factionipc').gr_gid)
    write(BOARD/'.roaming-fixture', '468\n', user='factiond', group='factionipc')
    DEVICE.mkdir(mode=0o700)
    os.chown(DEVICE, pwd.getpwnam('factionbuild').pw_uid, grp.getgrnam('factionbuild').gr_gid)
    for name in ['host-key', 'ca']:
        command([BIN/'ssh-keygen', '-q', '-t', 'ed25519', '-C', 'synthetic468', '-N', '', '-f', ETC/name])
    for name in ['files-key', ALICE.login+'-key', WRONG.login+'-key']:
        command(['/usr/bin/su', '-m', 'factionbuild', '-c', shlex.join(
            [str(BIN/'ssh-keygen'), '-q', '-t', 'ed25519', '-C', 'synthetic468', '-N', '', '-f', str(DEVICE/name)])])
    public_ca = (ETC/'ca.pub').read_text().strip()
    write(ETC/'keys'/ALICE.login, ca_line(public_ca), 0o644)
    write(ETC/'keys'/WRONG.login, authorized_ca(WRONG, public_ca), 0o644)
    write(ETC/'keys'/'factionterm', 'restrict,pty '+(DEVICE/'files-key.pub').read_text(), 0o644)
    fingerprint = command([BIN/'ssh-keygen', '-lf', ETC/'ca.pub', '-E', 'sha256']).split()[1]
    sysop, member = secrets.token_hex(24), secrets.token_hex(24)
    fixture('bootstrap', 'sysop', sysop)
    fixture('memberadd', 'visitor468', member)
    owner('invite', 'home-a', fingerprint)
    issuer = fixture('state')['issuers'][0]
    owner('issuer-enable', issuer['id'], issuer['generation'])
    issuer = fixture('state')['issuers'][0]
    member_id = owner('member-id', 'visitor468').strip().split('=')[1]
    owner('link', issuer['id'], issuer['generation'], 'alice', ALICE.principal,
          member_id, ALICE.uid, 'owner-approved-test468', ok=False)
    empty_manifest = owner('manifest-preview')
    assert 'entries = []' in empty_manifest
    write(ETC/'roaming.toml', empty_manifest, 0o644)
    write(ETC/'service.toml', service_config(pwd.getpwnam('factionterm').pw_uid), 0o644)
    theme = BOARD/'theme'
    shutil.copytree(ROOT/'src/themes/base', theme)
    with (theme/'theme.toml').open('a') as out:
        out.write('\n[[menu]]\naction="home_mail"\nkey="M"\nlabel="Home mail"\ndescription="Open mail on your device"\n')
    for path in [theme, *theme.rglob('*')]:
        assert not path.is_symlink()
        path.chmod(0o700 if path.is_dir() else 0o600)
        os.chown(path, pwd.getpwnam('factiond').pw_uid, grp.getgrnam('factionipc').gr_gid)
    write(ETC/'sshd_config', gateway(pwd.getpwnam('factiond').pw_uid), 0o600)
    command(['/usr/sbin/sshd', '-t', '-f', ETC/'sshd_config'])
    host_public = (ETC/'host-key.pub').read_text().split()
    write(DEVICE/'known_hosts', f'[127.0.0.1]:{PORT} '+ ' '.join(host_public[:2])+'\n',
          user='factionbuild', group='factionbuild')
    write(DEVICE/'board.toml', profile(), user='factionbuild', group='factionbuild')
    save_settings(dict(sysop_password=sysop, member_password=member, member='visitor468',
                       pending_link_denied=True, profile=str(DEVICE/'board.toml'),
                       gateway_port=PORT, device_user='factionbuild'))


def approve():
    require_guest()
    assert not SOCKET.exists(), 'stop the pending control before approval'
    fixture('member', 'visitor468', 'approved')
    issuer = fixture('state')['issuers'][0]
    member = owner('member-id', 'visitor468').strip().split('=')[1]
    owner('link', issuer['id'], issuer['generation'], 'alice', ALICE.principal,
          member, ALICE.uid, 'owner-approved-test468')
    binding = fixture('state')['bindings'][0]
    owner('binding-enable', binding['id'], binding['generation'])
    export = BOARD/'manifest468.toml'
    owner('manifest-export', export)
    # Root reviews the exact single allowed UID before installing the inert export.
    text = export.read_text()
    assert f'uid = {ALICE.uid}' in text and str(WRONG.uid) not in text
    old = ETC/'roaming.toml'
    assert not old.is_symlink() and old.stat().st_uid == 0
    assert 'entries = []' in old.read_text()
    write(ETC/'roaming-approved.toml', text, 0o644)
    os.replace(ETC/'roaming-approved.toml', old)
    as_owner([BIN/'faction-service', '--check-config', ETC/'service.toml'])


def renew():
    require_guest()
    # Fresh short credentials are deliberately minted just before each test.
    for serial, binding in enumerate((ALICE, WRONG), 1):
        original = DEVICE/(binding.login+'-key.pub')
        public = ETC/(binding.login+'-sign.pub')
        if public.exists():
            assert public.is_file() and not public.is_symlink()
            public.unlink()
        cert = public.with_name(public.stem+'-cert.pub')
        if cert.exists():
            assert cert.is_file() and not cert.is_symlink()
            cert.unlink()
        write(public, original.read_text())
        command(certificate_argv(BIN/'ssh-keygen', ETC/'ca', public, binding, serial))
        destination = DEVICE/(binding.login+'-key-cert.pub')
        if destination.exists():
            assert destination.is_file() and not destination.is_symlink()
            destination.unlink()
        write(destination, cert.read_text(), user='factionbuild', group='factionbuild')


def start():
    require_guest()
    assert not SOCKET.exists()
    as_owner([BIN/'faction-service', '--check-config', ETC/'service.toml'])
    runtime = SOCKET.parent
    runtime.mkdir(mode=0o750, exist_ok=True)
    os.chown(runtime, pwd.getpwnam('factiond').pw_uid, grp.getgrnam('factionipc').gr_gid)
    os.chmod(runtime, 0o750)
    service = ['/usr/bin/su', '-m', 'factiond', '-c', 'exec '+shlex.join(
        [str(BIN/'faction-service'), '--config', str(ETC/'service.toml')])]
    gateway_argv = ['/usr/sbin/sshd', '-D', '-e', '-f', str(ETC/'sshd_config')]
    data = settings()
    assert 'pids' not in data
    data['pids'] = []
    generation = len(data.get('stopped', []))
    for label, argv in [('service', service), ('gateway', gateway_argv)]:
        with (ETC/(label+str(generation)+'.log')).open('xb') as log:
            child = subprocess.Popen(argv, stdin=subprocess.DEVNULL, stdout=log,
                                     stderr=log, start_new_session=True)
        data['pids'].append(dict(label=label, pid=child.pid))
        save_settings(data)
    deadline = time.monotonic()+10
    while time.monotonic() < deadline:
        if SOCKET.exists():
            with socket.socket() as check:
                if check.connect_ex(('127.0.0.1', PORT)) == 0:
                    return
        time.sleep(.05)
    raise RuntimeError('owned service readiness failed')


def revoke():
    require_guest()
    binding = fixture('state')['bindings'][0]
    owner('binding-disable', binding['id'], binding['generation'])


def stop():
    require_guest()
    data = settings()
    for record in reversed(data['pids']):
        pid = record['pid']
        if os.getpgid(pid) != pid:
            raise RuntimeError('owned process group changed')
        command_line = command(['/bin/ps', '-p', pid, '-o', 'command='])
        expected = str(ETC/('sshd_config' if record['label']=='gateway' else 'service.toml'))
        assert expected in command_line
        os.killpg(pid, signal.SIGTERM)
    for record in data['pids']:
        deadline = time.monotonic()+10
        while time.monotonic()<deadline:
            result = subprocess.run(['/bin/ps', '-p', str(record['pid'])],
                                    stdout=subprocess.DEVNULL)
            if result.returncode == 1:
                break
            time.sleep(.1)
        else:
            raise RuntimeError('owned process did not exit')
    with socket.socket() as check:
        assert check.connect_ex(('127.0.0.1', PORT)) != 0
    # SIGTERM need not run Rust Drop. Remove only this owned, unbound socket.
    if SOCKET.exists():
        info = SOCKET.lstat()
        assert stat.S_ISSOCK(info.st_mode) and info.st_uid == pwd.getpwnam('factiond').pw_uid
        with socket.socket(socket.AF_UNIX) as check:
            assert check.connect_ex(str(SOCKET)) != 0, 'socket still live'
        SOCKET.unlink()
    data.setdefault('stopped', []).append(data.pop('pids'))
    save_settings(data)
    write(ETC/('services-off-'+str(len(data['stopped']))), '468\n')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('action', choices=['prepare', 'approve', 'renew', 'start', 'revoke', 'stop'])
    args = parser.parse_args()
    globals()[args.action]()
    print(args.action+' complete')


if __name__ == '__main__':
    main()
