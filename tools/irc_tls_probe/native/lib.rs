//! Isolated #485 native qualification harness. Never linked into a service.
//! The runner selects the reviewed locked crate graph and guest native library.
//! No socket, helper, clock sleep, resolver, application FFI or ambient trust.
#![cfg(test)]

use openssl::ssl::{
    ErrorCode, Ssl, SslContextBuilder, SslFiletype, SslMethod, SslSessionCacheMode, SslStream,
    SslVerifyMode, SslVersion,
};
use openssl::x509::{X509, store::X509StoreBuilder};
use std::io::{self, Read, Write};
use std::time::Instant;

pub mod controlled;
use controlled::{
    DEADLINE_MS, Interest, Memory, Ready, STORAGE_LIMIT, SubmitError, TURN_BYTES, Turn, WRITE_LIMIT,
};
pub const CERT_LIST_LIMIT: usize = 102400; // OpenSSL default; no safe binding setter.
const INPUT_LIMIT: usize = 8703;
fn ready() -> Ready {
    Ready {
        read: true,
        write: true,
    }
}
fn fixture(name: &str) -> Vec<u8> {
    std::fs::read(
        std::path::PathBuf::from(
            std::env::var_os("IRC_TLS_FIXTURES").expect("IRC_TLS_FIXTURES required"),
        )
        .join(name),
    )
    .expect("synthetic fixture")
}
fn path(name: &str) -> std::path::PathBuf {
    std::path::PathBuf::from(
        std::env::var_os("IRC_TLS_FIXTURES").expect("IRC_TLS_FIXTURES required"),
    )
    .join(name)
}

