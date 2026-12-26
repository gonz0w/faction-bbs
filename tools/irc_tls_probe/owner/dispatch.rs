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
    network: bool,
    ready: Option<(PollFlags, faction_core::shared_chat::sweep::Sweep)>,
}

impl Dispatch<'_> {
    fn advance(&mut self) {
        let (socket, interest) = self.link.interest();
        let flags = if self.network {
            interest
        } else {
            PollFlags::empty()
        };
        let (events, mut sweep, input) =
            self.owner.cycle(socket, flags, self.tty.as_ref()).unwrap();
        self.input = input && sweep.take_local();
        if self.network {
            assert!(self.ready.replace((events, sweep)).is_none());
        } else {
            assert!(!events.intersects(PollFlags::ERR | PollFlags::NVAL | PollFlags::HUP));
        }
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
            network: true,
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
    pub async fn wait(&self, network: bool) {
        self.0.borrow_mut().network = network;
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
        let ok = state.link.step(events, &mut sweep).is_ok();
        assert!(!sweep.take_link());
        ok
    }

    pub async fn turn(&self, network: bool) -> bool {
        self.wait(network).await;
        !network || self.resume()
    }

    pub async fn connect(&self) {
        while !self.0.borrow().link.authenticated() {
            assert!(self.turn(true).await);
        }
    }

    pub async fn line(&self, mut tty: &File) -> String {
        use std::io::Read;
        self.0.borrow_mut().tty = Some(tty.try_clone().unwrap());
        let mut input = String::new();
        let mut byte = [0];
        loop {
            assert!(self.turn(false).await);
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
        input
    }

    pub async fn send(&self, command: &str) {
        assert!(command.len() <= 510 && command.bytes().all(|c| (32..=126).contains(&c)));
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
        loop {
            assert!(self.turn(true).await);
            if let Some(line) = self.0.borrow_mut().link.take_frame() {
                return line;
            }
        }
    }
}
