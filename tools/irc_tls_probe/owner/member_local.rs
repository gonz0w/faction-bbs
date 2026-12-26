// Appended only to the staged service. Both local and shared input use Client.
use faction_core::shared_chat::independent::owner554::{MemberGate, MemberIdentity, Socket};
use faction_core::shared_chat::independent::{Outbound, WriteKey, WriteProgress};
use faction_core::shared_chat::{Preview, Side};
type Event = WriteKey;
type Join = ();
#[path = "../../faction-pages/src/shared_chat/interaction.rs"]
mod interaction;
use interaction::{Action as SharedAction, Backend, Interaction};

struct Member<'a> {
    board: &'a mut Board,
    lease: &'a ChatLease,
    gate: &'a mut MemberGate,
    id: Socket,
    control: &'a mut Option<Outbound>,
}
impl Backend for Member<'_> {
    fn preview(&mut self) -> Option<Preview> {
        self.gate.preview(self.board, self.lease, self.id).ok()
    }
    fn decline(&mut self, _: Preview) {}
    fn confirm(&mut self, preview: Preview) -> Option<Join> {
        *self.control = Some(
            self.gate
                .confirm(self.board, self.lease, self.id, preview)
                .ok()?,
        );
        Some(())
    }
    fn validate(&mut self, _: &Join) -> bool {
        self.gate.current(self.board, self.lease, self.id)
    }
    fn leave(&mut self, _: &Join) {
        self.gate.close(self.id);
    }
    fn send(&mut self, _: &Join, body: &str) -> Option<Event> {
        self.gate.queue(self.board, self.lease, self.id, body).ok()
    }
}