/// Memory retains its combined allowance. These additional turn quotas force
/// real short native BIO transfers, rather than a synthetic WANT oracle.
struct Wire {
    memory: Memory,
    read_cap: usize,
    write_cap: usize,
    read_left: usize,
    write_left: usize,
    partial_reads: u64,
    partial_writes: u64,
}
impl Wire {
    fn new() -> Self {
        Self {
            memory: Memory::new(),
            read_cap: usize::MAX,
            write_cap: usize::MAX,
            read_left: usize::MAX,
            write_left: usize::MAX,
            partial_reads: 0,
            partial_writes: 0,
        }
    }
    fn configure(&mut self, r: Ready, read: usize, write: usize) {
        self.memory.configure(r, read, write);
        self.read_cap = read;
        self.write_cap = write;
    }
    fn begin_turn(&mut self) {
        self.memory.begin_turn();
        self.read_left = self.read_cap;
        self.write_left = self.write_cap;
    }
    fn used(&self) -> usize {
        self.memory.used()
    }
    fn drain(&mut self, b: &mut [u8]) -> usize {
        self.memory.drain(b)
    }
}
impl Read for Wire {
    fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
        if b.is_empty() {
            return Ok(0);
        }
        let cap = b.len().min(self.read_left);
        if cap == 0 {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        let n = self.memory.read(&mut b[..cap])?;
        self.read_left -= n;
        if n < b.len() {
            self.partial_reads += 1;
        }
        Ok(n)
    }
}
impl Write for Wire {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        if b.is_empty() {
            return Ok(0);
        }
        let cap = b.len().min(self.write_left);
        if cap == 0 {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        let n = self.memory.write(&b[..cap])?;
        self.write_left -= n;
        if n < b.len() {
            self.partial_writes += 1;
        }
        Ok(n)
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[derive(Debug, Default)]
struct Metrics {
    turns: u64,
    calls: u64,
    max_bytes: usize,
    max_stored: usize,
    max_pending: usize,
    max_native_ns: u128,
    application_written: usize,
    write_wants: u64,
    partial_reads: u64,
    partial_writes: u64,
}
struct Endpoint {
    stream: SslStream<Wire>,
    authenticated: bool,
    closed: bool,
    interest: Interest,
    pending: Box<[u8; WRITE_LIMIT]>,
    length: usize,
    offset: usize,
    read_retry: bool,
    submitted: u64,
    connected: u64,
    received: Vec<u8>,
    failure: Option<String>,
    metrics: Metrics,
}
impl Endpoint {
    fn new(stream: SslStream<Wire>) -> Self {
        Self {
            stream,
            authenticated: false,
            closed: false,
            interest: Interest::Either,
            pending: Box::new([0; WRITE_LIMIT]),
            length: 0,
            offset: 0,
            read_retry: false,
            submitted: 0,
            connected: 0,
            received: Vec::with_capacity(INPUT_LIMIT),
            failure: None,
            metrics: Metrics::default(),
        }
    }
    fn pending_len(&self) -> usize {
        self.length - self.offset
    }
    fn submit(&mut self, now: u64, b: &[u8]) -> Result<(), SubmitError> {
        if self.closed {
            return Err(SubmitError::Closed);
        }
        if !self.authenticated {
            return Err(SubmitError::Unauthenticated);
        }
        if self.length != 0 {
            return Err(SubmitError::Busy);
        }
        if b.is_empty() || b.len() > WRITE_LIMIT {
            return Err(SubmitError::Size);
        }
        self.pending[..b.len()].copy_from_slice(b);
        self.length = b.len();
        self.submitted = now;
        self.metrics.max_pending = self.metrics.max_pending.max(b.len());
        if !self.read_retry {
            self.interest = Interest::Either;
        }
        Ok(())
    }
    fn close(&mut self, reason: String) -> Turn {
        self.closed = true;
        self.failure.get_or_insert(reason);
        self.pending.fill(0);
        self.length = 0;
        self.offset = 0;
        Turn::Closed
    }
    /// Exactly one native operation when eligible; callers supply monotonic ms.
    /// WANT writes preserve the boxed address, slice length, bytes and deadline.
    fn turn(
        &mut self,
        now: u64,
        readiness: Ready,
        authority: bool,
        cancel: bool,
        read_cap: usize,
        write_cap: usize,
    ) -> Turn {
        if self.closed {
            return Turn::Closed;
        }
        let stop = if cancel {
            Some("cancelled")
        } else if !authority {
            Some("invalidated")
        } else if !self.authenticated && now.saturating_sub(self.connected) >= DEADLINE_MS {
            Some("connection deadline")
        } else if self.length != 0 && now.saturating_sub(self.submitted) >= DEADLINE_MS {
            Some("write deadline")
        } else {
            None
        };
        if let Some(s) = stop {
            return self.close(s.to_owned());
        }
        let eligible = match self.interest {
            Interest::Read => readiness.read,
            Interest::Write => readiness.write,
            Interest::Either => readiness.read || readiness.write,
        };
        if !eligible {
            return Turn::Waiting;
        }
        self.stream
            .get_mut()
            .configure(readiness, read_cap, write_cap);
        self.stream.get_mut().begin_turn();
        self.metrics.turns += 1;
        let writing = self.authenticated && self.length != 0 && !self.read_retry;
        let mut read_buffer = [0; WRITE_LIMIT];
        let start = Instant::now();
        let result = if !self.authenticated {
            self.stream.do_handshake().map(|()| 0)
        } else if writing {
            self.stream
                .ssl_write(&self.pending[self.offset..self.length])
        } else {
            self.stream.ssl_read(&mut read_buffer)
        };
        self.metrics.max_native_ns = self.metrics.max_native_ns.max(start.elapsed().as_nanos());
        self.metrics.calls += 1;
        let wire = self.stream.get_mut();
        self.metrics.max_bytes = self.metrics.max_bytes.max(wire.used());
        self.metrics.max_stored = self.metrics.max_stored.max(wire.memory.stored());
        self.metrics.partial_reads = wire.partial_reads;
        self.metrics.partial_writes = wire.partial_writes;
        assert!(wire.used() <= TURN_BYTES);
        match result {
            Ok(_) if !self.authenticated => {
                // Client verification is configured before creating the stream.
                if self.stream.ssl().verify_result() != openssl::x509::X509VerifyResult::OK {
                    return self.close("verification failed".into());
                }
                self.authenticated = true;
                self.interest = Interest::Either;
            }
            Ok(0) => return self.close("TLS EOF".into()),
            Ok(n) => {
                self.read_retry = false;
                if writing {
                    self.metrics.application_written += n;
                    self.offset += n;
                    if self.offset == self.length {
                        self.pending.fill(0);
                        self.offset = 0;
                        self.length = 0;
                    }
                } else {
                    if n > INPUT_LIMIT - self.received.len() {
                        return self.close("input bound".into());
                    }
                    self.received.extend_from_slice(&read_buffer[..n]);
                }
                self.interest = Interest::Either;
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
                    && (self.read_retry || self.interest == Interest::Write)
                {
                    self.read_retry = true;
                }
            }
            Err(e) => return self.close(e.to_string()),
        }
        Turn::Advanced
    }
}

struct Pair {
    client: Endpoint,
    server: Endpoint,
}
impl Pair {
    fn new(ca: &str, dns: &str, cert: &str) -> Result<Self, Box<dyn std::error::Error>> {
        fn base() -> Result<SslContextBuilder, openssl::error::ErrorStack> {
            let mut b = SslContextBuilder::new(SslMethod::tls())?;
            b.set_min_proto_version(Some(SslVersion::TLS1_3))?;
            b.set_max_proto_version(Some(SslVersion::TLS1_3))?;
            b.set_session_cache_mode(SslSessionCacheMode::OFF);
            b.set_max_early_data(0)?;
            b.set_num_tickets(0)?;
            b.set_read_ahead(false);
            Ok(b)
        }
        let mut client = base()?;
        let mut store = X509StoreBuilder::new()?;
        store.add_cert(X509::from_pem(&fixture(ca))?)?;
        client.set_verify_cert_store(store.build())?;
        client.set_verify(SslVerifyMode::PEER);
        client.set_verify_depth(4);
        let mut ssl = Ssl::new(&client.build())?;
        ssl.set_hostname(dns)?;
        ssl.param_mut().set_host(dns)?;
        ssl.set_connect_state();
        let client = Endpoint::new(SslStream::new(ssl, Wire::new())?);
        let mut server = base()?;
        server.set_certificate_file(path(cert), SslFiletype::PEM)?;
        server.set_private_key_file(path("key.pem"), SslFiletype::PEM)?;
        server.check_private_key()?;
        let mut ssl = Ssl::new(&server.build())?;
        ssl.set_accept_state();
        let server = Endpoint::new(SslStream::new(ssl, Wire::new())?);
        Ok(Self { client, server })
    }
    fn cycle(&mut self, now: u64, read: usize, write: usize) {
        self.client.turn(now, ready(), true, false, read, write);
        Self::transfer(&mut self.client, &mut self.server);
        self.server.turn(now, ready(), true, false, read, write);
        Self::transfer(&mut self.server, &mut self.client);
    }
    fn transfer(from: &mut Endpoint, to: &mut Endpoint) {
        let mut buffer = [0; TURN_BYTES];
        let room = (STORAGE_LIMIT - to.stream.get_mut().memory.stored()).min(buffer.len());
        let n = from.stream.get_mut().drain(&mut buffer[..room]);
        to.stream
            .get_mut()
            .memory
            .feed(&buffer[..n])
            .expect("bounded bridge");
    }
}

#[cfg(test)]
mod tests;
