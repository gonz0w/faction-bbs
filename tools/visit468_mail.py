"""Disposable NetBSD mail helpers for the integrated roaming visit in #468.

Raw inputs, credentials and terminal streams belong in the private fixture.
The caller owns the board visit, service observation and final guest teardown.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import pwd
import re
import secrets
import shlex
import signal
import socket
import subprocess
import time

from probe_foreground_conversation import (
    MARKER, arm_brief, canonical_snapshot, native_command,
)
from probe_home_mail import server_configuration
from smoke_native_client_ssh import NativeConsole

PASS = 'checkpoint synthetic fixture password'
MENU = '[L] Lock and exit'
HOME = 'HOME account password (hidden; never sent to a BBS): '
STAGE = Path('/var/tmp/visit468')


def configuration(side):
    if side not in ('a', 'b'):
        raise ValueError('one synthetic home required')
    user = 'mail'+side
    return server_configuration(side).replace(
        '/home/'+user+'/', '/home/'+user+'/visit468/').replace(
        'certificates = "/home/'+user+'"',
        'certificates = "/home/'+user+'/visit468"').replace(
        'min = "info"', 'min = "debug"')


def require_absent(captures, markers):
    if (not captures or not all(isinstance(v, bytes) and v for v in captures)
            or not markers or not all(isinstance(v, bytes) and v for v in markers)):
        raise ValueError('nonempty private scan and canaries required')
    if any(marker in capture for capture in captures for marker in markers):
        raise ValueError('private canary in observed board data')


def require_exchange(state, subject, body):
    rows = [row for row in state['history']
            if row['subject'] == subject and row['body'] == body]
    if len(rows) != 1 or rows[0]['direction'] != 'received':
        raise ValueError('exact single received text required')


def guest():
    if (os.uname().sysname != 'NetBSD' or os.getuid() != 0
            or Path('/root/owned468').read_text().strip() != '468'):
        raise ValueError('owned NetBSD guest root required')


def run(argv, data=None):
    result = subprocess.run(list(map(str, argv)), input=data, capture_output=True, timeout=30)
    if result.returncode:
        # Keep diagnostics private, including synthetic passwords in arguments.
        name = STAGE/('mail-failure-'+secrets.token_hex(6)+'.private')
        name.write_bytes(result.stdout+result.stderr)
        name.chmod(0o600)
        raise ValueError('guest mail setup failed; inspect private capture')
    return result.stdout


def private(path, data):
    path.write_bytes(data if isinstance(data, bytes) else data.encode())
    path.chmod(0o600)


def provision():
    """Create fresh credentials under the existing disposable mail identities."""
    guest()
    root = STAGE/'homes'
    root.mkdir(mode=0o700)
    config = root/'openssl.cnf'
    private(config, '[req]\ndistinguished_name=dn\n[dn]\n')
    run(['openssl','req','-config',config,'-new','-x509','-newkey','ed25519',
         '-nodes','-keyout',root/'ca.key','-out',root/'ca.crt','-days','2',
         '-subj','/CN=Owned468-synthetic-CA',
         '-addext','basicConstraints=critical,CA:TRUE',
         '-addext','keyUsage=critical,keyCertSign,cRLSign'])
    # Reuse only the inspected public closed-peer modules.
    override = Path('/usr/local/faction-mail-modules/mod_s2sout_override.lua')
    if hashlib.sha256(override.read_bytes()).hexdigest() != '88fed46b5095a8f589e429d68aae238a91deea011025e6aa8702ed9fd079d281':
        raise ValueError('qualified S2S module required')
    peer_module = Path('/usr/local/faction-mail-modules/mod_faction_probe_peers.lua')
    if not peer_module.is_file() or peer_module.stat().st_mode & 0o022:
        raise ValueError('prequalified closed-peer policy required')
    for module in (override, peer_module):
        if module.stat().st_mode & 0o044 != 0o044:
            raise ValueError('home identities need readable policy modules')
    profiles = []
    for side, name, device in [('a','alice',101), ('b','bob',202)]:
        user, domain = 'mail'+side, 'home'+side+'.test'
        account = pwd.getpwnam(user)
        home = Path('/home')/user/'visit468'
        home.mkdir(mode=0o700)
        (home/'data').mkdir(mode=0o700)
        run(['openssl','req','-config',config,'-new','-newkey','ed25519','-nodes',
             '-keyout',home/'tls.key','-out',home/'tls.csr','-subj','/CN='+domain,
             '-addext','subjectAltName=DNS:'+domain])
        run(['openssl','x509','-req','-in',home/'tls.csr','-CA',root/'ca.crt',
             '-CAkey',root/'ca.key','-CAcreateserial','-days','2',
             '-out',home/'tls.crt','-copy_extensions','copy'])
        private(home/'ca.crt', (root/'ca.crt').read_bytes())
        private(home/'prosody.cfg.lua', configuration(side))
        for path in [home, *home.rglob('*')]:
            os.chown(path, account.pw_uid, account.pw_gid)
            path.chmod(0o700 if path.is_dir() else 0o600)
        password = secrets.token_hex(24)
        command = ('cd /usr/local/faction-mail-probe && /usr/pkg/bin/lua5.4 ./prosodyctl'
                   ' --config '+shlex.quote(str(home/'prosody.cfg.lua'))+
                   ' register '+name+' '+domain+' '+password)
        run(['su','-m',user,'-c',command])
        leaf = run(['openssl','x509','-in',home/'tls.crt','-outform','DER'])
        profile = root/(name+'.toml')
        private(profile, 'version=1\naccount='+json.dumps(name+'@'+domain)+
                '\nendpoint='+json.dumps('127.0.0.1:'+str(32222 if side=='a' else 32223))+
                '\ndomain='+json.dumps(domain)+'\nca='+json.dumps(str(root/'ca.crt'))+
                '\npin='+json.dumps(hashlib.sha256(leaf).hexdigest())+'\n')
        profiles.append(dict(jid=name+'@'+domain, device=device, password=password,
                             config=str(profile), local_password=PASS))
    private(root/'profiles.private.json', json.dumps(profiles))
    # Device identity owns only copies of its own test configuration.
    owner = pwd.getpwnam('factionbuild')
    os.chown(root, owner.pw_uid, owner.pw_gid)
    for path in [root/'ca.crt', root/'profiles.private.json', root/'alice.toml', root/'bob.toml']:
        os.chown(path, owner.pw_uid, owner.pw_gid)
        path.chmod(0o600)


def start_homes():
    guest()
    receipt = STAGE/'homes/processes.private.json'
    if receipt.exists():
        raise ValueError('existing home receipt must be reconciled')
    pids = []
    for user in ('maila','mailb'):
        home = Path('/home')/user/'visit468'
        command = ('cd /usr/local/faction-mail-probe && exec /usr/pkg/bin/lua5.4'
                   ' ./prosody --config '+shlex.quote(str(home/'prosody.cfg.lua')))
        with (home/'startup.private').open('xb') as output:
            child = subprocess.Popen(['su','-m',user,'-c',command],
                                     stdin=subprocess.DEVNULL, stdout=output, stderr=output)
        pids.append(child.pid)
    private(receipt, json.dumps(pids))
    deadline = time.monotonic()+8
    for port in (32222,32223,5269,5270):
        while True:
            with socket.socket() as sock:
                if sock.connect_ex(('127.0.0.1',port)) == 0:
                    break
            if time.monotonic() >= deadline:
                raise ValueError('home listener unavailable')
            time.sleep(.05)


def stop_homes():
    guest()
    # Resolve actual Lua children from exact owned config paths, including su.
    rows = subprocess.check_output(['ps','-axww','-o','pid,args'],text=True).splitlines()
    owned = [int(row.split(None,1)[0]) for row in rows if any(
        './prosody --config /home/'+u+'/visit468/prosody.cfg.lua' in row
        for u in ('maila','mailb'))]
    for pid in owned:
        os.kill(pid, signal.SIGTERM)
    deadline = time.monotonic()+6
    for port in (32222,32223,5269,5270):
        while True:
            with socket.socket() as sock:
                if sock.connect_ex(('127.0.0.1',port)) != 0:
                    break
            if time.monotonic() >= deadline:
                raise ValueError('home listener survived teardown')
            time.sleep(.05)


class Mail:
    """Member-device fixtures. Pass the already unlocked Alice console to visit."""
    def __init__(self, root, binaries=STAGE/'bin', observe_binding=None):
        self.root, self.bin = Path(root), Path(binaries)
        self.root.mkdir(mode=0o700)
        private(self.root/'OWNED', MARKER)
        self.members = json.loads((STAGE/'homes/profiles.private.json').read_text())
        for member in self.members:
            member['store'] = self.root/member['jid'].split('@')[0]
        self.children = []
        self.observe_binding = observe_binding
        self.subject = 'visit468-'+secrets.token_hex(6)
        self.body = 'private-received-'+secrets.token_hex(12)
        self.reply_body = 'private-reply-'+secrets.token_hex(12)

    def call(self, side, action, *args, lines=()):
        return native_command(self.root, self.bin/'home_mail_fixture',action,
                              self.members[side],*args,lines=lines,
                              home_password=action in ('publish','prepare','sync','catchup'))

    def snapshot(self, side):
        return canonical_snapshot(self.root,self.members[side]['store'],
                                  self.bin/'mail_correspondents_fixture',
                                  self.bin/'home_mail_fixture')

    def private_markers(self):
        return [v.encode() for v in (PASS, self.subject, self.body, self.reply_body,
                                    *(m['password'] for m in self.members))]

    def start(self, side):
        member = self.members[side]
        console = NativeConsole([str(self.bin/'faction-client'),'--mail-online',
                                 str(member['store']),member['config']])
        self.children.append(console)
        console.resize(80,24)
        console.password(PASS,'LOCAL checkpoint passphrase (hidden): ')
        console.expect(MENU)
        return console

    def prepare(self):
        self.identities = [self.call(i,'init',m['jid'],m['device']).decode().strip()
                           for i,m in enumerate(self.members)]
        if len(set(self.identities)) != 2 or any(
                not re.fullmatch('[0-9a-f]{64}',v) for v in self.identities):
            raise ValueError('independent member identities required')
        for i in (0,1):
            peer=self.members[1-i]
            self.call(i,'enroll',peer['jid'],peer['device'],self.identities[1-i])
            self.call(i,'enable-archive')
        self.call(1,'publish',self.members[1]['config'])
        self.call(0,'prepare',self.members[0]['config'])
        # Two seed directions establish ordinary ratchets before the live trial.
        for side in (0,1):
            self.call(side,'queue',lines=('seed468-'+str(side),'synthetic warm text'))
            self.call(side,'sync',self.members[side]['config'])
            self.call(1-side,'catchup',self.members[1-side]['config'])
        self.call(1,'queue',lines=(self.subject,self.body))
        private(self.root/'inputs.private.json',json.dumps(dict(
            subject=self.subject,body=self.body,reply=self.reply_body,
            identities=self.identities)))

    @staticmethod
    def conversation(c):
        for key,label in [(b'i','[LOCAL INBOX]'),(b'c','[LOCAL CORRESPONDENTS]'),
                          (b'o','[LOCAL CORRESPONDENT INBOX]'),(b't','[LOCAL CONVERSATION]')]:
            c.raw(key);c.expect(label);c.expect('[B] Back')

    @staticmethod
    def menu(c):
        for label in ('[LOCAL CORRESPONDENT INBOX]','[LOCAL CORRESPONDENTS]',
                      '[LOCAL INBOX]',MENU):
            c.raw(b'b');c.expect(label)
            if label != MENU:
                c.expect('[B] Back')

    def binding_count(self, side):
        if self.observe_binding is not None:
            count = self.observe_binding(side)
            if type(count) is not int or count < 0:
                raise ValueError('invalid root binding observation')
            return count
        member=self.members[side]
        raw=(Path('/home')/('maila' if side==0 else 'mailb')/'visit468/prosody.log').read_bytes()
        return len(re.findall(rb'Resource bound: '+re.escape(
            (member['jid']+'/faction'+str(member['device'])).encode())+rb'\b',raw))

    def exchange(self, receiver, sender, receiving_side, operation):
        sending_side=1-receiving_side
        for console, side, selected in ((receiver,receiving_side,None),
                                         (sender,sending_side,operation)):
            if selected is not None:
                console.raw(b'z');console.expect('[LOCAL CONVERSATION]')
                console.expect('[B] Back')
            own,peer=self.members[side],self.members[1-side]
            arm_brief(console,own['jid'],peer['jid'],peer['device'],
                      self.identities[1-side],selected)
        previous=self.binding_count(receiving_side)
        def confirm(console, side):
            console.send('exchange')
            console.password(self.members[side]['password'],HOME)
            console.expect('Connecting directly to your home.')
        confirm(receiver,receiving_side)
        deadline=time.monotonic()+2
        while self.binding_count(receiving_side)<=previous:
            if time.monotonic()>=deadline:
                raise ValueError('fresh authenticated receiver resource absent')
            time.sleep(.01)
        confirm(sender,sending_side)
        for console, write, accepted in ((sender,'Selected text local write completed.',0),
                                         (receiver,'No selected text write attempted.',1)):
            console.expect(write);console.expect('Accepted on this device: '+str(accepted)+'.')
            console.expect('Duplicates: 0.');console.expect('Enter to return: ')
            console.send('');console.expect('[LOCAL CONVERSATION]');console.expect('[B] Back')

    def visit(self, alice):
        """Receive and reply while Alice's same roaming SSH child stays parked."""
        bob=self.start(1)
        self.conversation(alice);self.conversation(bob)
        operation=next(row['operation'] for row in self.snapshot(1)['history']
                       if row['subject']==self.subject and row['direction']=='sent')
        self.exchange(alice,bob,0,operation)
        require_exchange(self.snapshot(0),self.subject,self.body)
        self.menu(alice)
        alice.raw(b'i');alice.expect('[LOCAL INBOX]');alice.expect('[B] Back')
        alice.raw(b's');alice.expect('Search (64 bytes; blank clears): ')
        alice.send(self.subject);alice.expect('Local search active.');alice.expect('[B] Back')
        alice.raw(b'o');alice.expect('[LOCAL INBOX RECORD]')
        alice.expect('[R] Reply locally  [B/Enter] Back to inbox')
        alice.raw(b'r');alice.expect('CURRENT recipient: '+self.members[1]['jid'])
        alice.expect('Subject (Enter keeps suggestion; fresh text replaces, 128 UTF-8 bytes): ')
        reply_subject='Re: '+self.subject
        alice.send('');alice.expect('Body (1024 UTF-8 bytes, one line): ')
        alice.send(self.reply_body);alice.expect('Type queue to persist encrypted ciphertext: ')
        alice.send('queue');alice.expect('[LOCAL INBOX]');alice.expect('[B] Back')
        alice.raw(b'b');alice.expect(MENU)
        self.conversation(alice)
        operation=next(row['operation'] for row in self.snapshot(0)['history']
                       if row['subject']==reply_subject and row['body']==self.reply_body)
        self.exchange(bob,alice,1,operation)
        require_exchange(self.snapshot(1),reply_subject,self.reply_body)
        self.menu(alice);self.menu(bob);bob.raw(b'l');bob.finish()
        return dict(received=1,replied=1,independent_recipient=1)

    def outage(self, alice):
        self.conversation(alice)
        peer=self.members[1]
        arm_brief(alice,self.members[0]['jid'],peer['jid'],peer['device'],self.identities[1])
        alice.send('exchange');alice.password(self.members[0]['password'],HOME)
        alice.expect('Brief exchange stopped.')
        alice.expect('Enter to return: ');alice.send('')
        alice.expect('[LOCAL CONVERSATION]');alice.expect('[B] Back')
        self.menu(alice)

    def close(self):
        for index,console in enumerate(self.children):
            private(self.root/('terminal-'+str(index)+'.private'),console.transcript)
            console.close()


if __name__ == '__main__':
    os.umask(0o077)
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('action', choices=('provision','start','stop'))
    action=parser.parse_args().action
    {'provision':provision,'start':start_homes,'stop':stop_homes}[action]()
