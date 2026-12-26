//! #566 private TLS reply handoff using the existing #555 carrier.
use super::super::reply_consent::handoff::queue_reply;
use super::*;

fn source_article(a: &mut Native, b: &mut Native) {
    stage(a, "REMOTE566 received source");
    b.pull(0).unwrap();
    assert_eq!(a.read(0), Ok(None));
    while a.endpoint.pending() {
        a.fragment(0).unwrap();
        let complete = !a.endpoint.pending();
        assert_eq!(b.read(0), Ok(complete.then_some(New)));
    }
    assert_eq!(b.endpoint.endpoint.visible().len(), 1);
}

#[test]
fn exact_separately_consented_reply_crosses_the_same_mutual_tls_session() {
    let (mut a, mut b, _owned) = pair();
    let read = b.endpoint.endpoint.site.post("local read566");
    b.endpoint
        .endpoint
        .site
        .board
        .mark_read(&b.endpoint.endpoint.site.author, 1, read)
        .unwrap();
    b.endpoint.endpoint.site.post("local unread566");
    source_article(&mut a, &mut b);
    let now = b.checked_time(0).unwrap();
    let wire = queue_reply(&mut b.endpoint, now, "new TLS answer566", true).unwrap();
    let local = b.endpoint.endpoint.site.local();
    let unread = b
        .endpoint
        .endpoint
        .site
        .board
        .unread_cursor(&b.endpoint.endpoint.site.author, 1)
        .unwrap();
    assert!(unread > 0);
    let bytes = b
        .endpoint
        .session
        .as_ref()
        .unwrap()
        .pending
        .as_ref()
        .unwrap()
        .bytes
        .len();
    a.pull(0).unwrap();
    assert_eq!(b.read(0), Ok(None));
    let mut fragments = 0;
    while b.endpoint.pending() {
        b.fragment(0).unwrap();
        let complete = !b.endpoint.pending();
        assert_eq!(a.read(0), Ok(complete.then_some(New)));
        if !complete {
            assert!(a.endpoint.endpoint.visible().is_empty());
        }
        fragments += 1;
    }
    assert!(fragments > 1);
    assert_eq!(b.bytes_sent, bytes);
    assert_eq!(a.endpoint.endpoint.visible(), vec![wire.as_str()]);
    assert_eq!(b.endpoint.endpoint.exports(), 1);
    assert_eq!(b.endpoint.endpoint.site.local(), local);
    assert_eq!(
        b.endpoint
            .endpoint
            .site
            .board
            .unread_cursor(&b.endpoint.endpoint.site.author, 1)
            .unwrap(),
        unread
    );
    assert!(!wire.contains("REMOTE566"));
    assert!(
        Article::parse(wire.as_bytes())
            .unwrap()
            .headers()
            .references
            .is_empty()
    );
    a.end();
    assert_eq!(b.read(0), Err(Stop));
    assert!(a.endpoint.off() && b.endpoint.off());
}

#[test]
fn hidden_source_or_withdrawn_reply_stops_tls_without_partial_display() {
    for hidden in [true, false] {
        let (mut a, mut b, _owned) = pair();
        source_article(&mut a, &mut b);
        let now = b.checked_time(0).unwrap();
        queue_reply(&mut b.endpoint, now, "partial TLS answer566", true).unwrap();
        let post = b
            .endpoint
            .session
            .as_ref()
            .unwrap()
            .pending
            .as_ref()
            .unwrap()
            .grant
            .0;
        a.pull(0).unwrap();
        assert_eq!(b.read(0), Ok(None));
        b.fragment(0).unwrap();
        assert_eq!(a.read(0), Ok(None));
        assert!(a.endpoint.endpoint.visible().is_empty());
        let sent = b.bytes_sent;
        if hidden {
            b.endpoint.endpoint.hide(0);
        } else {
            b.endpoint.endpoint.withdraw_at_source(post);
        }
        assert_eq!(b.fragment(1), Err(Stop));
        assert_eq!(b.bytes_sent, sent);
        assert!(a.endpoint.endpoint.visible().is_empty());
        assert_eq!(a.read(1), Err(Stop));
        assert!(a.endpoint.off() && b.endpoint.off());
        assert!(a.endpoint.endpoint.active.is_none());
    }
}
