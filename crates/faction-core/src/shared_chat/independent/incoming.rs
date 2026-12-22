//! Test-only boundary for one canonical server line. This does not authenticate
//! TLS, registration, capability state or a roster. Those assertions are assumed
//! by the synthetic fixture; there is deliberately no production constructor.
use super::{Error, Frame, LocalEndpoint, PeerFrame, Result, Side};

fn invalid() -> Error {
    Error::Invalid("invalid incoming shared line")
}

fn valid_component(value: &[u8]) -> bool {
    !value.is_empty()
        && value
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(b))
}

/// Borrow checked fields; no incoming text is copied before all wire bounds and
/// existing F1 checks. Only one exact account tag and nick!user@host are admitted.
pub(super) fn checked<'a>(endpoint: &LocalEndpoint, bytes: &'a [u8]) -> Result<PeerFrame<'a>> {
    if bytes.len() > 512 {
        return Err(invalid());
    }
    let line = std::str::from_utf8(bytes).map_err(|_| invalid())?;
    let content = line.strip_suffix("\r\n").ok_or_else(invalid)?;
    if content.chars().any(char::is_control) {
        return Err(invalid());
    }
    let (tag, rest) = content.split_once(' ').ok_or_else(invalid)?;
    let account = tag.strip_prefix("@account=").ok_or_else(invalid)?;
    if account != endpoint.peer {
        return Err(Error::Denied);
    }
    let (prefix, command) = rest.split_once(' ').ok_or_else(invalid)?;
    // Include both separating spaces in the origin; CRLF belongs to command.
    let origin_len = tag.len() + prefix.len() + 2;
    if origin_len > 128 || bytes.len() - origin_len > 384 {
        return Err(invalid());
    }
    let (nick, address) = prefix
        .strip_prefix(':')
        .ok_or_else(invalid)?
        .split_once('!')
        .ok_or_else(invalid)?;
    let (user, host) = address.split_once('@').ok_or_else(invalid)?;
    // Ergo marks a non-Ident username with one leading tilde. The original
    // prefix is already counted above. Neither username form grants authority.
    let valid_user = match user.as_bytes() {
        [b'~', rest @ ..] => valid_component(rest),
        plain => valid_component(plain),
    };
    if nick != account || !valid_user || !valid_component(host.as_bytes()) {
        return Err(Error::Denied);
    }
    let (channel, payload) = command
        .strip_prefix("PRIVMSG ")
        .ok_or_else(invalid)?
        .split_once(" :")
        .ok_or_else(invalid)?;
    let input = PeerFrame {
        account,
        nick,
        channel,
        payload,
    };
    let (_, _, frame) = endpoint.decode(PeerFrame { ..input })?;
    // Direction is checked for controls as well as text, before any state change.
    let correct = match frame {
        Frame::Offer => endpoint.side == Side::Subscriber,
        Frame::Accept => endpoint.side == Side::Owner,
        Frame::Ready(side) | Frame::Withdraw(side) | Frame::Text { side, .. } => {
            side == endpoint.side.peer()
        }
    };
    if !correct {
        return Err(Error::Denied);
    }
    Ok(input)
}
