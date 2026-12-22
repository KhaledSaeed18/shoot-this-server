use super::{Memory, Trap, word_index, words32};

/// One copy and no checks: what an ordinary program has.
#[derive(Clone)]
pub struct Plain {
    words: Vec<u32>,
}

impl Memory for Plain {
    const NAME: &'static str = "plain";

    fn from_image(image: &[u8]) -> Self {
        Plain { words: words32(image) }
    }

    fn len(&self) -> usize {
        self.words.len() * 4
    }

    #[inline(always)]
    fn load32(&mut self, addr: u32) -> Result<u32, Trap> {
        self.words.get(word_index(addr)?).copied().ok_or(Trap::BadAddress(addr))
    }

    #[inline(always)]
    fn store32(&mut self, addr: u32, value: u32) -> Result<(), Trap> {
        *self.words.get_mut(word_index(addr)?).ok_or(Trap::BadAddress(addr))? = value;
        Ok(())
    }

    fn scrub_range(&mut self, _start: usize, _count: usize) -> Result<(), Trap> {
        Ok(()) // Nothing to compare against, so nothing can be repaired.
    }

    fn repairs(&self) -> u64 {
        0
    }

    fn raw_bits(&self) -> usize {
        self.words.len() * 32
    }

    fn flip(&mut self, bit: usize) {
        self.words[bit / 32] ^= 1 << (bit % 32);
    }

    fn locate(&self, bit: usize) -> usize {
        bit / 8
    }

    fn raw(&self) -> Vec<u8> {
        self.words.iter().flat_map(|w| w.to_le_bytes()).collect()
    }
}
