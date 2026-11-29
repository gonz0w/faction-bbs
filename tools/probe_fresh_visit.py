#!/usr/bin/env python3
"""Owned #403 actual client loop/UI/worker, simulated SSH child, actual PTY/TLS.

No real OpenSSH, VM, deployed service or native-platform qualification is claimed.
The Rust test seeds synthetic encrypted stores; private captures stay owned here.
"""
import argparse
import fcntl
import hashlib
import json
import os
from pathlib import Path
import pty
import select
import signal
import shutil
import ssl
import struct
import subprocess
import termios
import threading
import time

import probe_foreground_conversation as fixture
from probe_mail_watch import ReceiveRelay

PASS = 'owned fresh-visit checkpoint secret'
HOME = 'owned fresh-visit home secret'
BOARD = r'''import os,sys
from pathlib import Path
root=Path(sys.argv[1]);mode=sys.argv[2]
(root/'board.pid').write_text(str(os.getpid()))
incoming=(root/'board.in').open('ab',buffering=0)
outgoing=(root/'board.out').open('ab',buffering=0)
def put(data):
 if isinstance(data,str):data=data.encode()
 outgoing.write(data);os.write(1,data)
def mail(payload):return '\x1b]7770;FACTION-MAIL1;'+payload+'\x07'
def notice(payload):return '\x1b]7770;FACTION-NOTICE1;'+payload+'\x07'
state='menu';nonce=None;bound=False;sequence=0;command=bytearray();partial=bytearray();draft=bytearray();seen=set()
def menu():
 global sequence
 put('\x1b[2J\x1b[2;1HBOARD MENU\r\n')
 if bound:
  sequence+=1;put('\x1b[s\x1b[1;1H'+notice('slot;'+nonce+';'+str(sequence))+'\x1b[u')
menu()
while True:
 byte=os.read(0,1)
 if not byte:break
 incoming.write(byte)
 if command or byte==b'@':
  command.extend(byte)
  if byte!=b'\r':continue
  words=command.decode().strip().split(' ');command.clear()
  assert state in ('offer','parked') and len(words)==3
  kind,action,token=words;assert len(token)==32 and all(c in '0123456789abcdef' for c in token)
  if state=='offer':assert token not in seen;seen.add(token)
  else:assert token==nonce
  if kind=='@MAIL1' and action=='park':
   assert state=='offer';nonce=token;state='parked';put(mail('parked;'+nonce))
  else:
   assert action=='back' and kind in ('@MAIL1','@NOTICE1');nonce=token;bound=kind=='@NOTICE1';sequence=0
   if bound:assert mode!='unsupported';put(notice('bound;'+nonce))
   put(mail('returned;'+nonce));state='menu';menu()
  continue
 if state!='menu' and state not in ('game','draft'):raise ValueError('private input leaked into handoff')
 if state=='game':
  if byte==b'p':put('GAME PING\r\n')
  elif byte==b'q':state='menu';menu()
  continue
 if state=='draft':
  if byte==b'k':put('DRAFT INPUT:'+draft.decode()+'\r\n')
  elif byte==b'q':state='menu';draft.clear();menu()
  else:draft.extend(byte)
  continue
 if byte==b'm' and not partial:
  state='offer';bound=False;nonce=None;put('PRIVATE HANDOFF\r\n')
  if mode!='unsupported':put(notice('cap'))
  put(mail('offer'))
 elif byte==b'g' and not partial:state='game';put('GAME READY\r\n')
 elif byte==b'd' and not partial:state='draft';put('DRAFT READY\r\n')
 elif byte==b'x':partial.extend(byte);put('PARTIAL:x')
 elif byte==b'\r':put('\r\nPARTIAL SUBMITTED\r\n');partial.clear();menu()
 elif byte==b'?' and not partial:menu()
 else:put('BOARD KEY:'+str(byte[0])+'\r\n')
'''

class GatedRelay(ReceiveRelay):
    def __init__(self, root):
        super().__init__(root)
        self.entered = threading.Event()
        self.release = threading.Event()

    def request(self, actor, raw):
        self.entered.set()
        if not self.release.wait(5):
            raise ValueError('bounded owned home gate not released')
        return super().request(actor, raw)

