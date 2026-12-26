// Compile the real dispatch against a controlled owner clock and transport.
// No socket, resolver, TLS service or terminal is needed for these tests.
extern crate self as native_link;
extern crate self as service_owner;

use faction_core::shared_chat::sweep::Sweep;
use rustix::event::PollFlags;
use std::fs::File;
mod dispatch;

pub struct Owner {
    now: u64,
    readable: bool,
    prompts: usize,
}

impl Owner {
    fn cycle(
        &mut self,
        _: &(),
        interest: PollFlags,
        tty: Option<&File>,
    ) -> Result<(PollFlags, Sweep, bool), ()> {
        self.now += 10;
        if tty.is_some() {
            self.prompts += 1;
        }
        let mut sweep = Sweep::default();
        assert!(sweep.take_local());
        Ok((
            if self.readable {
                interest & PollFlags::IN
            } else {
                PollFlags::empty()
            },
            sweep,
            false,
        ))
    }
}

pub struct Link {
    now: u64,
    calls: usize,
    frame: Option<Vec<u8>>,
    last: Vec<u8>,
    expiry: u64,
}
impl Link {
    fn connect() -> Result<Self, ()> {
        Ok(Self {
            now: 4990,
            calls: 0,
            frame: None,
            last: Vec::new(),
            expiry: 5000,
        })
    }
    fn interest(&self) -> (&(), PollFlags) {
        (&(), PollFlags::IN)
    }
    fn step(&mut self, events: PollFlags, sweep: &mut Sweep) -> Result<(), ()> {
        assert!(sweep.take_link());
        self.calls += 1;
        self.now += 10;
        if self.now >= self.expiry || events.contains(PollFlags::IN) {
            Err(())
        } else {
            Ok(())
        }
    }
    fn now(&self) -> u64 {
        self.now
    }
    fn cancel(&mut self) {}
    fn authenticated(&self) -> bool {
        true
    }
    fn submit(&mut self, bytes: &[u8], _: bool) -> Result<(), ()> {
        self.last = bytes.to_vec();
        Ok(())
    }
    fn writing(&self) -> bool {
        false
    }
    fn take_frame(&mut self) -> Option<Vec<u8>> {
        self.frame.take()
    }
}

#[test]
fn quiet_barrier_does_not_suspend_an_absolute_deadline() {
    let mut owner = Owner {
        now: 4990,
        readable: false,
        prompts: 0,
    };
    let d = dispatch::Driver::new(&mut owner);
    d.run(async {
        assert!(!d.turn(false).await, "quiet expiry missed");
        assert_eq!(d.0.borrow().link.calls, 1);
    });
}

#[test]
fn unanswered_prompt_still_observes_readable_eof() {
    let mut owner = Owner {
        now: 0,
        readable: true,
        prompts: 0,
    };
    let d = dispatch::Driver::new(&mut owner);
    d.0.borrow_mut().link.now = 0;
    d.run(async {
        let tty = File::open("/dev/null").unwrap();
        let mut prompt = std::pin::pin!(d.line(&tty));
        // Poll once before the owner sweep, then check for retirement on
        // the next poll without ever making the terminal readable.
        std::future::poll_fn(|cx| {
            use std::task::Poll;
            let result = prompt.as_mut().poll(cx);
            if d.0.borrow().owner.prompts == 0 {
                return Poll::Pending;
            }
            assert_eq!(d.0.borrow().link.calls, 1, "socket ignored at prompt");
            assert!(result.is_ready());
            Poll::Ready(())
        })
        .await;
    });
}

#[path = "../../../crates/faction-core/tests/verified_irc/transport.rs"]
mod transport;

#[test]
fn ping_needs_a_matching_timely_reply_even_during_waits() {
    let mut idle = dispatch::Idle::default();
    assert!(idle.tick(29999).unwrap().is_none());
    assert_eq!(idle.tick(30000).unwrap().unwrap(), "PING :owner30000\r\n");
    assert!(idle.tick(37999).unwrap().is_none());
    assert!(idle.tick(38000).is_err());
    assert!(idle.pong(38000, "owner30000").is_err());
    let mut good = dispatch::Idle::default();
    good.tick(30000).unwrap();
    assert!(good.pong(31000, "owner30001").is_err());
    good.pong(37999, "owner30000").unwrap();
    assert!(good.pong(37999, "owner30000").is_err());
    assert!(good.tick(67998).unwrap().is_none());
    assert!(good.tick(67999).unwrap().is_some());
}

#[test]
fn background_probe_verifies_origin_and_both_trailing_parameter_forms() {
    for (raw, valid) in [
        (":ergo.test PONG ergo.test owner30000\r\n", true),
        (":ergo.test PONG ergo.test :owner30000\r\n", true),
        (":other PONG ergo.test :owner30000\r\n", false),
        (":ergo.test PONG other :owner30000\r\n", false),
        (":ergo.test PONG ergo.test :owner29999\r\n", false),
    ] {
        let mut owner = Owner {
            now: 29990,
            readable: false,
            prompts: 0,
        };
        let d = dispatch::Driver::new(&mut owner);
        d.0.borrow_mut().link.now = 29990;
        d.0.borrow_mut().link.expiry = u64::MAX;
        d.run(async {
            assert!(d.turn(false).await);
            assert_eq!(d.0.borrow().link.last, b"PING :owner30000\r\n");
            d.0.borrow_mut().link.frame = Some(raw.as_bytes().to_vec());
            assert_eq!(d.turn(false).await, valid);
            assert_eq!(d.probe_answered(), valid);
        });
    }
}

#[test]
fn authority_loss_discards_a_line_parked_behind_a_prompt() {
    let mut owner = Owner {
        now: 0,
        readable: false,
        prompts: 0,
    };
    let d = dispatch::Driver::new(&mut owner);
    d.0.borrow_mut().link.now = 0;
    d.0.borrow_mut().link.frame = Some(b":peer!u@h PRIVMSG #shared :F1 TEXT old\r\n".to_vec());
    d.run(async {
        assert!(d.turn(false).await);
        let tty = File::open("/dev/null").unwrap();
        assert!(d.checked_line(&tty, || false).await.is_none());
        let mut read = std::pin::pin!(d.receive());
        std::future::poll_fn(|cx| {
            assert!(
                read.as_mut().poll(cx).is_pending(),
                "retired input handed off"
            );
            std::task::Poll::Ready(())
        })
        .await;
    });
}
