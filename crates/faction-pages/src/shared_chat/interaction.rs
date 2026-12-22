//! Shared command routing. Only the injected backend may grant participation.
use super::{Event, Join, Preview};

pub(super) trait Backend {
    fn preview(&mut self) -> Option<Preview>;
    fn decline(&mut self, preview: Preview);
    fn confirm(&mut self, preview: Preview) -> Option<Join>;
    fn validate(&mut self, join: &Join) -> bool;
    fn leave(&mut self, join: &Join);
    fn send(&mut self, join: &Join, body: &str) -> Option<Event>;
}

/// Route only Local to the caller's existing local interaction. Every other
/// result consumes the submitted line, including rejected shared input.
pub enum Action {
    Local,
    Notice(String),
    Send(Event),
    Poll,
    Quit,
}

pub(super) enum State {
    Local,
    Detached,
    Confirm(Preview),
    Joined { join: Join, label: String },
}

pub(super) struct Interaction {
    pub(super) state: State,
}

const UNAVAILABLE: &str = "Shared chat unavailable. Use /local or /shared for a fresh preview.";

impl Interaction {
    pub fn new() -> Self {
        Self {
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

    fn preview(&mut self, chat: &mut impl Backend) -> Action {
        match chat.preview() {
            Some(preview) => {
                let notice = format!(
                    "{}\nType JOIN to enter shared chat; Enter or any other answer declines.",
                    preview.plain()
                );
                self.state = State::Confirm(preview);
                Action::Notice(notice)
            }
            None => {
                self.state = State::Detached;
                Action::Notice(UNAVAILABLE.into())
            }
        }
    }

    pub fn submit(&mut self, chat: &mut impl Backend, input: &str) -> Action {
        let state = std::mem::replace(&mut self.state, State::Detached);
        match state {
            State::Local => {
                if input == "/shared" {
                    self.preview(chat)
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
                match chat.confirm(preview) {
                    Some(join) => {
                        self.state = State::Joined { join, label };
                        Action::Notice(scope)
                    }
                    None => Action::Notice(UNAVAILABLE.into()),
                }
            }
            State::Detached => match input {
                "/shared" => self.preview(chat),
                "/local" => {
                    self.state = State::Local;
                    Action::Local
                }
                "/quit" => Action::Quit,
                _ => Action::Notice("Choose /local or /shared; input was not sent.".into()),
            },
            State::Joined { join, label } => {
                if !matches!(input, "/part" | "/local" | "/quit") && !chat.validate(&join) {
                    return Action::Notice(UNAVAILABLE.into());
                }
                match input {
                    "/part" | "/local" | "/quit" => {
                        // Exit is deliberate even if link loss has already
                        // invalidated participation. Core still checks cleanup.
                        chat.leave(&join);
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
                        let sent = chat.send(&join, input);
                        // Invalid bodies and absent receivers do not change the
                        // selected destination or spill the body into local chat.
                        if chat.validate(&join) {
                            self.state = State::Joined { join, label };
                        }
                        match sent {
                            Some(event) => Action::Send(event),
                            None => Action::Notice("Shared input refused.".into()),
                        }
                    }
                }
            }
        }
    }
}