class Driver:
    def __init__(self, fd):
        self.fd, self.data, self.offset = fd, bytearray(), 0

    def send(self, data):
        os.write(self.fd, data)

    def drain(self, timeout=0):
        if select.select([self.fd], [], [], timeout)[0]:
            try:
                data = os.read(self.fd, 32768)
            except OSError:
                return False
            if not data:
                return False
            self.data.extend(data)
            assert len(self.data) <= 2*1024*1024
            return True
        return False

    def wait(self, marker, timeout=5):
        marker = marker.encode() if isinstance(marker, str) else marker
        limit = time.monotonic()+timeout
        while marker not in self.data[self.offset:]:
            if time.monotonic() >= limit:
                raise AssertionError('missing owned UI marker: '+repr(marker))
            self.drain(.02)
        self.offset = self.data.index(marker, self.offset)+len(marker)

    def wait_one(self, markers, timeout=5):
        markers = [marker.encode() if isinstance(marker, str) else marker for marker in markers]
        limit = time.monotonic()+timeout
        while True:
            found = [(self.data.find(marker, self.offset), marker) for marker in markers]
            found = [(index, marker) for index, marker in found if index >= 0]
            if found:
                index, marker = min(found)
                self.offset = index+len(marker)
                return marker
            if time.monotonic() >= limit:
                raise AssertionError('missing owned UI alternatives: '+repr(markers))
            self.drain(.02)

def until(predicate, driver, timeout=3):
    limit = time.monotonic()+timeout
    while not predicate():
        if time.monotonic() >= limit:
            raise TimeoutError('owned causal checkpoint did not complete')
        driver.drain(.01)

def lock_released(root):
    with (root/'receiver/mail.lock').open('rb') as lock:
        try:
            fcntl.flock(lock, fcntl.LOCK_EX|fcntl.LOCK_NB)
            fcntl.flock(lock, fcntl.LOCK_UN)
            return True
        except BlockingIOError:
            return False

def pid_alive(pid):
    try:
        os.kill(pid, 0)
        return True
    except ProcessLookupError:
        return False

def signal_owned_group(process, signum):
    try:
        os.killpg(process.pid, signum)
    except ProcessLookupError:
        pass

def finish_owned(process, root):
    if process is None:
        return
    # EOF lets the actual Rust loop drop Remote, kill/wait its owned board child,
    # and stop/reap its worker. SIGKILL first would skip that cleanup entirely.
    if process.poll() is None:
        try:
            process.wait(timeout=3)
        except subprocess.TimeoutExpired:
            signal_owned_group(process, signal.SIGTERM)
            try:
                process.wait(timeout=1)
            except subprocess.TimeoutExpired:
                signal_owned_group(process, signal.SIGKILL); process.wait(timeout=1)
    child_file = root/'board.pid'
    if child_file.is_file():
        child_pid = int(child_file.read_text()); assert child_pid > 1
        if pid_alive(child_pid):
            # Popen created a new session for exactly this fixture subtree.
            # Refuse to signal a PID whose group no longer belongs to it.
            assert os.getpgid(child_pid) == process.pid, 'owned child changed process group'
            signal_owned_group(process, signal.SIGTERM)
            limit = time.monotonic()+1
            while pid_alive(child_pid) and time.monotonic() < limit:
                time.sleep(.01)
            if pid_alive(child_pid):
                signal_owned_group(process, signal.SIGKILL)
                limit = time.monotonic()+1
                while pid_alive(child_pid) and time.monotonic() < limit:
                    time.sleep(.01)
        assert not pid_alive(child_pid), 'owned simulated board survived teardown'

def open_mail(driver, legacy_notices=False):
    driver.send(b'm');driver.wait('LOCAL / ENCRYPTED HOME MAIL')
    if legacy_notices:
        driver.send(b'n');driver.wait('LOCAL / ENCRYPTED HOME MAIL')
        driver.wait('N turns notices off.')
    driver.send(b'o')
    driver.wait('while this board stays parked? [y/N]: ');driver.send(b'y\r')
    driver.wait('LOCAL checkpoint passphrase (hidden): ');driver.send((PASS+'\r').encode())

def cancel_gated_visit(driver, root, relay, child_pid, mode):
    # Separate cancellation acceptance: no authenticated fin is released, so the
    # canonical store must remain at its original two records. Positive receive
    # journeys below keep their original three-record assertions unchanged.
    driver.send(b'g');driver.wait('GAME READY')
    driver.send(b'p');driver.wait('GAME PING')
    driver.send(b'q');driver.wait('BOARD MENU')
    assert not relay.release.is_set() and not lock_released(root), 'worker ended before active cancellation'
    outcome = 'departure-before-fin'
    if mode=='classic':
        start=len(driver.data)
        driver.send(b'm');driver.wait('LOCAL / ENCRYPTED HOME MAIL')
        driver.send(b'o');driver.wait('while this board stays parked? [y/N]: ');driver.send(b'y\r')
        prompt=b'LOCAL checkpoint passphrase (hidden): '
        observed=driver.wait_one([prompt,b'BOARD MENU'])
        assert b'LOCAL MAIL / LOCKED' not in driver.data[start:], 'legacy notice claimed Locked while stopping'
        if observed==prompt:
            assert lock_released(root), 'fresh unlock prompt preceded actual worker vault release'
            driver.send((PASS+'\r').encode());driver.wait('[L] Lock and exit')
            driver.send(b'l');driver.wait('BOARD MENU')
            outcome='foreground-unlock-after-completion-before-fin'
        else:
            assert b'Mail unavailable until' in driver.data[start:]
            outcome='foreground-stopping-unavailable-before-fin'
        driver.send(b'?');driver.wait('BOARD MENU')
    assert int((root/'board.pid').read_text())==child_pid;os.kill(child_pid,0)
    assert not relay.release.is_set(), 'home gate released before cancellation/departure proof'
    driver.send(b'\x1dB');driver.wait('return to Boards? [y/N]: ');driver.send(b'y\r')
    return outcome

