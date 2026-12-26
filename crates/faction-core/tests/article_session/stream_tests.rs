//! Independent byte-stream controls for #541. Only bytes cross the driver.
use super::*;

struct Fragmented<'a> {
    remaining: &'a [u8],
    calls: usize,
}
impl<'a> Fragmented<'a> {
    fn new(remaining: &'a [u8]) -> Self {
        Self {
            remaining,
            calls: 0,
        }
    }
}
impl std::io::Read for Fragmented<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        assert!(buffer.len() <= 111);
        self.calls += 1;
        let count = buffer.len().min(self.remaining.len()).min(3);
        buffer[..count].copy_from_slice(&self.remaining[..count]);
        self.remaining = &self.remaining[count..];
        Ok(count)
    }
}

#[test]
fn fragmented_reads_deliver_only_after_both_complete_streams() {
    let (mut a, mut b, _dir) = boards();
    connect(&mut a, &mut b);
    let packet = a.publish("fragmented");
    let (article, mut proof) = packet.streams().unwrap();
    assert_eq!(&article[..4], b"A541");
    assert_eq!(&article[4..20], &PEERS[A]);
    assert_eq!(&article[20..36], &PEERS[B]);
    assert_eq!(&article[111..], packet.record.wire.as_bytes());
    assert!(
        !article
            .windows(a.site.pass.len())
            .any(|v| v == a.site.pass.as_bytes())
    );
    drop(packet);
    let mut data = Fragmented::new(&article);
    let local = b.site.local();
    assert_eq!(b.read_streams(&mut data, &mut proof), Ok(New));
    assert!(data.calls > 30 && data.remaining.is_empty());
    assert_eq!(b.site.local(), local);
    assert_eq!(b.visible().len(), 1);
}

#[test]
fn malformed_streams_stop_without_allocating_unbounded_input() {
    let (mut a, mut b, _dir) = boards();
    for fault in 0..16 {
        connect(&mut a, &mut b);
        let packet = a.publish("stream fault");
        let (mut article, mut proof) = packet.streams().unwrap();
        match fault {
            0 => article.clear(),
            1 => {
                article.pop();
            }
            2 => article.push(0),
            3 => article[0] = 0,
            4 => article[109..111].copy_from_slice(&4097u16.to_be_bytes()),
            5 => article[108] = 0,
            6 => article[108] = 17,
            7 => article[44] = b'z',
            8 => article[111] = 0xff,
            9 => article[111] ^= 1,
            _ => proof.fault(fault - 10),
        }
        assert_eq!(
            b.read_streams(&mut Fragmented::new(&article), &mut proof),
            Err(Stop),
            "fault {fault}"
        );
        assert!(b.off());
        assert_eq!(b.read(&packet), Err(Stop));
        a.stop();
    }
}

#[test]
fn streams_keep_session_limits_and_stop_prior_session_reflections() {
    let (mut a, mut b, _dir) = boards();
    connect(&mut a, &mut b);
    let mut retained = None;
    for position in 1..=16 {
        for side in [A, B] {
            let (sender, reader) = if side == A {
                (&mut a, &mut b)
            } else {
                (&mut b, &mut a)
            };
            let packet = sender.publish(&"é".repeat(480));
            let (article, mut proof) = packet.streams().unwrap();
            assert!(article.len() <= 4207);
            assert_eq!(
                reader.read_streams(&mut Fragmented::new(&article), &mut proof),
                Ok(New)
            );
            let (_, mut repeated) = packet.streams().unwrap();
            assert_eq!(
                reader.read_streams(&mut article.as_slice(), &mut repeated),
                Ok(Duplicate)
            );
            assert_eq!(reader.visible().len(), position);
            retained = Some((article, packet.streams().unwrap().1));
        }
    }
    for endpoint in [&mut a, &mut b] {
        endpoint.hide(0);
        endpoint.withdraw(1);
        let post = endpoint.site.post("seventeenth");
        assert!(endpoint.stage(post));
        assert!(matches!(endpoint.release(), Err(Full)));
        assert_eq!(endpoint.exports(), 16);
        endpoint.stop();
        assert!(endpoint.off());
    }
    connect(&mut a, &mut b);
    let (article, mut proof) = retained.unwrap();
    assert_eq!(
        a.read_streams(&mut article.as_slice(), &mut proof),
        Err(Stop)
    );
    assert!(a.off());
}

#[test]
fn old_article_cannot_use_a_fresh_publication_stream_after_removal() {
    let (mut a, mut b, _dir) = boards();
    connect(&mut a, &mut b);
    let old = a.publish("old history");
    a.stop();
    b.stop();
    connect(&mut a, &mut b);
    let mut fresh = b.publish("new author consent");
    fresh.record.wire = old.record.wire;
    let (article, mut proof) = fresh.streams().unwrap();
    assert_eq!(
        a.read_streams(&mut article.as_slice(), &mut proof),
        Err(Stop)
    );
    assert!(a.off());
}

#[test]
fn interrupted_streams_stop_in_one_call() {
    struct Interrupted(usize);
    impl std::io::Read for Interrupted {
        fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
            self.0 += 1;
            assert_eq!(self.0, 1);
            Err(std::io::ErrorKind::Interrupted.into())
        }
    }
    let (mut a, mut b, _dir) = boards();
    connect(&mut a, &mut b);
    let (_, mut proof) = a.publish("no busy loop").streams().unwrap();
    let mut input = Interrupted(0);
    assert_eq!(b.read_streams(&mut input, &mut proof), Err(Stop));
    assert_eq!(input.0, 1);
    assert!(b.off());
}

#[test]
fn stream_gaps_and_equal_position_old_histories_stop() {
    let (mut a, mut b, _dir) = boards();
    connect(&mut a, &mut b);
    let old = a.publish("old position one");
    let gap = a.publish("position two");
    let (article, mut proof) = gap.streams().unwrap();
    assert_eq!(
        b.read_streams(&mut article.as_slice(), &mut proof),
        Err(Stop)
    );
    assert!(b.off());
    a.stop();
    connect(&mut a, &mut b);
    let current = a.publish("different position one");
    assert_eq!(old.record.position, current.record.position);
    let (article, mut proof) = old.streams().unwrap();
    assert_eq!(
        b.read_streams(&mut article.as_slice(), &mut proof),
        Err(Stop)
    );
    assert!(b.off());
    let (article, mut proof) = current.streams().unwrap();
    assert_eq!(
        b.read_streams(&mut article.as_slice(), &mut proof),
        Err(Stop)
    );
}
