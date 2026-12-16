//! Explicit terminal consent for an injected shared conversation.
//!
//! This interaction owns no local draft, history, peer, transport or Board. A
//! caller must opt in by supplying the adapter and must call `exit` on chat exit.
use faction_core::shared_chat::{Event, Join, Preview, SharedChat, Side};
use faction_core::{Board, ChatLease};

/// Route only Local to the caller's existing local interaction. Every other
/// result consumes the submitted line, including rejected shared input.
pub enum Action {
    Local,
    Notice(String),
    Send(Event),
    Poll,
    Quit,
}

enum State {
    Local,
    Detached,
    Confirm(Preview),
    Joined { join: Join, label: String },
}

pub struct Prompt {
    side: Side,
    state: State,
}

const UNAVAILABLE: &str = "Shared chat unavailable. Use /local or /shared for a fresh preview.";

impl Prompt {
    pub fn new(side: Side) -> Self {
        Self {
            side,
            state: State::Local,
        }
    }

    /// ASCII prompts fit the existing minimum terminal geometry. A complete
    /// scope notice accompanies both the preview and successful confirmation.
    pub fn label(&self) -> Option<&str> {
        match &self.state {
            State::Local => None,
            State::Detached => Some("chat[choose]> "),
            State::Confirm(_) => Some("Join shared?> "),
            State::Joined { label, .. } => Some(label),
        }
    }

    pub fn joined(&self) -> bool {
        matches!(self.state, State::Joined { .. })
    }

    fn preview(&mut self, board: &mut Board, lease: &ChatLease, chat: &mut SharedChat) -> Action {
        match chat.preview(self.side, board, lease) {
            Ok(preview) => {
                let notice = format!(
                    "{}\nType JOIN to enter shared chat; Enter or any other answer declines.",
                    preview.plain()
                );
                self.state = State::Confirm(preview);
                Action::Notice(notice)
            }
            Err(_) => {
                self.state = State::Detached;
                Action::Notice(UNAVAILABLE.into())
            }
        }
    }

    pub fn submit(
        &mut self,
        board: &mut Board,
        lease: &ChatLease,
        chat: &mut SharedChat,
        input: &str,
    ) -> Action {
        let state = std::mem::replace(&mut self.state, State::Detached);
        match state {
            State::Local => {
                if input == "/shared" {
                    self.preview(board, lease, chat)
                } else {
                    self.state = State::Local;
                    Action::Local
                }
            }
            State::Confirm(preview) => {
                if input != "JOIN" {
                    chat.decline(preview);
                    return Action::Notice("Shared join declined. Use /local or /shared.".into());
                }
                let scope = preview.plain().to_owned();
                let channel = preview.channel();
                // Core channel labels are ASCII and at most 32 bytes. Keep
                // the prompt at most 30 bytes without shortening the notice.
                let channel = if channel.len() > 20 {
                    format!("{}...", &channel[..17])
                } else {
                    channel.to_owned()
                };
                let label = format!("shared[{channel}]> ");
                match chat.confirm(board, lease, preview) {
                    Ok(join) => {
                        self.state = State::Joined { join, label };
                        Action::Notice(scope)
                    }
                    Err(_) => Action::Notice(UNAVAILABLE.into()),
                }
            }
            State::Detached => match input {
                "/shared" => self.preview(board, lease, chat),
                "/local" => {
                    self.state = State::Local;
                    Action::Local
                }
                "/quit" => Action::Quit,
                _ => Action::Notice("Choose /local or /shared; input was not sent.".into()),
            },
            State::Joined { join, label } => {
                if !matches!(input, "/part" | "/local" | "/quit")
                    && chat.validate(board, lease, &join).is_err()
                {
                    return Action::Notice(UNAVAILABLE.into());
                }
                match input {
                    "/part" | "/local" | "/quit" => {
                        // Exit is deliberate even if link loss has already
                        // invalidated participation. Core still checks cleanup.
                        let _ = chat.leave(board, lease, &join);
                        match input {
                            "/local" => {
                                self.state = State::Local;
                                Action::Local
                            }
                            "/quit" => Action::Quit,
                            _ => Action::Notice("Left shared chat. Use /local or /shared.".into()),
                        }
                    }
                    "" | "/poll" => {
                        self.state = State::Joined { join, label };
                        Action::Poll
                    }
                    _ => {
                        let sent = chat.send(board, lease, &join, input);
                        // Invalid bodies and absent receivers do not change the
                        // selected destination or spill the body into local chat.
                        if chat.validate(board, lease, &join).is_ok() {
                            self.state = State::Joined { join, label };
                        }
                        match sent {
                            Ok(event) => Action::Send(event),
                            Err(_) => Action::Notice("Shared input refused.".into()),
                        }
                    }
                }
            }
        }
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
        let State::Joined { join, .. } = &self.state else {
            return "Shared line refused.".into();
        };
        match chat.display(board, lease, join, event) {
            Ok(line) => {
                faction_terminal::text::render(&format!("{}: {}", line.origin, line.body), false)
            }
            Err(_) => {
                if chat.validate(board, lease, join).is_err() {
                    self.state = State::Detached;
                }
                "Shared line refused.".into()
            }
        }
    }

    /// Leave shared participation even when the caller retains its social lease.
    /// Local joins and drafts belong to the caller and are never consulted here.
    pub fn exit(&mut self, board: &mut Board, lease: &ChatLease, chat: &mut SharedChat) {
        match std::mem::replace(&mut self.state, State::Detached) {
            State::Joined { join, .. } => {
                let _ = chat.leave(board, lease, &join);
            }
            State::Confirm(preview) => chat.decline(preview),
            _ => {}
        }
    }
}