pub struct Owner {
    board: Board,
    clients: Vec<Client>,
    member_identity: MemberIdentity,
    themes: faction_terminal::seasons::Themes,
    jobs: CredentialJobs,
    _jobs: mpsc::Receiver<Job>,
    _controls: Vec<UnixStream>,
    turn: usize,
    before: i64,
    armed: bool,
    gate: MemberGate,
    id: Option<Socket>,
    prompt: Interaction,
    commands: std::collections::VecDeque<Option<WriteKey>>,
    control: Option<Outbound>,
    withdrawals: usize,
    root: PathBuf,
}
impl Owner {
    pub fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "service554-{}",
            faction_core::request_id().unwrap()
        ));
        fs::DirBuilder::new().mode(0o700).create(&root).unwrap();
        fs::write(root.join("OWNED"), "554").unwrap();
        let mut board = Board::open(&root).unwrap();
        let pass = faction_core::request_id().unwrap();
        board.bootstrap("sysop", &pass).unwrap();
        let actor = board.authenticate("sysop", &pass).unwrap();
        board.register("raven", &pass).unwrap();
        board.set_status(&actor, "raven", Status::Approved).unwrap();
        board.chat_create(&actor, "#shared", true).unwrap();
        board.chat_create(&actor, "#local548", true).unwrap();
        for channel in ["#shared", "#local548"] {
            board.chat_allow(&actor, channel, "raven", true).unwrap();
        }
        let ansi = std::env::var("ENDPOINT_MODE").unwrap() == "ansi";
        let mut clients = Vec::new();
        let mut controls = Vec::new();
        for (index, device, channel) in [
            (554, "ENDPOINT_PTY", "#shared"),
            (548, "LOCAL_PTY", "#local548"),
        ] {
            let session = board.authenticate("raven", &pass).unwrap();
            let lease = board.chat_open(&session).unwrap();
            board.chat_join(&lease, channel).unwrap();
            if index == 554 {
                board
                    .chat_send(&lease, channel, 1, "private only", ChatKind::Say)
                    .unwrap();
            }
            let cursor = board.chat_read(&lease, channel, 0).unwrap().cursor;
            let tty = File::options()
                .read(true)
                .write(true)
                .open(std::env::var_os(device).unwrap())
                .unwrap();
            let (control, peer) = UnixStream::pair().unwrap();
            let mut client = Client::new(index, control, tty, "xterm", ansi).unwrap();
            client.session = Some(session);
            client.lease = Some(lease);
            client.channel = channel.into();
            client.cursor = cursor;
            client.request = if index == 554 { 2 } else { 1 };
            client.state = State::Chat;
            client.ansi = ansi;
            client.dimensions = client.size();
            assert_eq!(client.dimensions, (40, 18));
            client.owner_input = index == 554;
            client.chat_prompt();
            clients.push(client);
            controls.push(peer);
        }
        let gate = MemberGate::new(
            &mut board,
            actor,
            if std::env::var("FACTION_IRC_SIDE").unwrap() == "blackbbs" {
                Side::Owner
            } else {
                Side::Subscriber
            },
        )
        .unwrap();
        let (jobs, receiver) = CredentialJobs::new();
        let member_identity = MemberIdentity::capture(
            clients[0].session.as_ref().unwrap(),
            clients[0].lease().unwrap(),
        )
        .unwrap();
        Self {
            board,
            clients,
            member_identity,
            themes: faction_terminal::seasons::Themes::fixed(Theme::default()),
            jobs,
            _jobs: receiver,
            _controls: controls,
            turn: 0,
            before: 0,
            armed: false,
            gate,
            id: None,
            prompt: Interaction::new(),
            commands: Default::default(),
            control: None,
            withdrawals: 0,
            root,
        }
    }
    fn current_id(&self) -> Socket {
        self.id.unwrap()
    }
    pub fn open(&mut self) -> Socket {
        if self.id.is_some() {
            self.clients[0].chat_prompt();
        }
        let id = self.gate.open();
        self.id = Some(id);
        id
    }
    pub fn establish(&mut self, id: Socket, verified: bool, lines: &[String]) {
        self.gate.establish(id, verified, lines).unwrap();
    }
    pub fn offer(&mut self, id: Socket) -> Outbound {
        self.gate.offer(&mut self.board, id).unwrap()
    }
    pub fn incoming(&mut self, id: Socket, line: &str) -> Option<Outbound> {
        self.gate
            .incoming(&mut self.board, self.clients[0].lease().unwrap(), id, line)
            .unwrap()
    }
    pub fn withdraw(&mut self, id: Socket) -> Outbound {
        self.gate.withdraw(&mut self.board, id).unwrap()
    }
    pub fn close(&mut self, id: Socket) {
        self.gate.close(id);
    }
    pub fn queue(&mut self, id: Socket, body: &str) -> faction_core::Result<WriteKey> {
        self.gate
            .queue(&mut self.board, self.clients[0].lease().unwrap(), id, body)
    }
    pub fn write(
        &mut self,
        id: Socket,
        key: &WriteKey,
        writer: impl FnOnce(&[u8]) -> std::io::Result<usize>,
    ) -> faction_core::Result<WriteProgress> {
        self.gate.write(
            &mut self.board,
            self.clients[0].lease().unwrap(),
            id,
            key,
            writer,
        )
    }
    pub fn current(&mut self, id: Socket) -> bool {
        self.gate
            .current(&mut self.board, self.clients[0].lease().unwrap(), id)
    }
    pub fn retired(&self) {
        assert!(self.gate.retired());
    }
    pub fn retire(&mut self, withdrawal: Option<Vec<u8>>) {
        if let Some(id) = self.id {
            if let Some(raw) = withdrawal {
                let verified = std::str::from_utf8(&raw).is_ok_and(|line| {
                    self.gate
                        .incoming(&mut self.board, self.clients[0].lease().unwrap(), id, line)
                        .is_ok_and(|response| response.is_none())
                });
                if verified {
                    self.withdrawals += 1;
                }
            }
            self.gate.close(id);
        }
        self.control = None;
        // These keys carry no bytes or authority. Discard any old shared send
        // while preserving a just-processed explicit local-return command.
        self.commands.retain(Option::is_none);
    }
    pub fn checked_withdrawal(&self) {
        assert_eq!(self.withdrawals, 1);
    }
    pub fn private_only(&mut self) {
        let rows = self
            .board
            .chat_read(self.clients[0].lease().unwrap(), "#shared", 0)
            .unwrap();
        assert!(rows.messages.len() <= 3);
        assert_eq!(rows.messages[0].body, "private only");
        if rows.messages.len() >= 2 {
            assert_eq!(rows.messages[1].body, "local before");
        }
        if rows.messages.len() == 3 {
            assert_eq!(rows.messages[2].body, "local restored");
        }
    }
    pub fn assert_local_return(&mut self) {
        self.private_only();
        let rows = self
            .board
            .chat_read(self.clients[0].lease().unwrap(), "#shared", 0)
            .unwrap();
        assert_eq!(rows.messages.len(), 3);
        assert_eq!(rows.messages[2].body, "local restored");
    }
    pub fn control(&mut self) -> Outbound {
        self.control.take().unwrap()
    }
    pub fn take_command(&mut self) -> Option<Option<WriteKey>> {
        self.commands.pop_front()
    }
    fn handle(&mut self, text: String) {
        let c = &mut self.clients[0];
        assert!(c.session.is_some());
        let id = self.id.unwrap();
        let mut member = Member {
            board: &mut self.board,
            lease: c.lease().unwrap(),
            gate: &mut self.gate,
            id,
            control: &mut self.control,
        };
        let action = self.prompt.submit(&mut member, &text);
        let mut key = None;
        match action {
            SharedAction::Notice(message) => {
                for line in message.lines() {
                    for row in line.as_bytes().chunks(39) {
                        c.queue(std::str::from_utf8(row).unwrap());
                        c.queue("\n");
                    }
                }
            }
            SharedAction::Send(sent) => {
                c.queue("Queued\n");
                key = Some(sent);
            }
            SharedAction::Poll => {
                match self.gate.display(&mut self.board, c.lease().unwrap(), id) {
                    Ok(line) => c.queue(&format!("{}: {}\n", line.origin, line.body)),
                    Err(_) => c.queue("No shared line ready.\n"),
                }
            }
            SharedAction::Local => {
                c.owner_label = None;
                c.owner_input = false;
                if text == "/local" {
                    c.queue("Local chat restored\n");
                    c.chat_prompt();
                } else {
                    c.line(
                        &text,
                        &mut self.board,
                        &self.jobs,
                        self.themes.get(c.theme_index),
                    )
                    .unwrap();
                }
                c.owner_input = true;
            }
            SharedAction::Quit => panic!("unexpected exit"),
        }
        c.owner_label = self.prompt.label().map(str::to_owned);
        if matches!(self.prompt.state, interaction::State::Confirm(_)) {
            // Queue the label only after all preview rows have drained and
            // queued input has been discarded. A displayed answer stays live.
            c.owner_flush = true;
        } else if let Some(label) = &c.owner_label {
            let label = label.clone();
            c.queue(&label);
        }
        assert!(self.commands.len() < 1);
        self.commands.push_back(key);
    }
    pub fn arm(&mut self) {
        assert!(!self.armed);
        self.before = self
            .board
            .chat_read(self.clients[1].lease().unwrap(), "#local548", 0)
            .unwrap()
            .cursor;
        fs::File::create_new("local-ready").unwrap();
        self.armed = true;
    }
    pub fn progressed(&mut self) -> bool {
        if !self.armed {
            return false;
        }
        let c = &self.clients[1];
        let rows = self
            .board
            .chat_read(c.lease().unwrap(), "#local548", self.before)
            .unwrap();
        assert!(rows.messages.len() <= 1);
        if let Some(line) = rows.messages.first() {
            assert_eq!(line.author, "raven");
            assert_eq!(line.body, "local during retry");
            if c.output.is_empty() && c.cursor >= line.sequence {
                self.armed = false;
                return true;
            }
        }
        false
    }
    pub fn cycle(
        &mut self,
        socket: &std::net::TcpStream,
        interest: PollFlags,
        _shared: Option<&File>,
    ) -> Result<(PollFlags, Sweep, bool)> {
        let mut board = &mut self.board;
        let mut clients = std::mem::take(&mut self.clients);
        let themes = &self.themes;
        let jobs = &self.jobs;
        let mut turn = self.turn;
        let session_seconds = 300;
        loop {
            // OWNER_DISPATCH
            let events = ready[clients.len() * 2];
            assert_eq!(clients.len(), 2);
            assert!(self.member_identity.matches(
                clients[0].session.as_ref().unwrap(),
                clients[0].lease().unwrap()
            ));
            for c in &clients {
                assert!(!c.close);
                assert!(c.input.len() <= INPUT && c.output.len() <= OUTPUT);
                assert!(c.session.is_some() && c.lease.is_some());
            }
            assert_eq!(jobs.pending.load(Ordering::Acquire), 0);
            self.clients = clients;
            self.turn = turn;
            if let Some(text) = self.clients[0].owner_lines.pop_front() {
                self.handle(text);
            }
            return Ok((events, sweep, false));
        }
    }
}
impl Drop for Owner {
    fn drop(&mut self) {
        if let Some(id) = self.id {
            self.gate.close(id);
        }
        for c in &mut self.clients {
            if let Some(lease) = c.lease.take() {
                self.board.chat_close(&lease).unwrap();
            }
        }
        self.clients.clear();
        assert!(self.root.join("OWNED").is_file());
        fs::remove_dir_all(&self.root).unwrap();
        assert!(!self.root.exists());
    }
}
