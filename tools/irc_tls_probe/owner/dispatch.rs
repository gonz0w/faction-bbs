// One poll set for the local service client, native link and invited prompt.
// Only the outer owner loop waits. The script yields between link operations.
use native_link::Link;
use rustix::event::PollFlags;
use service_owner::Owner;
use std::{
    cell::RefCell,
    fs::File,
    future::{Future, poll_fn},
    task::{Context, Poll, Waker},
    time::{Duration, Instant},
};

pub(super) struct Dispatch<'a> {
    pub owner: &'a mut Owner,
    pub link: Link,
    tty: Option<File>,
    input: bool,
    idle: Idle,
    early: Option<(u64, Vec<u8>)>,
    pub withdrawal: Option<Vec<u8>>,
    controls: std::collections::VecDeque<u64>,
    ready: Option<(PollFlags, faction_core::shared_chat::sweep::Sweep)>,
}

impl Dispatch<'_> {
    fn retire(&mut self) {
        self.early = None;
        self.tty = None;
        self.input = false;
        self.link.cancel();
    }

    fn advance(&mut self) {
        let (socket, interest) = self.link.interest();
        let (events, mut sweep, input) = self
            .owner
            .cycle(socket, interest, self.tty.as_ref())
            .unwrap();
        self.input = input && sweep.take_local();
        assert!(self.ready.replace((events, sweep)).is_none());
    }

    fn background(&mut self, now: u64) -> Result<(), ()> {
        use super::transport::Message;
        if let Some(command) = self.idle.tick(now)? {
            self.link
                .submit(command.as_bytes(), false)
                .map_err(|_| ())?;
        }
        let Some(raw) = self.link.take_frame() else {
            return Ok(());
        };
        let msg = Message::parse(&raw).map_err(|_| ())?;
        self.controls.retain(|at| now - at < 1000);
        if self.controls.len() >= 16 {
            return Err(());
        }
        self.controls.push_back(now);
        match msg.command.as_str() {
            "PING" if msg.nick.is_none() && msg.params.len() == 1 => {
                let token = &msg.params[0];
                if token.is_empty()
                    || token.len() > 504
                    || !token.bytes().all(|b| (32..=126).contains(&b))
                {
                    return Err(());
                }
                self.link
                    .submit(format!("PONG :{token}\r\n").as_bytes(), false)
                    .map_err(|_| ())?;
            }
            "PONG" if raw.starts_with(b":ergo.test PONG ergo.test ") && msg.params.len() == 2 => {
                self.idle.pong(now, &msg.params[1])?;
            }
            "PRIVMSG" if msg.params[1].starts_with("F1 WITHDRAW ") => {
                // Fail closed immediately. Only the configured gate may
                // interpret this as a withdrawal by the paired account.
                self.withdrawal = Some(raw);
                return Err(());
            }
            "PRIVMSG" | "INVITE" if self.early.is_none() => {
                // A peer may reach the next barrier first. Pass the original
                // bytes to the ordinary configured gate before any use.
                self.early = Some((now, raw));
            }
            _ => return Err(()),
        }
        self.idle.last = now;
        Ok(())
    }
}

#[derive(Default)]
pub(super) struct Idle {
    last: u64,
    sent: Option<u64>,
    answered: bool,
}
impl Idle {
    pub(super) fn tick(&mut self, now: u64) -> Result<Option<String>, ()> {
        if let Some(sent) = self.sent {
            if now - sent >= 8000 {
                return Err(());
            }
        } else if now - self.last >= 30000 {
            self.answered = false;
            self.sent = Some(now);
            return Ok(Some(format!("PING :owner{now}\r\n")));
        }
        Ok(None)
    }
    pub(super) fn pong(&mut self, now: u64, token: &str) -> Result<(), ()> {
        let sent = self.sent.ok_or(())?;
        if now - sent >= 8000 || token != format!("owner{sent}") {
            return Err(());
        }
        self.last = now;
        self.answered = true;
        self.sent = None;
        Ok(())
    }
}

pub(super) struct Driver<'a>(pub RefCell<Dispatch<'a>>);

