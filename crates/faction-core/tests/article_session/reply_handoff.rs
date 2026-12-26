//! #566 reply consent queued through the single-response path.
use super::*;

#[derive(Clone)]
pub(in crate::model::independent::endpoint::single) struct SourceBinding {
    binding: Binding,
    index: usize,
    id: String,
    room: i64,
}

impl SourceBinding {
    pub(in crate::model::independent::endpoint::single) fn check(
        &self,
        reader: &mut Offline,
        now: u64,
    ) -> Result<(), Failure> {
        Source {
            binding: self.binding.clone(),
            index: self.index,
            id: self.id.clone(),
            room: self.room,
        }
        .check(reader, now)
    }
}

pub(in crate::model::independent::endpoint::single) fn check_source(
    reader: &mut Offline,
    now: u64,
) -> Result<(), Failure> {
    let source = reader
        .session
        .as_ref()
        .and_then(|run| run.pending.as_ref())
        .and_then(|pending| pending.reply_source.clone());
    if let Some(source) = source {
        if source.check(reader, now).is_err() {
            reader.stop();
            return Err(Stop);
        }
    }
    Ok(())
}

// The controller must notify the endpoint after successful local removal.
// Retiring its active state prevents a second Board removal during teardown.
fn remove_invitation(reader: &mut Offline) -> Result<(), Failure> {
    let active = reader.endpoint.active.as_ref().ok_or(Stop)?;
    reader
        .endpoint
        .site
        .board
        .remove_invitation(&reader.endpoint.site.root, active.publisher.invitation())
        .map_err(|_| Stop)?;
    reader.endpoint.active = None;
    reader.endpoint.challenge = None;
    Ok(())
}

impl PendingReply {
    // The staged adapter factors the existing #564 confirmation into one
    // authorization function shared by direct and fragmented handoffs.
    pub(super) fn confirm(
        self,
        reader: &mut Offline,
        now: u64,
        approval: Option<&Offer>,
    ) -> Result<Delivery, Failure> {
        let (_, grant, wire) = self.authorize(reader, now, approval)?;
        let active = reader.endpoint.active.as_mut().ok_or(Stop)?;
        let delivery =
            active
                .publisher
                .release(&mut reader.endpoint.site, grant, &active.receipts)?;
        if delivery.record.wire != wire {
            return Err(Stop);
        }
        Ok(delivery)
    }

    fn queue(
        self,
        reader: &mut Offline,
        now: u64,
        approval: Option<&Offer>,
    ) -> Result<(), Failure> {
        if reader.pending() {
            return Err(Stop);
        }
        let (source, grant, wire) = self.authorize(reader, now, approval)?;
        reader.endpoint.active.as_mut().ok_or(Stop)?.pending = Some(grant);
        reader.prepare(now)?;
        let pending = reader
            .session
            .as_mut()
            .ok_or(Stop)?
            .pending
            .as_mut()
            .ok_or(Stop)?;
        if pending.record.wire != wire {
            reader.stop();
            return Err(Stop);
        }
        pending.reply_source = Some(SourceBinding {
            binding: source.binding,
            index: source.index,
            id: source.id,
            room: source.room,
        });
        Ok(())
    }
}

pub(in crate::model::independent::endpoint::single) fn queue_reply(
    reader: &mut Offline,
    now: u64,
    text: &str,
    approve: bool,
) -> Result<String, Failure> {
    let source = Source::open(reader, now, 0, 1)?;
    let post = source.compose(reader, now, text)?;
    let reply = PendingReply::open(source, reader, now, post)?;
    let approval = reply.offer.clone();
    reply.queue(reader, now, approve.then_some(&approval))?;
    Ok(approval.wire)
}

#[test]
fn approved_reverse_reply_is_fragmented_and_matches_exact_preview() {
    let (mut a, mut b, _owned) = pair();
    let read = b.endpoint.site.post("local read566");
    b.endpoint
        .site
        .board
        .mark_read(&b.endpoint.site.author, 1, read)
        .unwrap();
    b.endpoint.site.post("local unread566");
    deliver(&mut a, &mut b, "REMOTE566 source");
    let wire = queue_reply(&mut b, 0, "new deliberate answer", true).unwrap();
    let before = b.endpoint.site.local();
    let unread = b
        .endpoint
        .site
        .board
        .unread_cursor(&b.endpoint.site.author, 1)
        .unwrap();
    assert!(unread > 0);
    assert_eq!(b.endpoint.exports(), 1);
    assert!(a.endpoint.visible().is_empty());
    let mut fragments = 0;
    while b.pending() {
        let chunk = b.send(0, 3).unwrap();
        assert_eq!(chunk.binding.sender, PEERS[B]);
        assert_eq!(chunk.binding.recipient, PEERS[A]);
        let complete = !b.pending();
        assert_eq!(a.receive(0, &chunk), Ok(complete.then_some(New)));
        if !complete {
            assert!(a.endpoint.visible().is_empty());
        }
        fragments += 1;
    }
    assert!(fragments > 2);
    assert_eq!(a.endpoint.visible(), vec![wire.as_str()]);
    assert!(!wire.contains("REMOTE566"));
    let article = Article::parse(wire.as_bytes()).unwrap();
    assert_eq!(article.body(), "new deliberate answer");
    assert!(article.headers().references.is_empty());
    assert_eq!(b.endpoint.site.local(), before);
    assert_eq!(
        b.endpoint
            .site
            .board
            .unread_cursor(&b.endpoint.site.author, 1)
            .unwrap(),
        unread
    );
}

