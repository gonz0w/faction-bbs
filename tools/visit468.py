"""One synthetic NetBSD visit. Invoke only inside the marked disposable guest."""
import base64
import json
import os
from pathlib import Path
import pwd
import re
import select
import stat
import subprocess
import sys
import time

import visit468_board as board
import visit468_mail as mail
import probe_menu_mail as menu
from check_restricted_ssh import SSHConsole
from probe_visit_mail import assert_same_visit, visit_processes
from smoke_board_launcher import LauncherConsole, PICK, CONFIRM, RETURN

DEVICE = board.DEVICE
TRACE = board.ETC/'board.ktrace'


def key_markers(armored):
    """Match the disposable device's private SSH key file in memory only."""
    rows = armored.splitlines()
    if (len(rows)<3 or rows[0]!=b'-----BEGIN OPENSSH PRIVATE KEY-----'
            or rows[-1]!=b'-----END OPENSSH PRIVATE KEY-----'):
        raise ValueError('missing synthetic key canary')
    encoded = b''.join(rows[1:-1])
    raw = base64.b64decode(encoded, validate=True)
    if len(raw)<128:
        raise ValueError('short synthetic key canary')
    return [armored, encoded, raw, raw.hex().encode(), *rows[1:-2]]


def device_file(relative):
    path = DEVICE/relative
    info = path.lstat()
    if (not stat.S_ISREG(info.st_mode) or info.st_nlink!=1 or info.st_mode & 0o077
            or info.st_uid!=pwd.getpwnam('factionbuild').pw_uid
            or not 0<info.st_size<=8192 or path.resolve()!=path):
        raise ValueError('expected a private device fixture file')
    return path.read_bytes()


def audit(trace, markers, state, logs):
    streams, _ = menu.reconstruct_kdump_streams(trace)
    if not any(k[2]=='wrote' and re.search(
            rb'Welcome, visitor468\..*?Action failed: action denied', data, re.S)
            for k,data in streams.items()):
        raise ValueError('expected local authority denial after admission')
    return verify_visit(trace,markers,state,logs)


def verify_visit(trace, markers, state, logs):
    streams, records = menu.reconstruct_kdump_streams(trace)
    mail.require_absent(state, markers)
    mail.require_absent(logs, markers)
    mail.require_absent(list(streams.values()), markers)
    if not any(k[2]=='read' and re.search(
            rb'@MAIL1 park [0-9a-f]{32}[\r\n].*?@MAIL1 back [0-9a-f]{32}[\r\n]',
            data, re.S) for k,data in streams.items()):
        raise ValueError('missing ordered park and return on one terminal')
    return dict(records=records, streams=len(streams), files=len(state), logs=len(logs))


def check_phase(phase, command):
    transitions = {('linked','outage'):'offline', ('offline','revoke'):'revoked'}
    if (phase,command) not in transitions:
        raise ValueError('unexpected control transition')
    return transitions[phase,command]


def terminal(binding=None):
    key = (binding.login+'-key') if binding else 'files-key'
    login = binding.login if binding else 'factionterm'
    return SSHConsole(['/usr/bin/ssh','-F','/dev/null','-o','IdentitiesOnly=yes',
                       '-o','BatchMode=yes','-o','StrictHostKeyChecking=yes',
                       '-o','UserKnownHostsFile='+str(DEVICE/'known_hosts'),
                       '-i',str(DEVICE/key),'-tt','-p',str(board.PORT),login+'@127.0.0.1'])


def classic(pending):
    data = board.settings()
    c = terminal()
    try:
        c.expect('[L]ogin [R]egister [Q]uit: ')
        c.send('l')
        c.expect('Handle: ')
        c.send(data['member'])
        c.password(data['member_password'])
        if pending:
            c.expect('Sysop approval required. No community access.')
            assert b'Welcome, visitor468.' not in c.transcript
        else:
            c.expect('Press Enter to continue: ')
            c.send('')
            c.expect(menu.MENU)
            c.raw(b'm')
            c.expect('Ordinary SSH: press Enter or type back to return to the main menu.')
            c.expect(menu.OFFER.decode())
            c.send('')
            c.expect(menu.MENU)
            c.raw(b'q')
            c.expect('Logged out.')
        c.finish()
        return c.transcript
    finally:
        c.close()


def wrong_binding():
    c = terminal(board.WRONG)
    try:
        c.expect('Faction SSH: terminal admission denied or session ended.')
        c.finish(1)
        assert b'Welcome,' not in c.transcript and b'[L]ogin' not in c.transcript
    finally:
        c.close()


def request(action):
    print(action,flush=True)
    line = sys.stdin.readline(32)
    if not line.strip().isdigit():
        raise ValueError('controller disconnected')
    return int(line)


