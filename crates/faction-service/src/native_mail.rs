//! Mail parking owns only connection state. It never touches file or home authority.
use super::*;
use faction_terminal::home_mail::{self, Frame, Request};
const NONCES: usize = 64;
#[derive(Default)]
pub(super) struct History(std::collections::BTreeSet<String>);
impl History {
    pub(super) fn can_offer(&self) -> bool {
        self.0.len() < NONCES
    }
    pub(super) fn accept(&mut self, nonce: &str) -> faction_core::Result<()> {
        if !self.can_offer() || !home_mail::is_valid_nonce(nonce) || !self.0.insert(nonce.into()) {
            return Err(Error::Denied);
        }
        Ok(())
    }
}
fn approved(board: &mut Board, session: &Session) -> faction_core::Result<()> {
    if board.whoami(session)?.status == Status::Approved {
        Ok(())
    } else {
        Err(Error::Denied)
    }
}
pub(super) fn offer(
    state: State,
    board: &mut Board,
    session: &Session,
) -> faction_core::Result<(State, Frame)> {
    approved(board, session)?;
    if !matches!(state, State::Menu) {
        return Err(Error::Denied);
    }
    Ok((State::MailOffer, Frame::Offer))
}
pub(super) fn transition(
    state: State,
    line: &str,
    board: &mut Board,
    session: &Session,
) -> faction_core::Result<(State, Option<Frame>)> {
    approved(board, session)?;
    if matches!(state, State::MailOffer) && (line.is_empty() || line.eq_ignore_ascii_case("back")) {
        return Ok((State::Menu, None));
    }
    let request = home_mail::parse_request(line).map_err(Error::Invalid)?;
    match (state, request) {
        (State::MailOffer, Request::Park(n)) => {
            Ok((State::MailParked(n.clone()), Some(Frame::Parked(n))))
        }
        (State::MailOffer, Request::Back(n)) => Ok((State::Menu, Some(Frame::Returned(n)))),
        (State::MailParked(expected), Request::Back(n)) if expected == n => {
            Ok((State::Menu, Some(Frame::Returned(n))))
        }
        _ => Err(Error::Denied),
    }
}
impl Client {
    fn mail_frame(&mut self, frame: Frame) -> faction_core::Result<()> {
        self.queue(&home_mail::encode_frame(&frame).map_err(Error::Invalid)?);
        if self.close {
            return Err(Error::Denied);
        }
        Ok(())
    }
    pub(super) fn mail_offer(
        &mut self,
        board: &mut Board,
        theme: &Theme,
    ) -> faction_core::Result<()> {
        self.approved(board)?;
        if !matches!(self.state, State::Menu) {
            return Err(Error::Denied);
        }
        self.notice_offer = false;
        self.notice_binding = None;
        if !self.mail_history.can_offer() {
            self.queue("Mail handoff unavailable for this visit; return to the main menu.\n");
            return self.menu(theme, board);
        }
        let old = std::mem::replace(&mut self.state, State::Closing);
        let (state, frame) = offer(old, board, self.session()?)?;
        self.state = state;
        self.input.clear();
        self.decoder = Decoder::new();
        self.prompt_started = Instant::now();
        self.queue("Private home mail opens on your device with the native client.\nOrdinary SSH: press Enter or type back to return to the main menu.\n");
        if self.ansi || self.native_text_hint {
            if self.experimental_mail_notices {
                self.queue(
                    &faction_terminal::notice::encode_frame(
                        &faction_terminal::notice::Frame::Capability,
                    )
                    .map_err(Error::Invalid)?,
                );
                self.notice_offer = true;
            }
            self.mail_frame(frame)?;
        }
        Ok(())
    }
    pub(super) fn mail_line(
        &mut self,
        state: State,
        line: &str,
        board: &mut Board,
        theme: &Theme,
    ) -> faction_core::Result<()> {
        self.approved(board)?;
        let negotiated = line == "@NOTICE1" || line.starts_with("@NOTICE1 ");
        let back;
        let line = if negotiated {
            if !self.experimental_mail_notices || !self.notice_offer {
                self.close = true;
                return Err(Error::Denied);
            }
            let nonce = faction_terminal::notice::parse_back(line).map_err(|_| {
                self.close = true;
                Error::Denied
            })?;
            back = home_mail::encode_request(&Request::Back(nonce)).map_err(Error::Invalid)?;
            back.as_str()
        } else {
            line
        };
        if matches!(state, State::MailOffer)
            && let Ok(Request::Park(n) | Request::Back(n)) = home_mail::parse_request(line)
            && let Err(e) = self.mail_history.accept(&n)
        {
            self.close = true;
            return Err(e);
        }
        let result = transition(state, line, board, self.session()?);
        let (state, frame) = match result {
            Ok(result) => result,
            Err(e) => {
                self.close = true;
                return Err(e);
            }
        };
        self.state = state;
        self.input.clear();
        self.decoder = Decoder::new();
        if let Some(frame) = frame {
            if let Frame::Returned(nonce) = &frame {
                self.notice_offer = false;
                self.notice_binding = if negotiated {
                    Some((nonce.clone(), 0))
                } else {
                    None
                };
                if negotiated {
                    self.queue(
                        &faction_terminal::notice::encode_frame(
                            &faction_terminal::notice::Frame::Bound(nonce.clone()),
                        )
                        .map_err(Error::Invalid)?,
                    );
                }
            }
            self.mail_frame(frame)?;
        }
        if matches!(self.state, State::Menu) {
            self.menu(theme, board)?;
        }
        Ok(())
    }
    /// Called only after an eligible complete main-menu construction.
    pub(super) fn menu_notice(&mut self) -> faction_core::Result<()> {
        if let Some((nonce, sequence)) = &mut self.notice_binding {
            *sequence = sequence.checked_add(1).ok_or(Error::Denied)?;
            let frame = faction_terminal::notice::encode_frame(
                &faction_terminal::notice::Frame::Slot(nonce.clone(), *sequence),
            )
            .map_err(Error::Invalid)?;
            if self.ansi {
                self.queue(&format!("\x1b[s\x1b[1;1H{frame}\x1b[u"));
            } else {
                self.queue(&format!("{frame}\n"));
            }
        }
        Ok(())
    }
}
