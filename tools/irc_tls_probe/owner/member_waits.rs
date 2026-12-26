// A real Board and MemberGate under the staged Driver. The native side is a
// controlled transport, so this test needs no listener or terminal.
extern crate self as native_link;
extern crate self as service_owner;
use faction_core::shared_chat::independent::owner554::Socket;
use faction_core::shared_chat::{Side, sweep::Sweep};
use rustix::event::PollFlags;
use std::fs::File;
mod dispatch;
mod member_tests;
#[path = "crates/faction-core/tests/verified_irc/transport.rs"]
mod transport;

pub struct Owner {
    member: member_tests::Participant,
    id: Socket,
}
impl Owner {
    fn cycle(
        &mut self,
        _: &(),
        _: PollFlags,
        _: Option<&File>,
    ) -> Result<(PollFlags, Sweep, bool), ()> {
        panic!("no polling needed for the current-authority check")
    }
    fn current(&mut self, id: Socket) -> bool {
        self.member
            .gate
            .current(&mut self.member.board, &self.member.lease, id)
    }
    fn retire(&mut self, _: Option<Vec<u8>>) {
        self.member.gate.close(self.id);
    }
}
pub struct Link {
    closed: bool,
}
impl Link {
    fn connect() -> Result<Self, ()> {
        Ok(Self { closed: false })
    }
    fn interest(&self) -> (&(), PollFlags) {
        (&(), PollFlags::empty())
    }
    fn step(&mut self, _: PollFlags, sweep: &mut Sweep) -> Result<(), ()> {
        assert!(sweep.take_link());
        Ok(())
    }
    fn now(&self) -> u64 {
        0
    }
    fn cancel(&mut self) {
        self.closed = true;
    }
    fn authenticated(&self) -> bool {
        !self.closed
    }
    fn submit(&mut self, _: &[u8], _: bool) -> Result<(), ()> {
        Ok(())
    }
    fn writing(&self) -> bool {
        false
    }
    fn take_frame(&mut self) -> Option<Vec<u8>> {
        None
    }
}

#[test]
fn quiet_revocation_cancels_transport_and_denies_the_held_write() {
    let (mut a, mut b) = (
        member_tests::Participant::new(Side::Owner),
        member_tests::Participant::new(Side::Subscriber),
    );
    let (id, _) = member_tests::paired(&mut a, &mut b);
    let key = a.gate.queue(&mut a.board, &a.lease, id, "held").unwrap();
    let mut owner = Owner { member: a, id };
    let driver = dispatch::Driver::new(&mut owner);
    assert!(driver.member_current(id));
    {
        let mut state = driver.0.borrow_mut();
        let member = &mut state.owner.member;
        member
            .board
            .set_status(&member.actor, "raven", faction_core::Status::Revoked)
            .unwrap();
    }
    assert!(!driver.member_current(id));
    let mut state = driver.0.borrow_mut();
    assert!(state.link.closed);
    let member = &mut state.owner.member;
    assert!(member.gate.retired());
    assert!(
        member
            .gate
            .write(&mut member.board, &member.lease, id, &key, |_| panic!(
                "revoked write"
            ))
            .is_err()
    );
}
