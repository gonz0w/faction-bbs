// Appended to a disposable copy of the #489 socket crate. Each Link owns
// one nonblocking socket. The certificate path comes from the fixture parent.
use faction_core::shared_chat::sweep::Sweep;

pub struct Link {
    ep: Endpoint,
    origin: Instant,
}

impl Link {
    pub fn connect() -> Result<Self, &'static str> {
        let port = std::env::var("FACTION_IRC_PORT")
            .ok()
            .and_then(|p| p.parse::<u16>().ok())
            .filter(|p| *p >= 1024)
            .ok_or("missing loopback port")?;
        let origin = Instant::now();
        let ep = Endpoint::new(
            ([127, 0, 0, 1], port).into(),
            "fullchain.pem",
            "ergo.test",
            0,
        )
        .map_err(|_| "private connect")?;
        let mut link = Self { ep, origin };
        while !link.ep.authenticated {
            link.step()?;
        }
        Ok(link)
    }

    fn now(&self) -> u64 {
        self.origin.elapsed().as_millis() as u64
    }

    fn step(&mut self) -> Result<Sweep, &'static str> {
        let mut sweep = Sweep::default();
        let ready = self
            .ep
            .poll(Duration::from_millis(10))
            .map_err(|_| "poll")?;
        let before = self.ep.metrics.calls;
        assert!(sweep.take_link());
        self.ep.turn(self.now(), ready, true, false);
        assert!(self.ep.metrics.calls - before <= 1);
        assert!(self.ep.metrics.max_bytes <= 4096);
        assert!(!sweep.take_link());
        if self.ep.closed {
            return Err(self.ep.failure.unwrap_or("closed"));
        }
        Ok(sweep)
    }

    pub fn receive(&mut self, deadline: Instant) -> Result<Vec<u8>, &'static str> {
        while Instant::now() < deadline {
            self.step()?;
            if let Some(frame) = self.ep.take_frame() {
                return Ok(frame);
            }
        }
        self.ep.close("read timeout");
        Err("read timeout")
    }

    pub fn send(
        &mut self,
        line: &[u8],
        mut local: Option<&mut dyn FnMut(&mut Sweep)>,
    ) -> Result<(), &'static str> {
        // Synchronous fixture handoff only, between complete reads. Never
        // displace a native read retry or a frame awaiting its consumer.
        if self.ep.read_retry || self.ep.frame.is_some() {
            self.ep.close("unresolved read");
            return Err("unresolved read");
        }
        let start = self.now();
        self.ep.submit(start, line).map_err(|_| "submit")?;
        // A coalesced reply would otherwise park the socket before PONG
        // could run. Move the existing bounded buffer, keeping its original
        // deadline. Only ssl_write runs while this write is pending.
        let buffered = std::mem::take(&mut self.ep.received);
        let ptr = self.ep.pending.as_ptr();
        let wants = self.ep.metrics.write_wants;
        // Force short BIO transfers on the application line only.
        self.ep.write_cap = if local.is_some() { 7 } else { TURN_BYTES };
        while self.ep.length != 0 {
            let mut sweep = self.step()?;
            if self.ep.length != 0 {
                assert_eq!(self.ep.pending.as_ptr(), ptr);
                assert_eq!(self.ep.submitted, start);
                assert!(&self.ep.pending[..self.ep.length] == line);
                if self.ep.metrics.write_wants > wants {
                    if let Some(progress) = local.take() {
                        progress(&mut sweep);
                    }
                }
            }
        }
        assert!(self.ep.received.is_empty());
        self.ep.received = buffered;
        self.ep.write_cap = TURN_BYTES;
        assert!(local.is_none(), "no stalled write observed");
        Ok(())
    }

    pub fn check_coalesced(&mut self) {
        // Inject the exact post-decryption state of a two-line read.
        let following = b":ergo.test NOTICE * :following\r\n";
        self.ep.received.extend_from_slice(b"PING :probe\r\n");
        self.ep.received.extend_from_slice(following);
        self.ep.frame_started = Some(self.now());
        let deadline = Instant::now() + Duration::from_secs(7);
        assert_eq!(self.receive(deadline).unwrap(), b"PING :probe\r\n");
        self.send(b"PONG :probe\r\n", None).unwrap();
        assert_eq!(self.receive(deadline).unwrap(), following);
    }

    fn partial(&mut self) {
        self.ep.write_cap = 1;
        self.ep.submit(self.now(), b"CAP LS 302\r\n").unwrap();
        self.step().unwrap();
        assert!(self.ep.metrics.write_wants > 0);
        assert_eq!(self.ep.metrics.application_written, 0);
    }

    pub fn check_loss(&mut self) {
        self.partial();
        self.ep
            .stream
            .get_ref()
            .socket()
            .shutdown(std::net::Shutdown::Both)
            .unwrap();
        assert!(self.step().is_err());
        self.assert_retired();
    }

    pub fn check_deadline(&mut self) {
        self.partial();
        let calls = self.ep.metrics.calls;
        std::thread::sleep(Duration::from_millis(5001));
        assert!(matches!(self.step(), Err("write deadline")));
        assert_eq!(self.ep.metrics.calls, calls);
        self.assert_retired();
    }

    fn assert_retired(&mut self) {
        assert!(self.ep.closed);
        assert_eq!(self.ep.metrics.application_written, 0);
        assert_eq!(*self.ep.pending, [0; WRITE_LIMIT]);
        assert_eq!(
            self.ep.submit(self.now(), b"stale"),
            Err(SubmitError::Closed)
        );
    }
}
