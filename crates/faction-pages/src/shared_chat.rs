//! Explicit terminal consent for an injected shared conversation.
//!
//! This interaction owns no local draft, history, peer, transport or Board. A
//! caller must opt in by supplying the adapter and must call `exit` on chat exit.
use faction_core::shared_chat::{Event, Join, Preview, SharedChat, Side};
use faction_core::{Board, ChatLease};

mod interaction;
pub use interaction::Action;
use interaction::{Backend, Interaction, State};

struct LocalPair<'a> {
    side: Side,
    board: &'a mut Board,
    lease: &'a ChatLease,
    chat: &'a mut SharedChat,
}

impl Backend for LocalPair<'_> {
    fn preview(&mut self) -> Option<Preview> {
        self.chat.preview(self.side, self.board, self.lease).ok()
    }
    fn decline(&mut self, preview: Preview) {
        self.chat.decline(preview)
    }
    fn confirm(&mut self, preview: Preview) -> Option<Join> {
        self.chat.confirm(self.board, self.lease, preview).ok()
    }
    fn validate(&mut self, join: &Join) -> bool {
        self.chat.validate(self.board, self.lease, join).is_ok()
    }
    fn leave(&mut self, join: &Join) {
        let _ = self.chat.leave(self.board, self.lease, join);
    }
    fn send(&mut self, join: &Join, body: &str) -> Option<Event> {
        self.chat.send(self.board, self.lease, join, body).ok()
    }
}

pub struct Prompt {
    side: Side,
    interaction: Interaction,
}

impl Prompt {
    pub fn new(side: Side) -> Self {
        Self {
            side,
            interaction: Interaction::new(),
        }
    }
    pub fn label(&self) -> Option<&str> {
        self.interaction.label()
    }
    pub fn joined(&self) -> bool {
        self.interaction.joined()
    }
    pub fn submit(
        &mut self,
        board: &mut Board,
        lease: &ChatLease,
        chat: &mut SharedChat,
        input: &str,
    ) -> Action {
        self.interaction.submit(
            &mut LocalPair {
                side: self.side,
                board,
                lease,
                chat,
            },
            input,
        )
    }

    /// A checked received line is inert text, never another input command.
    /// Classic escaping also covers Unicode format and zero-width scalars.
    pub fn receive(
        &mut self,
        board: &mut Board,
        lease: &ChatLease,
        chat: &mut SharedChat,
        event: Event,
    ) -> String {
        let State::Joined { join, .. } = &self.interaction.state else {
            return "Shared line refused.".into();
        };
        match chat.display(board, lease, join, event) {
            Ok(line) => {
                faction_terminal::text::render(&format!("{}: {}", line.origin, line.body), false)
            }
            Err(_) => {
                if chat.validate(board, lease, join).is_err() {
                    self.interaction.state = State::Detached;
                }
                "Shared line refused.".into()
            }
        }
    }

    /// Leave shared participation even when the caller retains its social lease.
    /// Local joins and drafts belong to the caller and are never consulted here.
    pub fn exit(&mut self, board: &mut Board, lease: &ChatLease, chat: &mut SharedChat) {
        match std::mem::replace(&mut self.interaction.state, State::Detached) {
            State::Joined { join, .. } => {
                let _ = chat.leave(board, lease, &join);
            }
            State::Confirm(preview) => chat.decline(preview),
            _ => {}
        }
    }
}
