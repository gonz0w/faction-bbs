//! Controlled scheduling fixture for #487, independent of native TLS.
//!
//! Build: `rustc +1.96.0 --edition=2024 -D warnings --test tools/irc_tls_probe/mod.rs`.
//! `Memory` implements Read + Write and can be reused by a later qualified binding.
//! `Driver` injects exactly one synthetic operation per eligible turn; it neither
//! authenticates a peer nor proves TLS CPU, allocation, certificate or I/O behavior.
//! The NetBSD 11 base inspected for #485 identified OpenSSL 3.5.7 without verified
//! later security patches. No crypto is loaded here; native qualification and
//! integration remain blocked on #485. No service dependency or behavior changes.

use std::collections::VecDeque;
use std::io::{self, Read, Write};

pub const TURN_BYTES: usize = 4096;
pub const STORAGE_LIMIT: usize = 8192;
pub const WRITE_LIMIT: usize = 512;
pub const DEADLINE_MS: u64 = 5000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Ready {
    pub read: bool,
    pub write: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Interest {
    Read,
    Write,
    Either,
}

impl Interest {
    fn matches(self, ready: Ready) -> bool {
        match self {
            Self::Read => ready.read,
            Self::Write => ready.write,
            Self::Either => ready.read || ready.write,
        }
    }
}

/// Two bounded queues (each preallocated to STORAGE_LIMIT), with combined live
/// bytes limited to STORAGE_LIMIT. Feed/drain are external fixture controls, not
/// underlying I/O. Read/write share one TURN_BYTES allowance, including repeated
/// calls by a single injected operation. Empty I/O consumes no allowance.
pub struct Memory {
    incoming: VecDeque<u8>,
    outgoing: VecDeque<u8>,
    ready: Ready,
    max_read: usize,
    max_write: usize,
    used: usize,
}

impl Default for Memory {
    fn default() -> Self {
        Self::new()
    }
}

impl Memory {
    pub fn new() -> Self {
        Self {
            incoming: VecDeque::with_capacity(STORAGE_LIMIT),
            outgoing: VecDeque::with_capacity(STORAGE_LIMIT),
            ready: Ready {
                read: true,
                write: true,
            },
            max_read: usize::MAX,
            max_write: usize::MAX,
            used: 0,
        }
    }

    /// Called once by the driver before its one operation, never within an
    /// operation. A standalone binding harness must keep this same discipline.
    pub fn begin_turn(&mut self) {
        self.used = 0;
    }

    pub fn configure(&mut self, ready: Ready, max_read: usize, max_write: usize) {
        self.ready = ready;
        self.max_read = max_read;
        self.max_write = max_write;
    }

    pub fn used(&self) -> usize {
        self.used
    }

    pub fn stored(&self) -> usize {
        self.incoming.len() + self.outgoing.len()
    }

    /// Reject the complete input before extending either queue.
    pub fn feed(&mut self, bytes: &[u8]) -> io::Result<()> {
        if bytes.len() > STORAGE_LIMIT - self.stored() {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        self.incoming.extend(bytes);
        Ok(())
    }

    pub fn drain(&mut self, output: &mut [u8]) -> usize {
        let count = output.len().min(self.outgoing.len());
        for slot in &mut output[..count] {
            *slot = self.outgoing.pop_front().expect("bounded count");
        }
        count
    }
}

impl Read for Memory {
    fn read(&mut self, output: &mut [u8]) -> io::Result<usize> {
        if output.is_empty() {
            return Ok(0);
        }
        let count = output
            .len()
            .min(self.incoming.len())
            .min(self.max_read)
            .min(TURN_BYTES - self.used);
        if !self.ready.read || count == 0 {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        for slot in &mut output[..count] {
            *slot = self.incoming.pop_front().expect("bounded count");
        }
        self.used += count;
        Ok(count)
    }
}

impl Write for Memory {
    fn write(&mut self, input: &[u8]) -> io::Result<usize> {
        if input.is_empty() {
            return Ok(0);
        }
        let count = input
            .len()
            .min(STORAGE_LIMIT - self.stored())
            .min(self.max_write)
            .min(TURN_BYTES - self.used);
        if !self.ready.write || count == 0 {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        self.outgoing.extend(&input[..count]);
        self.used += count;
        Ok(count)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[derive(Debug)]
pub enum Operation<'a> {
    Handshake,
    Read,
    Write(&'a [u8]),
}

#[derive(Clone, Copy, Debug)]
pub enum Outcome {
    Authenticated,
    Want(Interest),
    Progress(usize),
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Turn {
    Waiting,
    Advanced,
    Closed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SubmitError {
    Closed,
    Unauthenticated,
    Busy,
    Size,
}

/// Milliseconds come from one injected monotonic origin. The caller supplies
/// current local authority on every turn. Loss of authority, cancellation, time
/// expiry and uncertain failures are terminal; a new Driver is an explicit new
/// connection, never an automatic replay. The callback is a controlled oracle;
/// only a future qualified binding can establish actual peer authentication.
pub struct Driver {
    connected_at: u64,
    authenticated: bool,
    failed: bool,
    interest: Interest,
    pending: Box<[u8; WRITE_LIMIT]>,
    retry_read: bool,
    length: usize,
    offset: usize,
    submitted_at: u64,
}

impl Driver {
    pub fn new(now_ms: u64) -> Self {
        Self {
            connected_at: now_ms,
            authenticated: false,
            failed: false,
            interest: Interest::Either,
            pending: Box::new([0; WRITE_LIMIT]),
            retry_read: false,
            length: 0,
            offset: 0,
            submitted_at: 0,
        }
    }

    pub fn failed(&self) -> bool {
        self.failed
    }
    pub fn pending_len(&self) -> usize {
        self.length - self.offset
    }

    pub fn submit(&mut self, now_ms: u64, bytes: &[u8]) -> Result<(), SubmitError> {
        if self.failed {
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
        self.submitted_at = now_ms;
        // An ordinary idle read WANT_READ can yield to a local submission.
        // A read already requiring retry (e.g. WANT_WRITE) retains priority.
        if !self.retry_read {
            self.interest = Interest::Either;
        }
        Ok(())
    }

    fn close(&mut self) -> Turn {
        self.failed = true;
        self.clear_pending();
        Turn::Closed
    }

    fn clear_pending(&mut self) {
        self.pending.fill(0);
        self.length = 0;
        self.offset = 0;
    }

    /// Executes zero or one callback; never retries internally. A write WANT
    /// preserves bytes, address, length and deadline until suitable readiness.
    /// Read WANT_WRITE pins that read through subsequent WANT results; an idle
    /// read WANT_READ may yield to a new submission, avoiding local-write starvation.
    pub fn turn<F>(
        &mut self,
        now_ms: u64,
        ready: Ready,
        authority: bool,
        cancelled: bool,
        memory: &mut Memory,
        operation: F,
    ) -> Turn
    where
        F: FnOnce(Operation<'_>, &mut Memory) -> Outcome,
    {
        if self.failed
            || cancelled
            || !authority
            || (!self.authenticated && now_ms.saturating_sub(self.connected_at) >= DEADLINE_MS)
            || (self.length != 0 && now_ms.saturating_sub(self.submitted_at) >= DEADLINE_MS)
        {
            return self.close();
        }
        if !self.interest.matches(ready) {
            return Turn::Waiting;
        }
        memory.begin_turn();
        let writing = self.authenticated && self.length != 0 && !self.retry_read;
        let op = if !self.authenticated {
            Operation::Handshake
        } else if writing {
            Operation::Write(&self.pending[self.offset..self.length])
        } else {
            Operation::Read
        };
        match operation(op, memory) {
            Outcome::Want(interest) => {
                self.interest = interest;
                if self.authenticated
                    && !writing
                    && (self.retry_read || interest == Interest::Write)
                {
                    self.retry_read = true;
                }
            }
            Outcome::Authenticated if !self.authenticated => {
                self.authenticated = true;
                self.interest = Interest::Either;
            }
            Outcome::Progress(count)
                if self.authenticated
                    && count != 0
                    && (!writing || count <= self.pending_len()) =>
            {
                self.retry_read = false;
                if writing {
                    self.offset += count;
                    if self.offset == self.length {
                        self.clear_pending();
                    }
                }
                self.interest = Interest::Either;
            }
            _ => return self.close(),
        }
        Turn::Advanced
    }
}

#[cfg(test)]
mod tests;
