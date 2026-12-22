//! What an engine must know to carry on where another one stopped.

/// The server's memory, and the seal of the last question with its answer. Whoever
/// asks the same question twice, because the first answer got lost, gets the same
/// answer and changes nothing.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct State {
    /// Stands for every question this server has answered; see [`after`].
    pub history: u64,
    /// 0 if the last question had no key, and cannot be recognised.
    pub seal: u64,
    pub answer: Vec<u8>,
    pub image: Vec<u8>,
}

impl State {
    /// Of a server that has answered nothing. `history` is where it begins.
    pub fn new(image: &[u8], history: u64) -> Self {
        State { history, image: image.into(), ..State::default() }
    }

    /// Ends with a fingerprint of the rest. States travel through a supervisor that may
    /// be damaged, so only whoever made one may do this. Everyone else passes it on as
    /// it is.
    pub fn encode(&self) -> Vec<u8> {
        let length = self.answer.len() as u32;
        let mut bytes = [
            &self.history.to_le_bytes(),
            &self.seal.to_le_bytes(),
            length.to_le_bytes().as_slice(),
            &self.answer,
            &self.image,
        ]
        .concat();
        bytes.extend(digest(&bytes).to_le_bytes());
        bytes
    }

    /// `None` if it was damaged on the way.
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        fingerprint(bytes)?;
        let (bytes, _) = bytes.split_last_chunk::<8>()?;
        let (history, rest) = bytes.split_first_chunk()?;
        let (seal, rest) = rest.split_first_chunk()?;
        let (length, rest) = rest.split_first_chunk()?;
        let (answer, image) = rest.split_at_checked(u32::from_le_bytes(*length) as usize)?;
        let (history, seal) = (u64::from_le_bytes(*history), u64::from_le_bytes(*seal));
        Some(State { history, seal, answer: answer.into(), image: image.into() })
    }
}

/// The history of a server that had this one, and then answered the question with that
/// seal. Whoever asks the questions can follow it without knowing any answer. A server
/// that has forgotten something, or started again, has another history.
pub fn after(history: u64, seal: u64) -> u64 {
    digest(&[history.to_le_bytes(), seal.to_le_bytes()].concat())
}

/// The fingerprint that an encoded state came with, if it still fits. States can be
/// compared and proven with it, without sending or keeping them.
pub fn fingerprint(state: &[u8]) -> Option<u64> {
    let (rest, given) = state.split_last_chunk()?;
    let given = u64::from_le_bytes(*given);
    (digest(rest) == given).then_some(given)
}

/// FNV-1a.
pub fn digest(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xCBF2_9CE4_8422_2325, |hash, &byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01B3)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn states_survive_the_trip() {
        let state = State { history: 9, seal: 7, answer: b"yes".into(), image: vec![1, 2, 3] };
        assert_eq!(State::decode(&state.encode()), Some(state.clone()));
        assert_eq!(State::decode(&State::new(&[], 0).encode()), Some(State::default()));
        let sent = state.encode();
        for cut in 0..sent.len() {
            assert_eq!(State::decode(&sent[..cut]), None, "{cut}");
        }
        for bit in 0..sent.len() * 8 {
            let mut damaged = sent.clone();
            damaged[bit / 8] ^= 1 << (bit % 8);
            assert_eq!(State::decode(&damaged), None, "bit {bit}");
        }
    }
}
