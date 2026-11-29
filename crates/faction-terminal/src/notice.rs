//! Experimental, presentation-only controls. No private operation authority.
use crate::{Result, home_mail};
pub const PREFIX: &str = "7770;FACTION-NOTICE1;";
pub const MAX_PAYLOAD: usize = 80;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Frame {
    Capability,
    Bound(String),
    Slot(String, u32),
}
fn nonce(value: &str) -> Result<String> {
    if home_mail::is_valid_nonce(value) {
        Ok(value.into())
    } else {
        Err("invalid notice nonce")
    }
}
pub fn parse_frame(payload: &str) -> Result<Frame> {
    if payload.len() > MAX_PAYLOAD {
        return Err("notice frame too large");
    }
    let fields: Vec<_> = payload.split(';').collect();
    match fields.as_slice() {
        ["cap"] => Ok(Frame::Capability),
        ["bound", n] => Ok(Frame::Bound(nonce(n)?)),
        ["slot", n, sequence] => {
            let number: u32 = sequence.parse().map_err(|_| "invalid notice sequence")?;
            if number == 0 || number.to_string() != *sequence {
                return Err("invalid notice sequence");
            }
            Ok(Frame::Slot(nonce(n)?, number))
        }
        _ => Err("invalid notice frame"),
    }
}
pub fn encode_frame(frame: &Frame) -> Result<String> {
    let payload = match frame {
        Frame::Capability => "cap".into(),
        Frame::Bound(n) => format!("bound;{}", nonce(n)?),
        Frame::Slot(n, sequence) if *sequence != 0 => format!("slot;{};{sequence}", nonce(n)?),
        _ => return Err("invalid notice sequence"),
    };
    Ok(format!("\x1b]{PREFIX}{payload}\x07"))
}
pub fn parse_back(line: &str) -> Result<String> {
    if line.len() > MAX_PAYLOAD {
        return Err("notice request too large");
    }
    let line = line
        .strip_suffix("\r\n")
        .or_else(|| line.strip_suffix('\r'))
        .or_else(|| line.strip_suffix('\n'))
        .unwrap_or(line);
    let fields: Vec<_> = line.split(' ').collect();
    match fields.as_slice() {
        ["@NOTICE1", "back", n] => nonce(n),
        _ => Err("invalid notice request"),
    }
}
pub fn encode_back(n: &str) -> Result<String> {
    Ok(format!("@NOTICE1 back {}", nonce(n)?))
}
