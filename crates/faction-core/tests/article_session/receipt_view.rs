//! #561 staged view. Received bytes enter only through Offline::receive.
use super::*;
use faction_terminal::{Message, MessagePage};

struct View {
    generation: Generation,
    id: String,
    index: usize,
    room: i64,
    offset: usize,
    closed: bool,
}

impl View {
    fn open(reader: &mut Offline, now: u64, index: usize, room: i64) -> Result<Self, Failure> {
        reader.check(now)?;
        if room != 1 {
            return Err(Stop);
        }
        reader
            .endpoint
            .site
            .board
            .posts(&reader.endpoint.site.author, room, 0)
            .map_err(|_| Stop)?;
        let active = reader.endpoint.active.as_ref().ok_or(Stop)?;
        let (id, body) = active.receipts.get(index).ok_or(Stop)?;
        if body.is_none() {
            return Err(Stop);
        }
        Ok(Self {
            generation: active.publisher.generation().clone(),
            id: id.clone(),
            index,
            room,
            offset: 0,
            closed: false,
        })
    }

    fn page(&mut self, reader: &mut Offline, now: u64) -> Result<MessagePage, Failure> {
        let result = self.current_page(reader, now);
        if result.is_err() {
            self.closed = true;
            self.offset = 0;
        }
        result
    }

    fn current_page(&mut self, reader: &mut Offline, now: u64) -> Result<MessagePage, Failure> {
        if self.closed || self.room != 1 {
            return Err(Stop);
        }
        reader.check(now)?;
        reader
            .endpoint
            .site
            .board
            .posts(&reader.endpoint.site.author, self.room, 0)
            .map_err(|_| Stop)?;
        let active = reader.endpoint.active.as_ref().ok_or(Stop)?;
        if active.publisher.generation() != &self.generation {
            return Err(Stop);
        }
        let (id, wire) = active.receipts.get(self.index).ok_or(Stop)?;
        if id != &self.id {
            return Err(Stop);
        }
        let wire = wire.as_ref().ok_or(Stop)?;
        if wire.len() > 4096 {
            return Err(Stop);
        }
        let article = Article::parse(wire.as_bytes()).map_err(|_| Stop)?;
        // Test board names are a mapping of the already verified peer ID.
        let peer = PEERS[1 - reader.endpoint.side];
        let origin = if peer == PEERS[A] {
            "anonymous@blackout"
        } else {
            "anonymous@vault"
        };
        let page = Message {
            room: self.room,
            id: self.index as i64 + 1,
            author: origin,
            reply_to: None,
            body: article.body(),
        }
        .page(40, 18, self.offset)
        .map_err(|_| Stop)?;
        if let Some(next) = page.next {
            self.offset = next;
        } else {
            self.closed = true;
        }
        Ok(page)
    }
}

fn pair() -> (Offline, Offline, Owned) {
    let (mut a, mut b, owned) = super::super::super::boards();
    super::super::super::connect(&mut a, &mut b);
    (
        Offline::new(a, [0x61; 16], 0),
        Offline::new(b, [0x61; 16], 0),
        owned,
    )
}
fn deliver(a: &mut Offline, b: &mut Offline, text: &str) {
    let post = a.endpoint.site.post(text);
    assert!(a.endpoint.stage(post));
    a.prepare(0).unwrap();
    while a.pending() {
        let chunk = a.send(0, 64).unwrap();
        b.receive(0, &chunk).unwrap();
    }
}
fn body() -> String {
    (0..90).map(|n| format!("word{n:03} ")).collect::<String>() + " FINAL561"
}