impl<'a> Driver<'a> {
    pub fn new(owner: &'a mut Owner) -> Self {
        Self(RefCell::new(Dispatch {
            owner,
            link: Link::connect().unwrap(),
            tty: None,
            input: false,
            idle: Idle::default(),
            early: None,
            withdrawal: None,
            controls: Default::default(),
            ready: None,
        }))
    }

    pub fn run(&self, script: impl Future<Output = ()>) {
        let end = Instant::now() + Duration::from_secs(35);
        let mut task = std::pin::pin!(script);
        let mut cx = Context::from_waker(Waker::noop());
        while task.as_mut().poll(&mut cx).is_pending() {
            assert!(Instant::now() < end);
            self.0.borrow_mut().advance();
        }
    }

    // No reactor or auxiliary thread. Each Pending returns directly to run.
    pub async fn wait(&self) {
        let mut first = true;
        poll_fn(|_| {
            if std::mem::take(&mut first) {
                Poll::Pending
            } else {
                Poll::Ready(())
            }
        })
        .await;
    }

    pub fn resume(&self) -> bool {
        let mut state = self.0.borrow_mut();
        let (events, mut sweep) = state.ready.take().unwrap();
        let now = state.link.now();
        if state.idle.sent.is_some_and(|at| now - at >= 8000)
            || state
                .early
                .as_ref()
                .is_some_and(|(at, _)| now - at >= 30000)
        {
            state.retire();
            return false;
        }
        let writing = state.link.writing();
        let ok = state.link.step(events, &mut sweep).is_ok();
        if writing && !state.link.writing() {
            state.idle.last = now;
        }
        assert!(!sweep.take_link());
        if !ok {
            state.retire();
        }
        ok
    }

    pub async fn turn(&self, foreground: bool) -> bool {
        self.wait().await;
        let ok = self.resume();
        let mut state = self.0.borrow_mut();
        let now = state.link.now();
        if !ok || (!foreground && state.background(now).is_err()) {
            state.retire();
            return false;
        }
        true
    }

    pub async fn connect(&self) {
        while !self.0.borrow().link.authenticated() {
            assert!(self.turn(true).await);
        }
    }

    pub async fn line(&self, tty: &File) -> Option<String> {
        self.checked_line(tty, || true).await
    }

    pub fn probe_answered(&self) -> bool {
        let state = self.0.borrow();
        state.idle.answered
    }

    pub async fn checked_line(
        &self,
        mut tty: &File,
        mut current: impl FnMut() -> bool,
    ) -> Option<String> {
        use std::io::Read;
        self.0.borrow_mut().tty = Some(tty.try_clone().unwrap());
        let mut input = String::new();
        let mut byte = [0];
        loop {
            if !current() || !self.turn(false).await {
                self.0.borrow_mut().retire();
                return None;
            }
            if !self.0.borrow().input {
                continue;
            }
            tty.read_exact(&mut byte).unwrap();
            match byte[0] {
                b'\n' => break,
                32..=126 if input.len() < 64 => input.push(char::from(byte[0])),
                _ => panic!("invalid fixture input"),
            }
        }
        self.0.borrow_mut().tty = None;
        Some(input)
    }

    pub async fn send(&self, command: &str) {
        assert!(command.len() <= 510 && command.bytes().all(|c| (32..=126).contains(&c)));
        while self.0.borrow().link.writing() {
            assert!(self.turn(false).await);
        }
        let frame = format!("{command}\r\n");
        self.0
            .borrow_mut()
            .link
            .submit(frame.as_bytes(), false)
            .unwrap();
        while self.0.borrow().link.writing() {
            assert!(self.turn(true).await);
        }
    }

    pub async fn receive(&self) -> Vec<u8> {
        let early = self.0.borrow_mut().early.take();
        if let Some((at, line)) = early {
            assert!(self.0.borrow().link.now() - at < 30000);
            return line;
        }
        loop {
            assert!(self.turn(true).await);
            let mut state = self.0.borrow_mut();
            if let Some(line) = state.link.take_frame() {
                state.idle.last = state.link.now();
                return line;
            }
        }
    }
}
