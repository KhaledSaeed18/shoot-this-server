use super::ecc::{Verdict, encode, inspect};
use super::{Memory, Trap, word_index, words32};

/// One copy plus check bits. It repairs any single flip in a 40-bit word and
/// detects any double flip, so unlike [`Voted`](super::Voted) a double hit stops
/// the machine instead of producing a wrong answer.
#[derive(Clone)]
pub struct Secded {
    data: Vec<u32>,
    check: Vec<u8>,
    repairs: u64,
}

impl Secded {
    /// Reads word `i`, repairing it first if needed.
    #[inline(always)]
    fn checked(&mut self, i: usize, addr: u32) -> Result<u32, Trap> {
        let (Some(&data), Some(&check)) = (self.data.get(i), self.check.get(i)) else {
            return Err(Trap::BadAddress(addr));
        };
        if encode(data) == check { Ok(data) } else { self.repair(i) }
    }

    #[cold]
    fn repair(&mut self, i: usize) -> Result<u32, Trap> {
        let data = match inspect(self.data[i], self.check[i]) {
            Verdict::Clean => return Ok(self.data[i]),
            Verdict::Fixed(data) => data,
            Verdict::Broken => return Err(Trap::Uncorrectable(i as u32 * 4)),
        };
        (self.data[i], self.check[i]) = (data, encode(data));
        self.repairs += 1;
        Ok(data)
    }
}

impl Memory for Secded {
    const NAME: &'static str = "secded";

    fn from_image(image: &[u8]) -> Self {
        let data = words32(image);
        let check = data.iter().map(|&d| encode(d)).collect();
        Secded { data, check, repairs: 0 }
    }

    fn len(&self) -> usize {
        self.data.len() * 4
    }

    #[inline(always)]
    fn load32(&mut self, addr: u32) -> Result<u32, Trap> {
        self.checked(word_index(addr)?, addr)
    }

    #[inline(always)]
    fn store32(&mut self, addr: u32, value: u32) -> Result<(), Trap> {
        let i = word_index(addr)?;
        let (Some(data), Some(check)) = (self.data.get_mut(i), self.check.get_mut(i)) else {
            return Err(Trap::BadAddress(addr));
        };
        (*data, *check) = (value, encode(value));
        Ok(())
    }

    fn scrub_range(&mut self, start: usize, count: usize) -> Result<(), Trap> {
        for i in start / 4..(start + count).min(self.len()) / 4 {
            self.checked(i, i as u32 * 4)?;
        }
        Ok(())
    }

    fn repairs(&self) -> u64 {
        self.repairs
    }

    fn raw_bits(&self) -> usize {
        self.data.len() * 40
    }

    fn flip(&mut self, bit: usize) {
        let data_bits = self.data.len() * 32;
        match bit.checked_sub(data_bits) {
            None => self.data[bit / 32] ^= 1 << (bit % 32),
            Some(bit) => self.check[bit / 8] ^= 1 << (bit % 8),
        }
    }

    fn locate(&self, bit: usize) -> usize {
        // Each check byte guards the data word with the same number.
        bit.checked_sub(self.data.len() * 32).map_or(bit / 8, |bit| bit / 8 * 4)
    }

    fn is_check(&self, bit: usize) -> bool {
        bit >= self.data.len() * 32
    }

    fn raw(&self) -> Vec<u8> {
        let data = self.data.iter().flat_map(|w| w.to_le_bytes());
        data.chain(self.check.iter().copied()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_double_hit_in_one_word_stops_the_machine() {
        let mut m = Secded::from_image(&[7; 64]);
        m.flip(64);
        m.flip(65);
        assert_eq!(m.load32(8), Err(Trap::Uncorrectable(8)));
        assert_eq!(m.scrub(), Err(Trap::Uncorrectable(8)));
        assert!(m.load32(0).is_ok());
    }
}
