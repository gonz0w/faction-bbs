// Appended to a disposable #489 socket crate. The service supplies readiness
// and the shared sweep. This adapter never polls or waits for completion.
use faction_core::shared_chat::sweep::Sweep;

pub struct Link {
    ep: Endpoint,
    origin: Instant,
    buffered: Vec<u8>,
    write_wants: u64,
    held: bool,
}

impl Link {
    pub fn connect() -> Result<Self, &'static str> {
        let port = std::env::var("FACTION_IRC_PORT")
            .ok()
            .and_then(|value| value.parse::<u16>().ok())
            .filter(|port| *port >= 1024)
            .ok_or("missing loopback port")?;
        let origin = Instant::now();
        let ep = Endpoint::new(
            ([127, 0, 0, 1], port).into(),
            "fullchain.pem",
            "ergo.test",
            0,
        )
        .map_err(|_| "private connect")?;
        Ok(Self {
            ep,
            origin,
            buffered: Vec::new(),
            write_wants: 0,
            held: false,
        })
    }

    pub fn now(&self) -> u64 {
        self.origin.elapsed().as_millis() as u64
    }

    pub fn interest(&self) -> (&TcpStream, PollFlags) {
        let flags = if self.ep.closed || self.ep.frame.is_some() || self.held {
            PollFlags::empty()
        } else if !self.ep.connect_checked {
            PollFlags::OUT
        } else {
            match self.ep.interest {
                Interest::Read => PollFlags::IN,
                Interest::Write => PollFlags::OUT,
                Interest::Either if !self.ep.authenticated || self.writing() => {
                    PollFlags::IN | PollFlags::OUT
                }
                Interest::Either => PollFlags::IN,
            }
        };
        (self.ep.stream.get_ref().socket(), flags)
    }

    pub fn step(&mut self, events: PollFlags, sweep: &mut Sweep) -> Result<(), &'static str> {
        if self.ep.closed {
            return Err(self.ep.failure.unwrap_or("closed"));
        }
        if !sweep.take_link() {
            return Ok(());
        }
        let error = events.intersects(PollFlags::ERR | PollFlags::HUP | PollFlags::NVAL);
        if error && self.held {
            self.ep.close("held socket loss");
            self.discard_buffered();
            return Err("held socket loss");
        }
        let ready = Ready {
            read: !self.held && (events.contains(PollFlags::IN) || error),
            write: !self.held && (events.contains(PollFlags::OUT) || error),
        };
        let calls = self.ep.metrics.calls;
        let pending = self.ep.pending.as_ptr();
        let submitted = self.ep.submitted;
        let writing = self.writing();
        self.ep.turn(self.now(), ready, true, false);
        assert!(self.ep.metrics.calls - calls <= 1);
        assert!(self.ep.metrics.max_bytes <= TURN_BYTES);
        assert_eq!(self.ep.pending.as_ptr(), pending);
        if self.ep.closed {
            self.discard_buffered();
            return Err(self.ep.failure.unwrap_or("closed"));
        }
        if writing {
            assert_eq!(self.ep.submitted, submitted);
            if !self.writing() {
                // A coalesced reply must survive PONG. Its original incomplete
                // frame deadline stays in Endpoint throughout the native write.
                assert!(self.ep.received.is_empty());
                self.ep.received = std::mem::take(&mut self.buffered);
                self.ep.write_cap = TURN_BYTES;
                self.held = false;
            }
        }
        Ok(())
    }

    pub fn authenticated(&self) -> bool {
        self.ep.authenticated && !self.ep.closed
    }

    pub fn take_frame(&mut self) -> Option<Vec<u8>> {
        self.ep.take_frame()
    }

    pub fn submit(&mut self, bytes: &[u8], stall: bool) -> Result<(), &'static str> {
        if self.ep.read_retry || self.ep.frame.is_some() {
            self.cancel();
            return Err("unresolved read");
        }
        self.ep.submit(self.now(), bytes).map_err(|_| "submit")?;
        assert!(self.buffered.is_empty());
        // Hold the existing bounded buffer away from frame extraction while
        // ssl_write retries. Neither the bytes nor the deadline are replaced.
        self.buffered = std::mem::take(&mut self.ep.received);
        self.ep.write_cap = if stall { 1 } else { TURN_BYTES };
        self.write_wants = self.ep.metrics.write_wants;
        self.held = false;
        Ok(())
    }

    pub fn writing(&self) -> bool {
        self.ep.length != 0
    }

    pub fn stalled(&self) -> bool {
        self.writing() && self.ep.metrics.write_wants > self.write_wants
    }

    pub fn hold(&mut self, yes: bool) {
        self.held = yes;
        self.ep.write_cap = if yes { 0 } else { 1 };
    }

    fn discard_buffered(&mut self) {
        self.buffered.fill(0);
        self.buffered.clear();
    }

    pub fn cancel(&mut self) {
        self.ep.close("invalidated");
        self.discard_buffered();
        self.held = false;
    }

    pub fn shutdown(&mut self) {
        self.ep
            .stream
            .get_ref()
            .socket()
            .shutdown(std::net::Shutdown::Both)
            .unwrap();
    }

    // Synthetic elapsed time on this disposable link only.
    pub fn elapse(&mut self, ms: u64) {
        self.origin -= Duration::from_millis(ms);
    }

    pub fn partial_frame(&mut self) {
        assert!(self.ep.received.is_empty());
        self.ep.received.extend_from_slice(b"PING :unfinished");
        self.ep.frame_started = Some(self.now());
    }

    pub fn inject_coalesced(&mut self) {
        assert!(self.authenticated());
        assert!(!self.writing());
        assert!(self.ep.frame.is_none());
        assert!(self.ep.received.is_empty());
        self.ep.received.extend_from_slice(b"PING :probe\r\n");
        self.ep
            .received
            .extend_from_slice(b":ergo.test NOTICE * :following\r\n");
        self.ep.frame_started = Some(self.now());
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        self.cancel();
    }
}
