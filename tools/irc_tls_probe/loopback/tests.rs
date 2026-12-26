use super::*;

#[test]
fn live_native_transport_allows_only_the_configured_synthetic_exchange() {
    let id = "a".repeat(32);
    let other = "b".repeat(32);
    let line = format!("PRIVMSG #shared :F1 TEXT {id} {other} O 1 raven live owner");
    assert!(allowed(&line, "blackbbs"));
    assert!(!allowed(&line, "vaultbbs"));
    for bad in [
        line.replace("live owner", "private only"),
        line.replace("#shared", "#local"),
        line.replace(&other, &id),
        line.replace("raven", "operator"),
        format!("{line}\r\nQUIT"),
    ] {
        assert!(!allowed(&bad, "blackbbs"));
    }
}

#[test]
#[ignore = "requires isolated #544 loopback Ergo with disposable credentials"]
fn live_loss_and_deadline() {
    let mut coalesced = native_link::Link::connect().unwrap();
    coalesced.check_coalesced();
    drop(coalesced);
    let mut socket = native_link::Link::connect().unwrap();
    socket.check_loss();
    let mut fresh = native_link::Link::connect().unwrap();
    fresh.check_deadline();
}
