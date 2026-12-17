//! Private F1 payload codec. Authentication, pairing and ordering belong to the endpoint.
use super::{Error, Result, Side, handle, live_text, shared_channel};

pub(super) enum Frame<'a> {
    Offer,
    Accept,
    Ready(Side),
    Withdraw(Side),
    Text {
        side: Side,
        sequence: u64,
        handle: &'a str,
        body: &'a str,
    },
}

fn invalid() -> Error {
    Error::Invalid("invalid shared frame")
}

fn challenge(value: &str) -> Result<()> {
    if value.len() != 32
        || !value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err(invalid());
    }
    Ok(())
}

fn pair(owner: &str, subscriber: &str) -> Result<()> {
    challenge(owner)?;
    challenge(subscriber)?;
    if owner == subscriber {
        return Err(invalid());
    }
    Ok(())
}

fn side(value: &str) -> Result<Side> {
    match value {
        "O" => Ok(Side::Owner),
        "S" => Ok(Side::Subscriber),
        _ => Err(invalid()),
    }
}

fn direction(value: Side) -> &'static str {
    match value {
        Side::Owner => "O",
        Side::Subscriber => "S",
    }
}

fn wire_bound(channel: &str, payload: usize) -> Result<()> {
    if shared_channel(channel)? != channel
        || payload > 384 - ("PRIVMSG ".len() + channel.len() + " :".len() + "\r\n".len())
    {
        return Err(invalid());
    }
    Ok(())
}

impl<'a> Frame<'a> {
    /// Parse an F1 payload after the transport has checked identity and exact target.
    /// Borrowing keeps incoming text out of extra allocation and diagnostic output.
    pub(super) fn parse(channel: &str, payload: &'a str) -> Result<(&'a str, &'a str, Self)> {
        wire_bound(channel, payload.len())?;
        let mut fields = payload.splitn(8, ' ');
        if fields.next() != Some("F1") {
            return Err(invalid());
        }
        let kind = fields.next().ok_or_else(invalid)?;
        let owner = fields.next().ok_or_else(invalid)?;
        challenge(owner)?;
        if kind == "OFFER" {
            if fields.next().is_some() {
                return Err(invalid());
            }
            return Ok((owner, "", Self::Offer));
        }
        let subscriber = fields.next().ok_or_else(invalid)?;
        pair(owner, subscriber)?;
        let frame = match kind {
            "ACCEPT" => Self::Accept,
            "READY" => Self::Ready(side(fields.next().ok_or_else(invalid)?)?),
            "WITHDRAW" => Self::Withdraw(side(fields.next().ok_or_else(invalid)?)?),
            "TEXT" => {
                let side = side(fields.next().ok_or_else(invalid)?)?;
                let raw_sequence = fields.next().ok_or_else(invalid)?;
                if raw_sequence.starts_with('0')
                    || raw_sequence.is_empty()
                    || !raw_sequence.bytes().all(|b| b.is_ascii_digit())
                {
                    return Err(invalid());
                }
                let sequence = raw_sequence.parse::<u64>().map_err(|_| invalid())?;
                let name = fields.next().ok_or_else(invalid)?;
                if handle(name)? != name {
                    return Err(invalid());
                }
                let body = fields.next().ok_or_else(invalid)?;
                live_text(body)?;
                Self::Text {
                    side,
                    sequence,
                    handle: name,
                    body,
                }
            }
            _ => return Err(invalid()),
        };
        if fields.next().is_some() {
            return Err(invalid());
        }
        Ok((owner, subscriber, frame))
    }

    /// Encode only the payload; reserve 128 bytes of the IRC line for peer identity.
    pub(super) fn encode(&self, channel: &str, owner: &str, subscriber: &str) -> Result<String> {
        // Validate fixed fields before formatting, including before copying a body.
        wire_bound(channel, 0)?;
        challenge(owner)?;
        if matches!(self, Self::Offer) {
            if !subscriber.is_empty() {
                return Err(invalid());
            }
        } else {
            pair(owner, subscriber)?;
        }
        let payload = match self {
            Self::Offer => format!("F1 OFFER {owner}"),
            Self::Accept => format!("F1 ACCEPT {owner} {subscriber}"),
            Self::Ready(side) => format!("F1 READY {owner} {subscriber} {}", direction(*side)),
            Self::Withdraw(side) => {
                format!("F1 WITHDRAW {owner} {subscriber} {}", direction(*side))
            }
            Self::Text {
                side,
                sequence,
                handle: name,
                body,
            } => {
                if *sequence == 0 || handle(name)? != *name {
                    return Err(invalid());
                }
                // Reject an oversized body before allocating either validation's
                // lowercase copy or the encoded line. This coarse bound is then
                // tightened by the exact envelope below.
                wire_bound(channel, body.len())?;
                live_text(body)?;
                let prefix = format!(
                    "F1 TEXT {owner} {subscriber} {} {sequence} {name} ",
                    direction(*side)
                );
                wire_bound(channel, prefix.len() + body.len())?;
                format!("{prefix}{body}")
            }
        };
        wire_bound(channel, payload.len())?;
        Ok(payload)
    }
}

#[cfg(test)]
mod tests;