#[test]
fn partial_reply_stops_for_every_observed_authority_loss() {
    for event in 0..11 {
        let (mut a, mut b, owned) = pair();
        deliver(&mut a, &mut b, "source");
        queue_reply(&mut b, 0, "partial answer", true).unwrap();
        let post = b
            .session
            .as_ref()
            .unwrap()
            .pending
            .as_ref()
            .unwrap()
            .grant
            .0;
        let first = b.send(0, 64).unwrap();
        assert_eq!(a.receive(0, &first), Ok(None));
        assert!(a.endpoint.visible().is_empty());
        let mut now = 1;
        match event {
            0 => b.endpoint.hide(0),
            1 => b.endpoint.withdraw_at_source(post),
            2 => b.endpoint.moderate_at_source(post),
            3 => b
                .endpoint
                .site
                .board
                .set_status(&b.endpoint.site.root, "raven", Status::Pending)
                .unwrap(),
            4 => remove_invitation(&mut b).unwrap(),
            5 => now = EXPIRY,
            6 => {
                let snapshot = owned.0.join("snapshot");
                let restored = owned.0.join("restored");
                b.endpoint.site.board.export_local(&snapshot).unwrap();
                b.endpoint.restore(&snapshot, &restored);
            }
            7 => b.stop(),
            8 => b.session.as_mut().unwrap().binding.connection = [0x67; 16],
            9 => b.endpoint.active.as_mut().unwrap().receipts[0].0.push('x'),
            _ => b.endpoint.stop(),
        }
        assert!(matches!(b.send(now, 64), Err(Stop)), "event {event}");
        assert!(b.off());
        assert!(a.endpoint.visible().is_empty());
        a.stop();
        assert!(a.off());
    }
}

#[test]
fn source_loss_before_last_byte_prevents_completion() {
    let (mut a, mut b, _owned) = pair();
    deliver(&mut a, &mut b, "source");
    queue_reply(&mut b, 0, "last byte answer", true).unwrap();
    loop {
        let pending = b.session.as_ref().unwrap().pending.as_ref().unwrap();
        let remaining = pending.bytes.len() - pending.offset;
        if remaining == 1 {
            break;
        }
        let chunk = b.send(0, (remaining - 1).min(64)).unwrap();
        assert_eq!(a.receive(0, &chunk), Ok(None));
    }
    assert!(a.endpoint.visible().is_empty());
    b.endpoint.hide(0);
    assert!(matches!(b.send(0, 1), Err(Stop)));
    assert!(b.off());
    assert!(a.endpoint.visible().is_empty());
}

#[test]
fn cancelled_stale_and_repeated_approvals_do_not_queue_another_response() {
    let (mut a, mut b, _owned) = pair();
    deliver(&mut a, &mut b, "source");
    let reply = pending(&mut b, "answer");
    let old = reply.offer.clone();
    assert!(reply.queue(&mut b, 0, None).is_err());
    assert!(!b.pending());
    assert_eq!(b.endpoint.exports(), 0);
    let reply = PendingReply::open(source(&mut b), &mut b, 0, old.post).unwrap();
    assert!(reply.queue(&mut b, 0, Some(&old)).is_err());
    assert!(!b.pending());
    let reply = PendingReply::open(source(&mut b), &mut b, 0, old.post).unwrap();
    let approval = reply.offer.clone();
    reply.queue(&mut b, 0, Some(&approval)).unwrap();
    while b.pending() {
        let chunk = b.send(0, 64).unwrap();
        a.receive(0, &chunk).unwrap();
    }
    assert_eq!(a.endpoint.visible().len(), 1);
    b.endpoint.withdraw_at_source(old.post);
    let reply = PendingReply::open(source(&mut b), &mut b, 0, old.post).unwrap();
    let approval = reply.offer.clone();
    assert!(reply.queue(&mut b, 0, Some(&approval)).is_err());
    assert_eq!(b.endpoint.exports(), 1);
    assert!(!b.pending());
}

#[test]
fn session_exhaustion_and_new_generation_reject_old_reply_traffic() {
    let (mut a, mut b, _owned) = pair();
    deliver(&mut a, &mut b, "source");
    let mut old = None;
    for count in 1..=16 {
        queue_reply(&mut b, 0, "bounded answer", true).unwrap();
        while b.pending() {
            let chunk = b.send(0, 64).unwrap();
            if old.is_none() {
                old = Some(chunk.clone());
            }
            a.receive(0, &chunk).unwrap();
        }
        assert_eq!(b.endpoint.exports(), count);
    }
    assert!(queue_reply(&mut b, 0, "overflow answer", true).is_err());
    assert_eq!(b.endpoint.exports(), 16);
    a.stop();
    b.stop();
    super::super::super::super::connect(&mut a.endpoint, &mut b.endpoint);
    let mut a = Offline::new(a.endpoint, [0x68; 16], 0);
    assert!(matches!(a.receive(0, &old.unwrap()), Err(Stop)));
    assert!(a.off());
}