#[test]
fn complete_receipt_only_and_local_read_state_preserved() {
    let (mut a, mut b, _owned) = pair();
    let first = b.endpoint.site.post("local read561");
    b.endpoint
        .site
        .board
        .mark_read(&b.endpoint.site.author, 1, first)
        .unwrap();
    b.endpoint.site.post("local unread561");
    let before = b.endpoint.site.local();
    let unread = b
        .endpoint
        .site
        .board
        .unread_cursor(&b.endpoint.site.author, 1)
        .unwrap();
    assert!(View::open(&mut b, 0, 0, 1).is_err());
    let post = a.endpoint.site.post(&body());
    assert!(a.endpoint.stage(post));
    a.prepare(0).unwrap();
    let chunk = a.send(0, 64).unwrap();
    b.receive(0, &chunk).unwrap();
    assert!(View::open(&mut b, 0, 0, 1).is_err());
    while a.pending() {
        let chunk = a.send(0, 64).unwrap();
        b.receive(0, &chunk).unwrap();
    }
    assert!(View::open(&mut b, 0, 0, 2).is_err());
    let mut view = View::open(&mut b, 0, 0, 1).unwrap();
    let mut text = String::new();
    loop {
        let page = view.page(&mut b, 0).unwrap();
        text += &page.text;
        if page.next.is_none() {
            break;
        }
    }
    for n in 0..90 {
        assert_eq!(text.matches(&format!("word{n:03}")).count(), 1);
    }
    assert!(text.contains("FINAL561") && text.contains("anonymous@blackout"));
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
fn current_member_hidden_receipts_and_session_loss_cancel_pending_pages() {
    for event in 0..6 {
        let (mut a, mut b, _owned) = pair();
        deliver(&mut a, &mut b, &body());
        let mut view = View::open(&mut b, 0, 0, 1).unwrap();
        assert!(view.page(&mut b, 0).unwrap().next.is_some());
        match event {
            0 => b.endpoint.hide(0),
            1 => b
                .endpoint
                .site
                .board
                .set_status(&b.endpoint.site.root, "raven", Status::Pending)
                .unwrap(),
            2 => b.stop(),
            3 => {
                b.check(15_000).unwrap_err();
            }
            4 => {
                let snapshot = _owned.0.join("snapshot");
                let restored = _owned.0.join("restore");
                b.endpoint.site.board.export_local(&snapshot).unwrap();
                b.endpoint.restore(&snapshot, &restored);
            }
            _ => {
                b.endpoint.hide(0);
                assert_eq!(b.endpoint.active.as_ref().unwrap().receipts.len(), 1);
            }
        }
        assert!(view.page(&mut b, 0).is_err());
        assert!(view.closed);
        assert!(view.page(&mut b, 0).is_err());
        if event == 0 || event == 5 {
            assert!(View::open(&mut b, 0, 0, 1).is_err());
        }
    }
}

#[test]
fn fresh_invitation_and_consent_never_revive_old_view_or_history() {
    let (mut a, mut b, _owned) = pair();
    deliver(&mut a, &mut b, &body());
    let mut old = View::open(&mut b, 0, 0, 1).unwrap();
    let prior = a.endpoint.site.post("old history");
    a.stop();
    b.stop();
    super::super::super::connect(&mut a.endpoint, &mut b.endpoint);
    assert!(!a.endpoint.stage(prior));
    let mut a = Offline::new(a.endpoint, [0x62; 16], 0);
    let mut b = Offline::new(b.endpoint, [0x62; 16], 0);
    assert!(View::open(&mut b, 0, 0, 1).is_err());
    deliver(&mut a, &mut b, "fresh future consent");
    assert!(old.page(&mut b, 0).is_err());
    let mut fresh = View::open(&mut b, 0, 0, 1).unwrap();
    assert!(
        fresh
            .page(&mut b, 0)
            .unwrap()
            .text
            .contains("fresh future consent")
    );
}

#[test]
fn terminal_controls_are_inert_and_reflection_never_becomes_a_receipt() {
    let (mut a, mut b, _owned) = pair();
    let packet = b.endpoint.publish("local export");
    assert_eq!(b.endpoint.read(&packet), Err(Stop));
    assert!(View::open(&mut b, 0, 0, 1).is_err());
    let (mut a2, mut b2, _second) = pair();
    deliver(&mut a2, &mut b2, "[31m safe unicode café");
    let wire = b2.endpoint.active.as_ref().unwrap().receipts[0]
        .1
        .as_ref()
        .unwrap();
    let article = Article::parse(wire.as_bytes()).unwrap();
    assert!(Article::new(article.headers().clone(), "\x1b[31m".into()).is_err());
    let mut view = View::open(&mut b2, 0, 0, 1).unwrap();
    assert!(!view.page(&mut b2, 0).unwrap().text.contains('\x1b'));
    a.stop();
}

#[test]
#[ignore = "isolated real PTY driven by check_receipt_view.py"]
fn terminal_session() {
    use std::io::{BufRead, Write};
    let (mut a, mut b, _owned) = pair();
    deliver(&mut a, &mut b, &body());
    let first = b.endpoint.site.post("local read561");
    b.endpoint
        .site
        .board
        .mark_read(&b.endpoint.site.author, 1, first)
        .unwrap();
    b.endpoint.site.post("local unread561");
    let before = b.endpoint.site.local();
    let unread = b
        .endpoint
        .site
        .board
        .unread_cursor(&b.endpoint.site.author, 1)
        .unwrap();
    assert!(std::io::IsTerminal::is_terminal(&std::io::stdin()));
    let mut revoked = false;
    let ansi = std::env::var("RECEIPT_ANSI").unwrap() == "1";
    let clear = if ansi {
        "\x1b[2J\x1b[H".to_string()
    } else {
        "\n".repeat(18)
    };
    let mut view = View::open(&mut b, 0, 0, 1).unwrap();
    let mut now = 0;
    println!("READER561 START");
    std::io::stdout().flush().unwrap();
    let input = std::io::stdin();
    let mut input = input.lock();
    let events = std::path::PathBuf::from(std::env::var_os("RECEIPT_EVENTS").unwrap());
    loop {
        let (command, control) = if events.exists() {
            let command = std::fs::read_to_string(&events).unwrap();
            std::fs::remove_file(&events).unwrap();
            (command, true)
        } else {
            let mut fds = [rustix::event::PollFd::new(
                &input,
                rustix::event::PollFlags::IN,
            )];
            rustix::event::poll(
                &mut fds,
                Some(&rustix::event::Timespec {
                    tv_sec: 0,
                    tv_nsec: 10_000_000,
                }),
            )
            .unwrap();
            if fds[0].revents().is_empty() {
                continue;
            }
            let mut command = String::new();
            if input.read_line(&mut command).unwrap() == 0 {
                break;
            }
            (command.trim_end_matches(['\r', '\n']).to_string(), false)
        };
        if !control && !matches!(command.as_str(), "open" | "next" | "quit") {
            panic!("member input cannot issue controller events");
        }
        match command.as_str() {
            "open" | "next" if !control => {}
            "hide" => b.endpoint.hide(0),
            "revoke" => {
                b.endpoint
                    .site
                    .board
                    .set_status(&b.endpoint.site.root, "raven", Status::Pending)
                    .unwrap();
                revoked = true;
            }
            "expire" => now = 15_000,
            "remove" => b.stop(),
            "restore" => {
                let snapshot = _owned.0.join("reader-snapshot");
                let restored = _owned.0.join("reader-restore");
                b.endpoint.site.board.export_local(&snapshot).unwrap();
                b.endpoint.restore(&snapshot, &restored);
            }
            "quit" => break,
            _ => panic!("unexpected scripted command"),
        }
        let page = view.page(&mut b, now);
        print!("{clear}");
        match page {
            Ok(page) => {
                print!(
                    "Paired trust; operators can read text\nSession only; copies can persist\n{}",
                    page.text
                );
            }
            Err(_) => print!("Shared view ended. Stale input denied.\n"),
        }
        println!("READER561 READY");
        std::io::stdout().flush().unwrap();
    }
    print!("{clear}");
    if revoked {
        assert!(
            b.endpoint
                .site
                .board
                .posts(&b.endpoint.site.author, 1, 0)
                .is_err()
        );
        println!("LOCAL ACCESS DENIED561");
    } else {
        assert_eq!(b.endpoint.site.local(), before);
        assert_eq!(
            b.endpoint
                .site
                .board
                .unread_cursor(&b.endpoint.site.author, 1)
                .unwrap(),
            unread
        );
        assert!(unread > 0);
        println!("LOCAL READ561");
    }
    b.stop();
    println!("LOCAL RETURN561");
}

#[test]
fn qualified_origin_never_claims_an_exported_member_handle() {
    let (mut a, mut b, _owned) = pair();
    deliver(&mut a, &mut b, "private alias");
    let mut view = View::open(&mut b, 0, 0, 1).unwrap();
    let page = view.page(&mut b, 0).unwrap();
    assert!(!page.text.contains("raven@"));
    assert!(page.text.contains("anonymous@blackout"));
    deliver(&mut b, &mut a, "other anonymous author");
    let mut reverse = View::open(&mut a, 0, 0, 1).unwrap();
    let page = reverse.page(&mut a, 0).unwrap();
    assert!(page.text.contains("anonymous@vault"));
    assert!(!page.text.contains("raven@"));
}
