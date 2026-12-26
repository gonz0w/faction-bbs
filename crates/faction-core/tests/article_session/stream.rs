//! #541 offline framing experiment. This is no adopted network protocol.
//! The assertion stream must arrive from the separately authenticated publisher.
//! Neither framing nor the article authenticates its own source.
use super::*;
use std::io::Read;

const HEADER: usize = 111;
pub(super) const MAX_FRAME: usize = HEADER + 4096;

pub(super) fn encode(record: &Record) -> Result<Vec<u8>, Failure> {
    let position = record
        .position
        .filter(|p| (1..=16).contains(p))
        .ok_or(Stop)?;
    if record.wire.len() > 4096
        || record
            .generation
            .iter()
            .any(|s| s.len() != 32 || !s.bytes().all(|b| b.is_ascii_hexdigit()))
    {
        return Err(Stop);
    }
    let mut bytes = Vec::with_capacity(HEADER + record.wire.len());
    bytes.extend_from_slice(b"A541");
    bytes.extend_from_slice(&record.sender);
    bytes.extend_from_slice(&record.recipient);
    bytes.extend_from_slice(&record.room.to_be_bytes());
    for generation in &record.generation {
        bytes.extend_from_slice(generation.as_bytes());
    }
    bytes.push(position as u8);
    bytes.extend_from_slice(&(record.wire.len() as u16).to_be_bytes());
    bytes.extend_from_slice(record.wire.as_bytes());
    assert!(bytes.len() <= MAX_FRAME);
    Ok(bytes)
}

pub(super) fn decode(input: &mut impl Read, assertion: bool) -> Result<Record, Failure> {
    let mut header = [0; HEADER];
    read_all(input, &mut header)?;
    if &header[..4] != if assertion { b"P541" } else { b"A541" } || !(1..=16).contains(&header[108])
    {
        return Err(Stop);
    }
    let length = u16::from_be_bytes(header[109..111].try_into().unwrap()) as usize;
    if length > 4096 {
        return Err(Stop);
    }
    let generation = [44..76, 76..108].map(|range| {
        let bytes = &header[range];
        if !bytes.iter().all(u8::is_ascii_hexdigit) {
            return Err(Stop);
        }
        String::from_utf8(bytes.to_vec()).map_err(|_| Stop)
    });
    let [a, b] = generation;
    let generation = [a?, b?];
    let mut wire = vec![0; length];
    // Bound every underlying request as well as the entire allocation.
    for chunk in wire.chunks_mut(64) {
        read_all(input, chunk)?;
    }
    if input.read(&mut [0]).map_err(|_| Stop)? != 0 {
        return Err(Stop);
    }
    Ok(Record {
        sender: header[4..20].try_into().unwrap(),
        recipient: header[20..36].try_into().unwrap(),
        room: i64::from_be_bytes(header[36..44].try_into().unwrap()),
        generation,
        position: Some(header[108] as usize),
        wire: String::from_utf8(wire).map_err(|_| Stop)?,
    })
}

// Stop on interrupted/nonblocking input instead of renewing an unbounded retry.
fn read_all(input: &mut impl Read, mut bytes: &mut [u8]) -> Result<(), Failure> {
    while !bytes.is_empty() {
        let count = input.read(bytes).map_err(|_| Stop)?;
        if count == 0 || count > bytes.len() {
            return Err(Stop);
        }
        bytes = &mut bytes[count..];
    }
    Ok(())
}