def device():
    if os.getuid() != pwd.getpwnam('factionbuild').pw_uid:
        raise ValueError('member fixture UID required')
    m = mail.Mail(DEVICE/'visit', observe_binding=lambda side: request('bound'+str(side)))
    try:
        m.prepare()
        alice = m.members[0]
        catalog = m.root/'catalog.toml'
        mail.private(catalog, 'version=1\nhome_mail={store='+json.dumps(str(alice['store']))+
                     ',config='+json.dumps(alice['config'])+'}\n[[boards]]\nid="away"\n'
                     'label="Visited board"\nprofile='+json.dumps(str(DEVICE/'board.toml'))+'\n')
        c = LauncherConsole([board.BIN/'faction-client','--boards',catalog])
        m.children.append(c)
        c.expect(PICK)
        c.raw(b'a')
        c.expect(CONFIRM)
        c.send('y')
        c.expect('Welcome, visitor468.')
        c.expect('Press Enter to continue: ')
        c.send('')
        c.expect(menu.MENU)
        before = visit_processes(c.pid)
        c.raw(b'm')
        for text in (menu.TITLE, menu.OPEN, menu.BACK):
            c.expect(text)
        c.raw(b'o')
        c.expect(menu.CONFIRM_MAIL)
        c.send('y')
        c.password(mail.PASS,menu.UNLOCK)
        c.expect(mail.MENU)
        m.visit(c)
        assert_same_visit(before,visit_processes(c.pid))
        request('outage')
        m.outage(c)
        c.raw(b'l')
        c.expect(menu.MENU)
        assert_same_visit(before,visit_processes(c.pid))
        c.raw(b'm')
        c.expect(menu.OPEN)
        c.expect(menu.BACK)
        c.raw(b'b')
        c.expect(menu.MENU)
        assert_same_visit(before,visit_processes(c.pid))
        request('revoke')
        c.raw(b'r')
        c.expect(RETURN)
        c.send('')
        c.expect(PICK)
        c.raw(b'q')
        c.finish()
        mail.private(m.root/'markers.json',json.dumps(
            [x.decode() for x in m.private_markers()]+m.identities))
    finally:
        m.close()


def bound(side):
    user,jid = [('maila','alice@homea.test/faction101'),('mailb','bob@homeb.test/faction202')][side]
    raw = (Path('/home')/user/'visit468/prosody.log').read_bytes()
    return len(re.findall(rb'\tResource bound: '+re.escape(jid.encode())+rb'(?:\r?\n|$)',raw))


def supervise():
    user = pwd.getpwnam('factionbuild')
    phase = 'linked'
    start = time.monotonic()
    with (board.ETC/'device.private').open('xb') as log, subprocess.Popen(
            [sys.executable,'-B',str(Path(__file__).resolve()),'device'],
            user=user.pw_uid,group=user.pw_gid,extra_groups=[],cwd=DEVICE,
            env=dict(PATH=os.environ['PATH'],HOME=user.pw_dir,USER=user.pw_name,
                     LOGNAME=user.pw_name,LANG='C'),stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,stderr=log,text=True) as child:
        try:
            while True:
                if time.monotonic()-start>210 or not select.select([child.stdout],[],[],75)[0]:
                    raise TimeoutError('visit deadline')
                line = child.stdout.readline(32)
                if not line:
                    break
                action = line.strip()
                if action in ('bound0','bound1') and phase=='linked':
                    answer = bound(int(action[-1]))
                else:
                    phase = check_phase(phase, action)
                    if action=='outage':
                        mail.stop_homes()
                    else:
                        board.revoke()
                    answer = 1
                print(answer,file=child.stdin,flush=True)
            if child.wait(timeout=10) or phase!='revoked':
                raise ValueError('incomplete visit, inspect private guest log')
        finally:
            if child.poll() is None:
                child.kill()
                child.wait(timeout=5)


def run():
    board.require_guest()
    wrong_binding()
    pid = board.SOCKET.with_suffix('.pid').read_text().strip()
    processes = board.command(['/bin/ps','-axww','-o','pid,user,comm'])
    if (not pid.isdigit() or TRACE.exists() or
            [pid,'factiond',str(board.BIN/'faction-service')] not in
            [line.split() for line in processes.splitlines()]):
        raise ValueError('one fresh board observation required')
    board.command(['ktrace','-t','i','-f',TRACE,'-p',pid])
    try:
        supervise()
        plain = classic(False)
    finally:
        board.command(['ktrace','-c','-p',pid])
    trace = subprocess.check_output(['kdump','-X','1','-m','1048576','-f',TRACE],timeout=30)
    markers = [x.encode() for x in json.loads(device_file('visit/markers.json'))]
    markers.extend(key_markers(device_file(board.ALICE.login+'-key')))
    markers.extend([b'PRIVATE KEY',b'HOME account password',b'[LOCAL INBOX]'])
    mail.require_absent([plain],markers)
    state = [p.read_bytes() for p in board.BOARD.rglob('*') if p.is_file() and p.stat().st_size]
    logs = [p.read_bytes() for p in board.ETC.glob('*.log') if p.stat().st_size]
    print(json.dumps(audit(trace,markers,state,logs)))


if __name__=='__main__':
    os.umask(0o077)
    if not __debug__ or not sys.platform.startswith('netbsd'):
        raise SystemExit('requires disposable NetBSD and assertions')
    if sys.argv[1:] == ['device']:
        device()
    else:
        board.require_guest()
        if sys.argv[1:] == ['pending']:
            classic(True)
        elif sys.argv[1:] == ['visit']:
            run()
        else:
            raise SystemExit('select pending or visit')
