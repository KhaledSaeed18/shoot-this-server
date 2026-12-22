//! What an engine must know to carry on where another one stopped.

/// The server's memory, and the seal of the last question with its answer. Whoever
/// asks the same question twice, because the first answer got lost, gets the same
/// answer and changes nothing.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct State {
    /// 0 if the last question had no key, and cannot be recognised.
    pub seal: u64,
    pub answer: Vec<u8>,
    pub image: Vec<u8>,
}

impl State {
    pub fn new(image: &[u8]) -> Self {
        State { image: image.into(), ..State::default() }
    }

    pub fn encode(&self) -> Vec<u8> {
        let length = self.answer.len() as u32;
        [&self.seal.to_le_bytes(), length.to_le_bytes().as_slice(), &self.answer, &self.image]
            .concat()
    }

    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let (seal, rest) = bytes.split_first_chunk()?;
        let (length, rest) = rest.split_first_chunk()?;
        let (answer, image) = rest.split_at_checked(u32::from_le_bytes(*length) as usize)?;
        let seal = u64::from_le_bytes(*seal);
        Some(State { seal, answer: answer.into(), image: image.into() })
    }
}

/// A short fingerprint (FNV-1a), so that states can be compared and proven
/// without sending or keeping them.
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
        let state = State { seal: 7, answer: b"yes".into(), image: vec![1, 2, 3] };
        assert_eq!(State::decode(&state.encode()), Some(state.clone()));
        assert_eq!(State::decode(&State::new(&[]).encode()), Some(State::default()));
        for cut in 0..15 {
            assert_eq!(State::decode(&state.encode()[..cut]), None, "{cut}");
        }
    }
}
