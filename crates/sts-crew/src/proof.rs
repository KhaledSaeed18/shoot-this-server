//! How a question and its answer survive a messenger that may be damaged.
//!
//! The outside seals each question, and engines refuse one that does not match its
//! seal. Each engine adds a proof to its answer, and the outside accepts an answer
//! only with proofs from two different engines, which must also have answered all the
//! questions before. The supervisor in between has nothing to do with either, except
//! to carry them.
//!
//! This is against damage, not against forgery: anyone could compute these.

use crate::state::digest;

/// How many engines must vouch for an answer.
pub const NEEDED: usize = 2;
const HEADER: &[u8] = b"\r\nProof:";

/// Belongs to one question, asked with one key. The question is the first line of
/// the request and an empty line.
pub fn seal(key: u64, question: &[u8]) -> u64 {
    digest(&[&key.to_le_bytes(), question].concat())
}

/// What the engine in `place` adds to its answer. `history` includes the question that
/// it just answered.
pub fn proof(place: usize, history: u64, answer: &[u8]) -> u64 {
    digest(&[&(place as u64).to_le_bytes(), &history.to_le_bytes(), answer].concat())
}

/// Puts proofs into an HTTP answer, after its first line.
pub fn attach(answer: &[u8], proofs: &[(usize, u64)]) -> Vec<u8> {
    let first_line = answer.windows(2).position(|w| w == b"\r\n").unwrap_or(answer.len());
    let (start, rest) = answer.split_at(first_line);
    let proofs: String = proofs.iter().map(|(place, proof)| format!(" {place} {proof}")).collect();
    [start, HEADER, proofs.as_bytes(), rest].concat()
}

/// Takes the proofs out again. Returns the answer if enough of them are right.
pub fn check(history: u64, sent: &[u8]) -> Option<Vec<u8>> {
    let start = sent.windows(HEADER.len()).position(|w| w == HEADER)?;
    let (first_line, rest) = sent.split_at(start);
    let rest = &rest[HEADER.len()..];
    let end = rest.windows(2).position(|w| w == b"\r\n")?;
    let (proofs, rest) = rest.split_at(end);
    let answer = [first_line, rest].concat();
    let numbers: Vec<u64> = std::str::from_utf8(proofs)
        .ok()?
        .split_ascii_whitespace()
        .map(|word| word.parse().ok())
        .collect::<Option<_>>()?;
    let mut places: Vec<u64> = numbers
        .as_chunks::<2>()
        .0
        .iter()
        .filter(|[place, given]| proof(*place as usize, history, &answer) == *given)
        .map(|[place, _]| *place)
        .collect();
    places.sort_unstable();
    places.dedup();
    (places.len() >= NEEDED).then_some(answer)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::after;

    const ANSWER: &[u8] = b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nhello";

    #[test]
    fn two_engines_must_vouch_for_every_bit() {
        let history = after(3, seal(7, b"GET / HTTP/1.1\r\n\r\n"));
        let by = |place| (place, proof(place, history, ANSWER));
        let sent = attach(ANSWER, &[by(0), by(2)]);
        assert_eq!(check(history, &sent).as_deref(), Some(ANSWER));
        assert_eq!(check(history, &attach(ANSWER, &[by(1)])), None);
        assert_eq!(check(history, &attach(ANSWER, &[by(1), by(1)])), None, "the same one twice");
        assert_eq!(check(history, &attach(ANSWER, &[by(1), (2, by(1).1)])), None);
        for other in [after(3, seal(8, b"GET / HTTP/1.1\r\n\r\n")), after(4, 7), 0] {
            assert_eq!(check(other, &sent), None, "another question, or another server");
        }
        for bit in 0..sent.len() * 8 {
            let mut damaged = sent.clone();
            damaged[bit / 8] ^= 1 << (bit % 8);
            // A flip in the white space between the proofs does no harm.
            if let Some(answer) = check(history, &damaged) {
                assert_eq!(answer, ANSWER, "bit {bit}");
            }
        }
        for cut in 0..sent.len() {
            assert_eq!(check(history, &sent[..cut]), None, "{cut}");
        }
    }
}
