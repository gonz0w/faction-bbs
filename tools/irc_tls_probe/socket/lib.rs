//! Isolated #489 socket experiment; outside the product graph. No resolver or client helper.
#![cfg(test)]
use openssl::ssl::{
    ErrorCode, Ssl, SslContextBuilder, SslMethod, SslOptions, SslSessionCacheMode, SslStream,
    SslVerifyMode, SslVersion,
};
use openssl::x509::{X509, X509VerifyResult, store::X509StoreBuilder};
use rustix::{
    event::{PollFd, PollFlags, Timespec, poll},
    net::{self, AddressFamily, SocketFlags, SocketType},
};
use std::{
    io::{self, Read, Write},
    net::{SocketAddr, TcpStream},
    time::{Duration, Instant},
};
mod local;
mod peer;
mod tests;
const TURN_BYTES: usize = 4096;
const INPUT_LIMIT: usize = 8703;
const WRITE_LIMIT: usize = 512;
const REGISTRATION: &[u8] = b"CAP LS 302\r\nNICK probe\r\nUSER probe 0 * :synthetic\r\n";
fn path(name: &str) -> std::path::PathBuf {
    std::path::PathBuf::from(std::env::var_os("IRC_TLS_FIXTURES").expect("guest fixtures required"))
        .join(name)
}
fn base() -> Result<SslContextBuilder, openssl::error::ErrorStack> {
    let mut b = SslContextBuilder::new(SslMethod::tls())?;
    b.set_min_proto_version(Some(SslVersion::TLS1_3))?;
    b.set_max_proto_version(Some(SslVersion::TLS1_3))?;
    b.set_session_cache_mode(SslSessionCacheMode::OFF);
    b.set_options(SslOptions::NO_TICKET);
    b.set_max_early_data(0)?;
    b.set_num_tickets(0)?;
    b.set_read_ahead(false);
    Ok(b)
}
#[derive(Clone, Copy)]
struct Ready {
    read: bool,
    write: bool,
}
impl Ready {
    fn both() -> Self {
        Self {
            read: true,
            write: true,
        }
    }
}
#[derive(Clone, Copy)]
enum Interest {
    Read,
    Write,
    Either,
}
#[derive(Debug, PartialEq, Eq)]
enum SubmitError {
    Closed,
    Unauthenticated,
    Busy,
    Size,
}
#[derive(Default, Debug)]
struct Metrics {
    calls: u64,
    connect_calls: u64,
    max_bytes: usize,
    max_native_ns: u128,
    application_written: usize,
    partial_writes: u64,
    write_wants: u64,
    pending_reads: u64,
    eagain: u64,
    frames: u64,
}
struct Wire {
    socket: TcpStream,
    used: usize,
    read_left: usize,
    write_left: usize,
    partial_writes: u64,
    eagain: u64,
}
impl Wire {
    fn socket(&self) -> &TcpStream {
        &self.socket
    }
    fn begin(&mut self, read: usize, write: usize) {
        self.used = 0;
        self.read_left = read;
        self.write_left = write;
    }
}
impl Read for Wire {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let cap = buf.len().min(TURN_BYTES - self.used).min(self.read_left);
        if cap == 0 {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        let result = self.socket.read(&mut buf[..cap]);
        match result {
            Ok(n) => {
                self.used += n;
                self.read_left -= n;
            }
            Err(ref e) if e.kind() == io::ErrorKind::WouldBlock => self.eagain += 1,
            _ => (),
        };
        result
    }
}
impl Write for Wire {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let cap = buf.len().min(TURN_BYTES - self.used).min(self.write_left);
        if cap == 0 {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        let result = self.socket.write(&buf[..cap]);
        match result {
            Ok(n) => {
                self.used += n;
                self.write_left -= n;
                if n < buf.len() {
                    self.partial_writes += 1;
                }
            }
            Err(ref e) if e.kind() == io::ErrorKind::WouldBlock => self.eagain += 1,
            _ => (),
        };
        result
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
struct Endpoint {
    stream: SslStream<Wire>,
    connect_checked: bool,
    authenticated: bool,
    closed: bool,
    interest: Interest,
    connected: u64,
    submitted: u64,
    pending: Box<[u8; WRITE_LIMIT]>,
    length: usize,
    offset: usize,
    read_retry: bool,
    read_buffer: Box<[u8; WRITE_LIMIT]>,
    received: Vec<u8>,
    frame: Option<Vec<u8>>,
    frame_started: Option<u64>,
    failure: Option<&'static str>,
    read_cap: usize,
    write_cap: usize,
    metrics: Metrics,
}
impl Endpoint {
    fn new(
        address: SocketAddr,
        ca: &str,
        dns: &str,
        now: u64,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        if !address.ip().is_loopback() || !address.is_ipv4() {
            return Err("numeric IPv4 loopback only".into());
        }
        let mut b = base()?;
        let mut store = X509StoreBuilder::new()?;
        store.add_cert(X509::from_pem(&std::fs::read(path(ca))?)?)?;
        b.set_verify_cert_store(store.build())?;
        b.set_verify(SslVerifyMode::PEER);
        b.set_verify_depth(4);
        let mut ssl = Ssl::new(&b.build())?;
        ssl.set_hostname(dns)?;
        ssl.param_mut().set_host(dns)?;
        ssl.set_connect_state();
        #[cfg(any(target_os = "linux", target_os = "netbsd"))]
        let flags = SocketFlags::CLOEXEC | SocketFlags::NONBLOCK;
        #[cfg(not(any(target_os = "linux", target_os = "netbsd")))]
        let flags = SocketFlags::empty();
        let fd = net::socket_with(
            AddressFamily::INET,
            SocketType::STREAM,
            flags,
            Some(net::ipproto::TCP),
        )?;
        #[cfg(not(any(target_os = "linux", target_os = "netbsd")))]
        {
            rustix::io::fcntl_setfd(&fd, rustix::io::FdFlags::CLOEXEC)?;
            rustix::fs::fcntl_setfl(&fd, rustix::fs::OFlags::NONBLOCK)?;
        }
        match net::connect(&fd, &address) {
            Ok(()) => (),
            Err(e) if e == rustix::io::Errno::INPROGRESS || e == rustix::io::Errno::INTR => (),
            Err(e) => return Err(e.into()),
        }
        let socket = TcpStream::from(fd);
        let stream = SslStream::new(
            ssl,
            Wire {
                socket,
                used: 0,
                read_left: 0,
                write_left: 0,
                partial_writes: 0,
                eagain: 0,
            },
        )?;
        Ok(Self {
            stream,
            connect_checked: false,
            authenticated: false,
            closed: false,
            interest: Interest::Write,
            connected: now,
            submitted: 0,
            pending: Box::new([0; WRITE_LIMIT]),
            length: 0,
            offset: 0,
            read_retry: false,
            read_buffer: Box::new([0; WRITE_LIMIT]),
            received: Vec::with_capacity(INPUT_LIMIT),
            frame: None,
            frame_started: None,
            failure: None,
            read_cap: TURN_BYTES,
            write_cap: TURN_BYTES,
            metrics: Metrics {
                connect_calls: 1,
                ..Metrics::default()
            },
        })
    }
    fn submit(&mut self, now: u64, bytes: &[u8]) -> Result<(), SubmitError> {
        if self.closed {
            return Err(SubmitError::Closed);
        }
        if !self.authenticated {
            return Err(SubmitError::Unauthenticated);
        }
        if self.length != 0 {
            return Err(SubmitError::Busy);
        }
        if bytes.is_empty() || bytes.len() > WRITE_LIMIT {
            return Err(SubmitError::Size);
        }
        self.pending[..bytes.len()].copy_from_slice(bytes);
        self.length = bytes.len();
        self.submitted = now;
        if !self.read_retry {
            self.interest = Interest::Either;
        }
        Ok(())
    }
    fn take_frame(&mut self) -> Option<Vec<u8>> {
        let frame = self.frame.take();
        if self.received.is_empty() {
            self.frame_started = None;
        }
        frame
    }
    fn close(&mut self, reason: &'static str) {
        self.closed = true;
        self.failure.get_or_insert(reason);
        self.pending.fill(0);
        self.length = 0;
        self.offset = 0;
        self.received.fill(0);
        self.received.clear();
        self.frame = None;
        let _ = self
            .stream
            .get_ref()
            .socket
            .shutdown(std::net::Shutdown::Both);
    }
    fn poll(&self, timeout: Duration) -> io::Result<Ready> {
        self.poll_with(timeout, None).map(|(link, _)| link)
    }
    fn poll_with(
        &self,
        timeout: Duration,
        sessions: Option<&local::Sessions>,
    ) -> io::Result<(Ready, [PollFlags; 2])> {
        // A full delivery slot cannot consume any socket event, even HUP.
        // Leave it out of the poll set until taken or expired by turn().
        let parked = self.frame.is_some();
        let immediate = self.authenticated
            && !parked
            && ((self.length == 0 && self.stream.ssl().pending() > 0)
                || self.received.windows(2).any(|w| w == b"\r\n"));
        let flags = if !self.connect_checked {
            PollFlags::OUT
        } else {
            match self.interest {
                Interest::Read => PollFlags::IN,
                Interest::Write => PollFlags::OUT,
                Interest::Either if !self.authenticated || self.length > 0 => {
                    PollFlags::IN | PollFlags::OUT
                }
                Interest::Either => PollFlags::IN,
            }
        };
        let mut fds = Vec::with_capacity(3);
        if let Some(local) = sessions {
            fds.extend(local.interests());
        }
        let client = fds.len();
        if !parked {
            fds.push(PollFd::new(self.stream.get_ref().socket(), flags));
        }
        let timeout = Timespec::try_from(if immediate { Duration::ZERO } else { timeout }).unwrap();
        match poll(&mut fds, Some(&timeout)) {
            Ok(_) => (),
            Err(e) if e == rustix::io::Errno::INTR => {
                return Ok((
                    Ready {
                        read: false,
                        write: false,
                    },
                    [PollFlags::empty(); 2],
                ));
            }
            Err(e) => return Err(e.into()),
        }
        let mut local = [PollFlags::empty(); 2];
        for (slot, fd) in local.iter_mut().zip(&fds[..client]) {
            *slot = fd.revents();
        }
        let events = fds.get(client).map_or(PollFlags::empty(), PollFd::revents);
        let error = events.intersects(PollFlags::ERR | PollFlags::HUP | PollFlags::NVAL);
        Ok((
            Ready {
                read: events.contains(PollFlags::IN) || error || immediate,
                write: events.contains(PollFlags::OUT) || error,
            },
            local,
        ))
    }
    fn turn(&mut self, now: u64, ready: Ready, authority: bool, cancel: bool) {
        if self.closed {
            return;
        }
        if cancel || !authority {
            self.close("invalidated");
            return;
        }
        if !self.authenticated && now.saturating_sub(self.connected) >= 5000 {
            self.close("connection deadline");
            return;
        }
        if self.length > 0 && now.saturating_sub(self.submitted) >= 5000 {
            self.close("write deadline");
            return;
        }
        if self.frame_started.is_some_and(|t| {
            now.saturating_sub(t) >= if self.frame.is_some() { 30000 } else { 5000 }
        }) {
            self.close("frame deadline");
            return;
        }
        if !self.connect_checked {
            if !ready.write {
                return;
            }
            match net::sockopt::socket_error(self.stream.get_ref().socket()) {
                Ok(Ok(())) => self.connect_checked = true,
                _ => {
                    self.close("connect error");
                    return;
                }
            }
            self.interest = Interest::Either;
            // Connect completion consumes this turn; no TLS call in it.
            return;
        }
        if self.authenticated && self.frame.is_none() {
            if let Some(end) = self.received.windows(2).position(|w| w == b"\r\n") {
                self.frame = Some(self.received.drain(..end + 2).collect());
                self.metrics.frames += 1;
                return;
            }
            if self.received.len() == INPUT_LIMIT {
                self.close("input bound");
                return;
            }
        }
        if self.frame.is_some() {
            return;
        }
        let pending_read =
            self.authenticated && self.length == 0 && self.stream.ssl().pending() > 0;
        let eligible = pending_read
            || match self.interest {
                Interest::Read => ready.read,
                Interest::Write => ready.write,
                Interest::Either => ready.read || ready.write,
            };
        if !eligible {
            return;
        }
        if pending_read {
            self.metrics.pending_reads += 1;
        }
        self.stream.get_mut().begin(self.read_cap, self.write_cap);
        let writing = self.authenticated && self.length > 0 && !self.read_retry;
        let start = Instant::now();
        let result = if !self.authenticated {
            self.stream.do_handshake().map(|()| 0)
        } else if writing {
            self.stream
                .ssl_write(&self.pending[self.offset..self.length])
        } else {
            self.stream.ssl_read(
                &mut self.read_buffer[..WRITE_LIMIT.min(INPUT_LIMIT - self.received.len())],
            )
        };
        self.metrics.calls += 1;
        self.metrics.max_native_ns = self.metrics.max_native_ns.max(start.elapsed().as_nanos());
        self.metrics.max_bytes = self.metrics.max_bytes.max(self.stream.get_ref().used);
        self.metrics.partial_writes = self.stream.get_ref().partial_writes;
        self.metrics.eagain = self.stream.get_ref().eagain;
        match result {
            Ok(_) if !self.authenticated => {
                if self.stream.ssl().verify_result() != X509VerifyResult::OK
                    || self.stream.ssl().version_str() != "TLSv1.3"
                {
                    self.close("verification");
                    return;
                }
                self.authenticated = true;
                self.interest = Interest::Read;
            }
            Ok(0) => self.close("TLS EOF"),
            Ok(n) => {
                self.read_retry = false;
                if writing {
                    self.offset += n;
                    self.metrics.application_written += n;
                    if self.offset == self.length {
                        self.pending.fill(0);
                        self.offset = 0;
                        self.length = 0;
                    }
                } else {
                    if n > INPUT_LIMIT - self.received.len() {
                        self.close("input bound");
                        return;
                    }
                    self.frame_started.get_or_insert(now);
                    self.received.extend_from_slice(&self.read_buffer[..n]);
                }
                self.interest = if self.length > 0 {
                    Interest::Either
                } else {
                    Interest::Read
                };
            }
            Err(e) if e.code() == ErrorCode::WANT_READ || e.code() == ErrorCode::WANT_WRITE => {
                self.interest = if e.code() == ErrorCode::WANT_READ {
                    Interest::Read
                } else {
                    Interest::Write
                };
                if writing {
                    self.metrics.write_wants += 1;
                } else if self.authenticated
                    && (self.read_retry || matches!(self.interest, Interest::Write))
                {
                    self.read_retry = true;
                }
            }
            Err(_) => self.close("TLS failure"),
        }
    }
}
