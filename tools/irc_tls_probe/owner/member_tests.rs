// This acceptance is compiled against the same core dependency as the service.
use faction_core::shared_chat::Side;
use faction_core::shared_chat::independent::owner554::{MemberGate, MemberIdentity};
use faction_core::{Board, ChatKind, Status, request_id};
use std::os::unix::fs::DirBuilderExt;

struct Temp(std::path::PathBuf);
impl Drop for Temp {
    fn drop(&mut self) {
        assert!(self.0.join("OWNED").is_file());
        std::fs::remove_dir_all(&self.0).unwrap();
        assert!(!self.0.exists());
    }
}

#[test]
fn service_member_lease_is_required_for_every_shared_continuation() {
    let root = std::env::temp_dir().join(format!("member554-{}", request_id().unwrap()));
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(&root)
        .unwrap();
    std::fs::write(root.join("OWNED"), "554").unwrap();
    let temp = Temp(root);
    let mut board = Board::open(&temp.0).unwrap();
    let pass = request_id().unwrap();
    board.bootstrap("sysop", &pass).unwrap();
    let actor = board.authenticate("sysop", &pass).unwrap();
    board.register("raven", &pass).unwrap();
    board.set_status(&actor, "raven", Status::Approved).unwrap();
    let session = board.authenticate("raven", &pass).unwrap();
    let lease = board.chat_open(&session).unwrap();
    board.chat_create(&actor, "#shared", true).unwrap();
    board.chat_allow(&actor, "#shared", "raven", true).unwrap();
    board.chat_join(&lease, "#shared").unwrap();
    board
        .chat_send(&lease, "#shared", 1, "private only", ChatKind::Say)
        .unwrap();
    let mut gate = MemberGate::new(&mut board, actor, Side::Owner).unwrap();
    let id = gate.open();
    assert!(gate.preview(&mut board, &lease, id).is_err());
    gate.close(id);
    assert!(gate.offer(&mut board, id).is_err());
    board.chat_close(&lease).unwrap();
    drop(gate);
    drop(board);
    drop(temp);
}

const OWNER: &str = "blackbbs";
const SUBSCRIBER: &str = "vaultbbs";
// OWNER_FIXTURE

