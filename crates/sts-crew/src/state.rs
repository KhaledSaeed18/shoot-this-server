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

    /// Ends with a fingerprint of the rest. States travel through a supervisor that may
    /// be damaged, so only whoever made one may do this. Everyone else passes it on as
    /// it is.
    pub fn encode(&self) -> Vec<u8> {
        let length = self.answer.len() as u32;
        let mut bytes =
            [&self.seal.to_le_bytes(), length.to_le_bytes().as_slice(), &self.answer, &self.image]
                .concat();
        bytes.extend(digest(&bytes).to_le_bytes());
        bytes
    }

    /// `None` if it was damaged on the way.
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        fingerprint(bytes)?;
        let (bytes, _) = bytes.split_last_chunk::<8>()?;
        let (seal, rest) = bytes.split_first_chunk()?;
        let (length, rest) = rest.split_first_chunk()?;
        let (answer, image) = rest.split_at_checked(u32::from_le_bytes(*length) as usize)?;
        let seal = u64::from_le_bytes(*seal);
        Some(State { seal, answer: answer.into(), image: image.into() })
    }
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
        let state = State { seal: 7, answer: b"yes".into(), image: vec![1, 2, 3] };
        assert_eq!(State::decode(&state.encode()), Some(state.clone()));
        assert_eq!(State::decode(&State::new(&[]).encode()), Some(State::default()));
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
