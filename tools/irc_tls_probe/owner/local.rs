// Appended only to the disposable faction-service source copy. The builder
// replaces OWNER_DISPATCH with the current owner's actual poll/dispatch body.
pub struct Owner {
    board: Board,
    clients: Vec<Client>,
    themes: faction_terminal::seasons::Themes,
    jobs: CredentialJobs,
    _jobs: mpsc::Receiver<Job>,
    _control: UnixStream,
    turn: usize,
    before: i64,
    armed: bool,
}

impl Owner {
    pub fn new(path: &Path, pass: &str) -> Self {
        let mut board = Board::open(path).unwrap();
        let root = board.authenticate("sysop", pass).unwrap();
        let member = board.authenticate("raven", pass).unwrap();
        let lease = board.chat_open(&member).unwrap();
        board.chat_create(&root, "#local548", true).unwrap();
        board.chat_allow(&root, "#local548", "raven", true).unwrap();
        board.chat_join(&lease, "#local548").unwrap();
        let tty = File::options()
            .read(true)
            .write(true)
            .open(std::env::var_os("LOCAL_PTY").unwrap())
            .unwrap();
        let ansi = std::env::var("ENDPOINT_MODE").unwrap() == "ansi";
        let (control, peer) = UnixStream::pair().unwrap();
        let mut client = Client::new(548, control, tty, "xterm", ansi).unwrap();
        client.session = Some(member);
        client.lease = Some(lease);
        client.channel = "#local548".into();
        client.state = State::Chat;
        client.ansi = ansi;
        client.dimensions = client.size();
        assert_eq!(client.dimensions, (40, 18));
        client.chat_prompt();
        let (jobs, receiver) = CredentialJobs::new();
        Self {
            board,
            clients: vec![client],
            themes: faction_terminal::seasons::Themes::fixed(Theme::default()),
            jobs,
            _jobs: receiver,
            _control: peer,
            turn: 0,
            before: 0,
            armed: false,
        }
    }

    pub fn arm(&mut self) {
        assert!(!self.armed);
        self.before = self
            .board
            .chat_read(self.clients[0].lease().unwrap(), "#local548", 0)
            .unwrap()
            .cursor;
        fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open("local-ready")
            .unwrap();
        self.armed = true;
    }

    pub fn progressed(&mut self) -> bool {
        assert!(self.armed);
        let client = &self.clients[0];
        assert!(!client.close);
        let page = self
            .board
            .chat_read(client.lease().unwrap(), "#local548", self.before)
            .unwrap();
        assert!(page.messages.len() <= 1);
        if let Some(message) = page.messages.first() {
            assert_eq!(message.author, "raven");
            assert_eq!(message.body, "local during retry");
            if client.output.is_empty() && client.cursor >= message.sequence {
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
        shared: Option<&File>,
    ) -> Result<(PollFlags, Sweep, bool)> {
        let mut board = &mut self.board;
        let mut clients = std::mem::take(&mut self.clients);
        let themes = &self.themes;
        let jobs = &self.jobs;
        let mut turn = self.turn;
        let session_seconds = 300;
        loop {
            // OWNER_DISPATCH
            let link = ready[clients.len() * 2];
            assert_eq!(clients.len(), 1);
            assert!(!clients[0].close);
            assert!(clients[0].input.len() <= INPUT);
            assert!(clients[0].output.len() <= OUTPUT);
            assert_eq!(jobs.pending.load(Ordering::Acquire), 0);
            self.clients = clients;
            self.turn = turn;
            return Ok((
                link,
                sweep,
                shared.is_some() && ready[3].contains(PollFlags::IN),
            ));
        }
    }
}

impl Drop for Owner {
    fn drop(&mut self) {
        for client in &mut self.clients {
            if let Some(lease) = client.lease.take() {
                self.board.chat_close(&lease).unwrap();
            }
        }
    }
}
