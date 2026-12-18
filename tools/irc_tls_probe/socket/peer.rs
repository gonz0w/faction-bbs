//! Disposable fixture only: a separate peer thread is never a client helper.
use super::*;
use openssl::ssl::SslFiletype;
use std::{
    net::TcpListener,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
};
pub enum Mode {
    Echo,
    Burst(Vec<u8>),
    Hold,
    Stall,
    Drop,
}
pub struct Peer {
    pub addr: SocketAddr,
    stop: Arc<AtomicBool>,
    join: Option<JoinHandle<Vec<u8>>>,
}
impl Peer {
    pub fn new(mode: Mode) -> Self {
        // TLS/file preparation occurs before the fixture thread and client clock.
        let mut b = base().unwrap();
        b.set_certificate_file(path("server.pem"), SslFiletype::PEM)
            .unwrap();
        b.set_private_key_file(path("key.pem"), SslFiletype::PEM)
            .unwrap();
        b.check_private_key().unwrap();
        let context = b.build();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let addr = listener.local_addr().unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let join = thread::spawn(move || {
            let start = Instant::now();
            let mut seen = Vec::new();
            let alive =
                || !flag.load(Ordering::Relaxed) && start.elapsed() < Duration::from_secs(8);
            let socket = loop {
                if !alive() {
                    return seen;
                }
                match listener.accept() {
                    Ok((s, _)) => break s,
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(1))
                    }
                    Err(e) => panic!("accept: {e}"),
                }
            };
            socket.set_nonblocking(true).unwrap();
            if matches!(mode, Mode::Stall) {
                while alive() {
                    thread::sleep(Duration::from_millis(2));
                }
                return seen;
            }
            let mut ssl = Ssl::new(&context).unwrap();
            ssl.set_accept_state();
            let mut stream = SslStream::new(ssl, socket).unwrap();
            while alive() {
                match stream.do_handshake() {
                    Ok(()) => break,
                    Err(e)
                        if e.code() == ErrorCode::WANT_READ
                            || e.code() == ErrorCode::WANT_WRITE =>
                    {
                        thread::sleep(Duration::from_millis(1))
                    }
                    Err(_) => return seen,
                }
            }
            if matches!(mode, Mode::Drop) {
                let _ = stream.get_ref().shutdown(std::net::Shutdown::Both);
                return seen;
            }
            let mut outgoing = match &mode {
                Mode::Burst(b) => b.clone(),
                _ => Vec::new(),
            };
            let mut offset = 0;
            let mut responded = false;
            while alive() {
                if offset < outgoing.len() {
                    match stream.ssl_write(&outgoing[offset..]) {
                        Ok(n) => offset += n,
                        Err(e)
                            if e.code() == ErrorCode::WANT_READ
                                || e.code() == ErrorCode::WANT_WRITE =>
                        {
                            ()
                        }
                        Err(_) => break,
                    }
                }
                let mut buffer = [0; 512];
                match stream.ssl_read(&mut buffer) {
                    Ok(0) => break,
                    Ok(n) => {
                        assert!(seen.len() + n <= 8192);
                        seen.extend_from_slice(&buffer[..n]);
                        if matches!(mode, Mode::Echo)
                            && !responded
                            && seen.len() >= REGISTRATION.len()
                        {
                            outgoing = b":fixture 001 probe :ok\r\n".to_vec();
                            offset = 0;
                            responded = true;
                        }
                    }
                    Err(e)
                        if e.code() == ErrorCode::WANT_READ
                            || e.code() == ErrorCode::WANT_WRITE =>
                    {
                        ()
                    }
                    Err(_) => break,
                }
                thread::sleep(Duration::from_millis(1));
            }
            seen
        });
        Self {
            addr,
            stop,
            join: Some(join),
        }
    }
    pub fn finish(mut self) -> Vec<u8> {
        self.stop.store(true, Ordering::Relaxed);
        self.join.take().unwrap().join().expect("fixture thread")
    }
}
impl Drop for Peer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}