def run(args):
    root = fixture.owned_root(args.owned_root)
    mode = args.mode
    cancel = bool(getattr(args, 'cancel_before_fin', False))
    if cancel and mode not in ('classic','unicode'):
        raise ValueError('only the two explicit cancellation journeys are selected')
    flow = 'receive-positive'
    relay = GatedRelay(root)
    relay.message(0, (root/'bootstrap.xml').read_bytes())
    relay.message(1, (root/'reply.xml').read_bytes())
    relay.message(0, (root/'fresh.xml').read_bytes())
    relay.receiving = True
    initial_messages = len(relay.messages)
    cert = root/'cert';cert.mkdir(mode=0o700)
    openssl = '/opt/homebrew/opt/openssl@3/bin/openssl'
    if not Path(openssl).is_file():
        openssl = shutil.which('openssl')
    pair, ca = fixture.certificates(cert, 'away.test', openssl)
    peer = fixture.LiveHome(root, 1, relay, pair, HOME)
    pin = hashlib.sha256(ssl.PEM_cert_to_DER_cert(pair[0].read_text())).hexdigest()
    config = root/'receiver.toml'
    config.write_text('version=1\naccount="bob@away.test"\nendpoint="127.0.0.1:'+str(peer.port)+'"\ndomain="away.test"\nca='+json.dumps(str(ca))+'\npin="'+pin+'"\n')
    config.chmod(0o600)
    (root/'board.py').write_text(BOARD);(root/'board.py').chmod(0o600)
    before = hashlib.sha256((root/'receiver/mail.fkv').read_bytes()).hexdigest()
    master, slave = pty.openpty()
    fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack('HHHH',24,80 if mode=='unicode' else 40,0,0))
    environment = os.environ.copy()
    environment.update(FACTION403_OWNED_ROOT=str(root), FACTION403_MODE=mode)
    environment.pop('FACTION403_CANCEL_BEFORE_FIN',None)
    if cancel:environment['FACTION403_CANCEL_BEFORE_FIN']='1'
    process = None;driver = Driver(master)
    try:
        process = subprocess.Popen([str(args.test_executable),'--exact','fresh_visit_tests::fresh_same_child_pty_tls','--nocapture','--test-threads=1'],stdin=slave,stdout=slave,stderr=slave,env=environment,close_fds=True,start_new_session=True)
        os.close(slave);slave=None
        driver.wait('BOARD MENU')
        child_pid = int((root/'board.pid').read_text()); assert child_pid > 1
        open_mail(driver, legacy_notices=mode=='classic')
        if mode in ('unsupported','default'):
            if mode=='unsupported':
                driver.wait('does not support negotiated notices.');driver.send(b'z')
            else:
                driver.wait('[L] Lock and exit');assert b'[Z] Start fresh checks' not in driver.data
            driver.send(b'l');driver.wait('BOARD MENU')
            assert peer.connections==0
        else:
            driver.wait('[Z] Start fresh checks');driver.send(b'z')
            driver.wait('Type start for 120-second fresh checks: ');driver.send(b'start\r')
            driver.wait('Fresh worker checkpoint passphrase (hidden): ')
            driver.send((('wrong fresh worker secret' if mode=='admission-failure' else PASS)+'\r').encode())
            driver.wait('Fresh home password (hidden): ');driver.send((HOME+'\r').encode())
            driver.wait('BOARD MENU')
            if mode!='admission-failure':
                until(relay.entered.is_set,driver)
            else:
                assert peer.connections==0
            if cancel:
                flow=cancel_gated_visit(driver,root,relay,child_pid,mode)
            else:
                if mode=='classic':
                    start=len(driver.data)
                    driver.send(b'm');driver.wait('LOCAL / ENCRYPTED HOME MAIL')
                    driver.send(b'b');driver.wait('BOARD MENU')
                    assert b'LOCAL MAIL / LOCKED' not in driver.data[start:], 'legacy notice claimed Locked while the gated worker was alive'
                driver.send(b'g');driver.wait('GAME READY');start=len(driver.data)
                driver.send(b'p');driver.wait('GAME PING');assert b'LOCAL MAIL:' not in driver.data[start:]
                assert not relay.release.is_set()
                assert int((root/'board.pid').read_text())==child_pid;os.kill(child_pid,0)
                driver.send(b'q');driver.wait('BOARD MENU')
                driver.send(b'd');driver.wait('DRAFT READY');start=len(driver.data)
                driver.send(b'draft-piecek');driver.wait('DRAFT INPUT:draft-piece');assert b'LOCAL MAIL:' not in driver.data[start:]
                driver.send(b'q');driver.wait('BOARD MENU')
                driver.send(b'x');driver.wait('PARTIAL:x');start=len(driver.data)
                relay.release.set()
                if mode!='admission-failure':
                    until(lambda:len(relay.queries)==1 and peer.channel is None,driver)
                assert b'LOCAL MAIL:' not in driver.data[start:]
                driver.send(b'\r');driver.wait('BOARD MENU')
                if mode!='admission-failure':
                    driver.wait('LOCAL MAIL: newly retained here.')
                    driver.drain(0);start=len(driver.data);driver.send(b'\x1dN')
                    until(lambda:lock_released(root),driver);driver.drain(0)
                    assert driver.data[start:]==b'', 'Stop chord wrote TTY or reached board'
                open_mail(driver)
                driver.wait('[L] Lock and exit');driver.send(b'l');driver.wait('BOARD MENU')
        if not cancel:
            driver.send(b'\x1dB');driver.wait('return to Boards? [y/N]: ');driver.send(b'y\r')
        until(lambda:process.poll() is not None,driver)
        assert process.returncode==0
        until(lambda:not pid_alive(child_pid),driver)
        assert (root/'canonical-after.json').is_file()
        if cancel:
            assert not relay.release.is_set() and not relay.queries
            assert lock_released(root), 'worker vault remained owned after departure completion'
            assert hashlib.sha256((root/'receiver/mail.fkv').read_bytes()).hexdigest()==before
            # The client has already exited/reaped and unlocked canonically.
            # Close this deliberately gated home without treating its expected
            # post-cancellation write/close as a new protocol test failure.
            peer.stop.set();relay.release.set();peer.close()
        assert peer.failure is None,peer.failure
        if mode in ('classic','unicode'):
            if cancel:
                assert peer.connections==peer.authenticated==1
            else:
                assert peer.connections==peer.authenticated==1 and len(relay.queries)==1
        else:
            assert peer.connections==peer.authenticated==0
            assert hashlib.sha256((root/'receiver/mail.fkv').read_bytes()).hexdigest()==before
        assert len(relay.messages)==initial_messages
        board=(root/'board.in').read_bytes()+(root/'board.out').read_bytes()+(root/'board.stderr').read_bytes()
        for marker in [PASS,HOME,'wrong fresh worker secret','start','private fresh body','owned fresh arrival','alice@home.test','bob@away.test']:
            assert marker.encode() not in board,'private marker reached board'
        assert PASS.encode() not in driver.data and HOME.encode() not in driver.data
        commands=(root/'board.in').read_bytes()
        if mode in ('unsupported','default'):
            assert b'@NOTICE1' not in commands
        else:
            expected_returns=(2 if mode=='classic' else 1) if cancel else (3 if mode=='classic' else 2)
            assert commands.count(b'@NOTICE1 back ')==expected_returns,'presentation negotiation reflected private Start consent'
            assert b'\x1dN' not in commands
        result=dict(result='pass',mode=mode,flow=flow,cancel_before_fin=cancel,simulated_ssh_child=True,actual_pty=True,actual_tls=mode in ('classic','unicode'),same_child_until_departure=True,simulated_child_reaped=True,board_marker_before_home_gate_release=mode not in ('unsupported','default'),no_private_board_markers=True,canonical_state_checked=True,worker_reaped_before_manual_unlock=True)
        (root/'result.json').write_text(json.dumps(result,indent=2)+'\n')
    finally:
        relay.release.set()
        if process is not None and process.poll() is None:
            os.close(master);master=None
        try:
            finish_owned(process, root)
        finally:
            try:
                peer.close()
            finally:
                if slave is not None:os.close(slave)
                if master is not None:os.close(master)
                (root/'terminal.private').write_bytes(driver.data)
        assert not peer.thread.is_alive() and (process is None or process.poll() is not None)

if __name__=='__main__':
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--owned-root',type=Path,required=True)
    parser.add_argument('--test-executable',type=Path,required=True)
    parser.add_argument('--mode',choices=['classic','unicode','admission-failure','unsupported','default'],required=True)
    parser.add_argument('--cancel-before-fin',action='store_true',help='separate two-case active cancellation phase; never reduces positive receive expectations')
    run(parser.parse_args())