pub(crate) struct Participant {
    pub(crate) gate: MemberGate,
    pub(crate) board: Board,
    pub(crate) lease: faction_core::ChatLease,
    session: faction_core::Session,
    pub(crate) actor: faction_core::Session,
    _temp: Temp,
}
impl Participant {
    pub(crate) fn new(side: Side) -> Self {
        let root = std::env::temp_dir().join(format!("member554-{}", request_id().unwrap()));
        std::fs::DirBuilder::new()
            .mode(0o700)
            .create(&root)
            .unwrap();
        std::fs::write(root.join("OWNED"), "554").unwrap();
        let temp = Temp(root);
        let mut board = Board::open(&temp.0).unwrap();
        let pass = request_id().unwrap();
        board.bootstrap("sysop", &pass).unwrap();
        let actor = board.authenticate("sysop", &pass).unwrap();
        board.register("raven", &pass).unwrap();
        board.set_status(&actor, "raven", Status::Approved).unwrap();
        let session = board.authenticate("raven", &pass).unwrap();
        let lease = board.chat_open(&session).unwrap();
        board.chat_create(&actor, "#shared", true).unwrap();
        board.chat_allow(&actor, "#shared", "raven", true).unwrap();
        board.chat_join(&lease, "#shared").unwrap();
        board
            .chat_send(&lease, "#shared", 1, "private only", ChatKind::Say)
            .unwrap();
        let operator = board.authenticate("sysop", &pass).unwrap();
        let gate = MemberGate::new(&mut board, operator, side).unwrap();
        Self {
            gate,
            board,
            lease,
            session,
            actor,
            _temp: temp,
        }
    }
}
fn frame(nick: &str, out: &faction_core::shared_chat::independent::Outbound) -> String {
    format!(
        "@account={nick} :{nick}!u@h PRIVMSG #shared :{}\r\n",
        out.payload()
    )
}
pub(crate) fn paired(
    a: &mut Participant,
    b: &mut Participant,
) -> (
    faction_core::shared_chat::independent::owner554::Socket,
    faction_core::shared_chat::independent::owner554::Socket,
) {
    let x = a.gate.open();
    let y = b.gate.open();
    a.gate
        .establish(x, true, &fixture(OWNER, "ergo.test"))
        .unwrap();
    b.gate
        .establish(y, true, &fixture(SUBSCRIBER, "ergo.test"))
        .unwrap();
    assert!(a.gate.preview(&mut a.board, &a.lease, x).is_err());
    assert!(b.gate.preview(&mut b.board, &b.lease, y).is_err());
    let out = a.gate.offer(&mut a.board, x).unwrap();
    let answer = b
        .gate
        .incoming(&mut b.board, &b.lease, y, &frame(OWNER, &out))
        .unwrap()
        .unwrap();
    a.gate
        .incoming(&mut a.board, &a.lease, x, &frame(SUBSCRIBER, &answer))
        .unwrap();
    assert!(
        a.gate
            .queue(&mut a.board, &a.lease, x, "unconfirmed")
            .is_err()
    );
    let preview = a.gate.preview(&mut a.board, &a.lease, x).unwrap();
    let wrong = a.board.chat_open(&a.session).unwrap();
    a.board.chat_join(&wrong, "#shared").unwrap();
    assert!(a.gate.confirm(&mut a.board, &wrong, x, preview).is_err());
    a.board.chat_close(&wrong).unwrap();
    for (local, remote, id, peer, nick) in [(a, b, x, y, OWNER)] {
        let preview = local
            .gate
            .preview(&mut local.board, &local.lease, id)
            .unwrap();
        let ready = local
            .gate
            .confirm(&mut local.board, &local.lease, id, preview)
            .unwrap();
        remote
            .gate
            .incoming(&mut remote.board, &remote.lease, peer, &frame(nick, &ready))
            .unwrap();
        assert!(
            local
                .gate
                .queue(&mut local.board, &local.lease, id, "peer not ready")
                .is_err()
        );
        let preview = remote
            .gate
            .preview(&mut remote.board, &remote.lease, peer)
            .unwrap();
        let ready = remote
            .gate
            .confirm(&mut remote.board, &remote.lease, peer, preview)
            .unwrap();
        local
            .gate
            .incoming(
                &mut local.board,
                &local.lease,
                id,
                &frame(SUBSCRIBER, &ready),
            )
            .unwrap();
    }
    (x, y)
}
#[test]
fn exact_service_member_survives_one_send_and_rejects_late_authority() {
    for cause in ["lease", "approval", "loss", "withdraw"] {
        let (mut a, mut b) = (
            Participant::new(Side::Owner),
            Participant::new(Side::Subscriber),
        );
        let (x, y) = paired(&mut a, &mut b);
        let key = a
            .gate
            .queue(&mut a.board, &a.lease, x, "only explicit text")
            .unwrap();
        assert_eq!(
            a.gate
                .write(&mut a.board, &a.lease, x, &key, |_| Ok(7))
                .unwrap(),
            faction_core::shared_chat::independent::WriteProgress::Pending
        );
        assert_eq!(
            a.gate
                .write(&mut a.board, &a.lease, x, &key, |_| Err(
                    std::io::ErrorKind::WouldBlock.into()
                ))
                .unwrap(),
            faction_core::shared_chat::independent::WriteProgress::Pending
        );
        match cause {
            "lease" => a.board.chat_close(&a.lease).unwrap(),
            "approval" => a
                .board
                .set_status(&a.actor, "raven", Status::Revoked)
                .unwrap(),
            "loss" => a.gate.close(x),
            "withdraw" => {
                let out = b.gate.withdraw(&mut b.board, y).unwrap();
                a.gate
                    .incoming(&mut a.board, &a.lease, x, &frame(SUBSCRIBER, &out))
                    .unwrap();
            }
            _ => unreachable!(),
        }
        assert!(
            a.gate
                .write(&mut a.board, &a.lease, x, &key, |_| panic!("retired write"))
                .is_err()
        );
        let fresh = a.gate.open();
        a.gate
            .establish(fresh, true, &fixture(OWNER, "ergo.test"))
            .unwrap();
        assert!(
            a.gate
                .queue(&mut a.board, &a.lease, fresh, "implicit rejoin")
                .is_err()
        );
        assert!(
            a.gate
                .write(&mut a.board, &a.lease, fresh, &key, |_| panic!(
                    "stale generation"
                ))
                .is_err()
        );
        let rows = b.board.chat_read(&b.lease, "#shared", 0).unwrap();
        assert_eq!(rows.messages.len(), 1);
        assert_eq!(rows.messages[0].body, "private only");
    }
}
#[test]
fn configured_member_handoff_rejects_incomplete_and_unverified_service() {
    let mut p = Participant::new(Side::Subscriber);
    let valid = fixture(SUBSCRIBER, "ergo.test");
    for index in 0..valid.len() {
        let mut absent = valid.clone();
        absent.remove(index);
        let id = p.gate.open();
        assert!(p.gate.establish(id, true, &absent).is_err());
        assert!(p.gate.retired());
    }
    for (verified, lines) in [(false, valid), (true, fixture(SUBSCRIBER, "other"))] {
        let id = p.gate.open();
        assert!(p.gate.establish(id, verified, &lines).is_err());
        assert!(p.gate.retired());
    }
}

#[test]
fn opaque_identity_rejects_an_alternate_lease_in_the_same_slot() {
    let mut p = Participant::new(Side::Owner);
    let identity = MemberIdentity::capture(&p.session, &p.lease).unwrap();
    assert!(identity.matches(&p.session, &p.lease));
    let alternate = p.board.chat_open(&p.session).unwrap();
    let old = std::mem::replace(&mut p.lease, alternate);
    assert!(!identity.matches(&p.session, &p.lease));
    assert!(identity.matches(&p.session, &old));
    p.board.chat_close(&old).unwrap();
    p.board.chat_close(&p.lease).unwrap();
}
