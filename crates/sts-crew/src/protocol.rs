//! The messages between the supervisor and an engine. Both sides must expect
//! nonsense from a damaged peer, so every length is checked before it is used.

use std::io::{self, Read, Write};

/// Orders to an engine. Answers repeat the order's kind and number.
///
/// A question comes with its key and seal; see [`proof`](crate::proof).
pub const ASK: u8 = 1;
pub const LOAD: u8 = 2;
/// The state now, and the state before the last question.
pub const STATE: u8 = 3;
pub const BEFORE: u8 = 4;

/// Leave. The body is the engine's own name. No answer.
pub const LEAVE: u8 = 5;

/// Whether these orders are all that a supervisor can give without a name. One flipped
/// bit can turn an order into another, and most go to all engines at once. So none of
/// them can harm an engine that has a state.
pub fn is_harmless(kind: u8) -> bool {
    matches!(kind, ASK | LOAD | STATE | BEFORE)
}

/// Orders that come through the gun line. Finding everything that can be hit
/// comes first, so that the shots of [`FIRE`] then land at once.
pub const AIM: u8 = 6;
pub const FIRE: u8 = 7;
pub const FLIP: u8 = 8;
pub const FREEZE: u8 = 9;
/// Everything the arena stores, for drawing.
pub const RAW: u8 = 10;

/// First byte of the answer to [`ASK`]. The fingerprint of the state comes next,
/// then the reply or the reason for giving up, and last the engine's proof.
pub const REPLIED: u8 = 0;
pub const CRASHED: u8 = 1;
/// The question does not match its seal. Nothing was done.
pub const REFUSED: u8 = 2;

/// Longer than any honest message.
const LONGEST: usize = 64 * 1024;

#[derive(Debug, PartialEq, Eq)]
pub struct Message {
    pub kind: u8,
    pub number: u32,
    pub body: Vec<u8>,
}

pub fn write(to: &mut impl Write, kind: u8, number: u32, body: &[u8]) -> io::Result<()> {
    let mut out = Vec::with_capacity(9 + body.len());
    out.push(kind);
    out.extend(number.to_le_bytes());
    out.extend((body.len() as u32).to_le_bytes());
    out.extend(body);
    to.write_all(&out)?;
    to.flush()
}

const HEAD: usize = 9;

/// Kind, number and body length.
fn head(bytes: &[u8; HEAD]) -> io::Result<(u8, u32, usize)> {
    let [kind, n0, n1, n2, n3, l0, l1, l2, l3] = *bytes;
    let length = u32::from_le_bytes([l0, l1, l2, l3]) as usize;
    if length > LONGEST {
        return Err(io::Error::other("message too long"));
    }
    Ok((kind, u32::from_le_bytes([n0, n1, n2, n3]), length))
}

/// Waits for a whole message.
pub fn read(from: &mut impl Read) -> io::Result<Message> {
    let mut bytes = [0; HEAD];
    from.read_exact(&mut bytes)?;
    let (kind, number, length) = head(&bytes)?;
    let mut body = vec![0; length];
    from.read_exact(&mut body)?;
    Ok(Message { kind, number, body })
}

/// Takes the first message out of `inbox`, if all of it has arrived.
pub fn take(inbox: &mut Vec<u8>) -> io::Result<Option<Message>> {
    let Some(bytes) = inbox.first_chunk::<HEAD>() else { return Ok(None) };
    let (kind, number, length) = head(bytes)?;
    if inbox.len() < HEAD + length {
        return Ok(None);
    }
    let body = inbox[HEAD..HEAD + length].to_vec();
    inbox.drain(..HEAD + length);
    Ok(Some(Message { kind, number, body }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_survive_the_trip() {
        let mut wire = Vec::new();
        write(&mut wire, ASK, 7, b"hello").unwrap();
        write(&mut wire, STATE, 8, b"").unwrap();
        let mut inbox = wire[..10].to_vec();
        assert_eq!(take(&mut inbox).unwrap(), None, "half a message is not a message");
        inbox.extend(&wire[10..]);
        assert_eq!(take(&mut inbox).unwrap().unwrap().body, b"hello");
        assert_eq!(take(&mut inbox).unwrap().unwrap().kind, STATE);
        assert_eq!(take(&mut inbox).unwrap(), None);
        let mut wire = wire.as_slice();
        assert_eq!(
            read(&mut wire).unwrap(),
            Message { kind: ASK, number: 7, body: b"hello".into() }
        );
        assert_eq!(read(&mut wire).unwrap(), Message { kind: STATE, number: 8, body: vec![] });
        assert!(read(&mut wire).is_err());
    }

    #[test]
    fn nonsense_is_refused() {
        assert!(read(&mut [0xFF; 64].as_slice()).is_err());
        assert!(take(&mut vec![0xFF; 64]).is_err());
    }
}
