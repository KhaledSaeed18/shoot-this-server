use super::ecc::{Verdict, encode, inspect};
use super::{Memory, Trap, word_index, words32};

/// Two copies, each with its own check bits. Smaller than three plain copies,
/// yet no combination of fewer than four hits on one word can break it: a copy
/// that cannot repair itself is rebuilt from the other. And because each copy
/// knows when it is damaged, breaking it almost always stops the machine
/// instead of making it lie.
///
/// A read checks only the first copy, so the second costs nothing until there
/// is damage. Damage in the second copy waits for the next scrub.
#[derive(Clone)]
pub struct Mirrored {
    data: [Vec<u32>; 2],
    check: [Vec<u8>; 2],
    repairs: u64,
}

impl Mirrored {
    #[inline(always)]
    fn checked(&mut self, i: usize, addr: u32) -> Result<u32, Trap> {
        let (Some(&data), Some(&check)) = (self.data[0].get(i), self.check[0].get(i)) else {
            return Err(Trap::BadAddress(addr));
        };
        if encode(data) == check { Ok(data) } else { self.repair(i) }
    }

    #[cold]
    fn repair(&mut self, i: usize) -> Result<u32, Trap> {
        use Verdict::{Broken, Clean, Fixed};
        let [a, b] = [self.data[0][i], self.data[1][i]];
        let good = match (inspect(a, self.check[0][i]), inspect(b, self.check[1][i])) {
            (Clean, Clean) if a == b => return Ok(a),
            // A copy that needs no repair is the better witness, since faking
            // that takes at least four hits.
            (Clean, Fixed(_) | Broken) => a,
            (Fixed(_) | Broken, Clean) => b,
            (Fixed(x), Fixed(y)) if x == y => x,
            (Fixed(x), Broken) | (Broken, Fixed(x)) => x,
            _ => return Err(Trap::Uncorrectable(i as u32 * 4)),
        };
        self.write(i, good);
        self.repairs += 1;
        Ok(good)
    }

    #[inline(always)]
    fn write(&mut self, i: usize, value: u32) {
        let check = encode(value);
        for copy in 0..2 {
            (self.data[copy][i], self.check[copy][i]) = (value, check);
        }
    }

    fn bits_per_copy(&self) -> usize {
        self.data[0].len() * 40
    }
}

impl Memory for Mirrored {
    const NAME: &'static str = "mirrored";

    fn from_image(image: &[u8]) -> Self {
        let data = words32(image);
        let check: Vec<u8> = data.iter().map(|&d| encode(d)).collect();
        Mirrored { data: [data.clone(), data], check: [check.clone(), check], repairs: 0 }
    }

    fn len(&self) -> usize {
        self.data[0].len() * 4
    }

    #[inline(always)]
    fn load32(&mut self, addr: u32) -> Result<u32, Trap> {
        self.checked(word_index(addr)?, addr)
    }

    #[inline(always)]
    fn store32(&mut self, addr: u32, value: u32) -> Result<(), Trap> {
        let i = word_index(addr)?;
        if i >= self.data[0].len() {
            return Err(Trap::BadAddress(addr));
        }
        self.write(i, value);
        Ok(())
    }

    fn scrub_range(&mut self, start: usize, count: usize) -> Result<(), Trap> {
        for i in start / 4..(start + count).min(self.len()) / 4 {
            // Equal data and equal check bits still need one real check, in case
            // both copies took the same hit.
            let same = self.data[0][i] == self.data[1][i] && self.check[0][i] == self.check[1][i];
            if !same || encode(self.data[0][i]) != self.check[0][i] {
                self.repair(i)?;
            }
        }
        Ok(())
    }

    fn repairs(&self) -> u64 {
        self.repairs
    }

    fn raw_bits(&self) -> usize {
        2 * self.bits_per_copy()
    }

    fn flip(&mut self, bit: usize) {
        let (copy, bit) = (bit / self.bits_per_copy(), bit % self.bits_per_copy());
        match bit.checked_sub(self.data[copy].len() * 32) {
            None => self.data[copy][bit / 32] ^= 1 << (bit % 32),
            Some(bit) => self.check[copy][bit / 8] ^= 1 << (bit % 8),
        }
    }

    fn locate(&self, bit: usize) -> usize {
        let bit = bit % self.bits_per_copy();
        bit.checked_sub(self.data[0].len() * 32).map_or(bit / 8, |bit| bit / 8 * 4)
    }

    fn is_check(&self, bit: usize) -> bool {
        bit % self.bits_per_copy() >= self.data[0].len() * 32
    }

    fn raw(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.raw_bits() / 8);
        for (data, check) in self.data.iter().zip(&self.check) {
            out.extend(data.iter().flat_map(|w| w.to_le_bytes()));
            out.extend(check);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// All ways to hit one word up to three times, in either copy.
    #[test]
    fn no_three_hits_on_one_word_break_it() {
        let clean = Mirrored::from_image(&0xDEAD_BEEFu64.to_le_bytes());
        // Two words are stored per copy; these are the 80 bits behind the first.
        let bits: Vec<usize> = (0..clean.raw_bits()).filter(|&bit| clean.locate(bit) < 4).collect();
        assert_eq!(bits.len(), 80);
        let survives = |hits: &[usize]| {
            let mut m = clean.clone();
            hits.iter().for_each(|&bit| m.flip(bit));
            assert_eq!(m.load32(0), Ok(0xDEAD_BEEF), "read after hits {hits:?}");
            m.scrub().unwrap_or_else(|t| panic!("hits {hits:?}: {t}"));
            assert_eq!(m.raw(), clean.raw(), "scrub after hits {hits:?}");
        };
        for (i, &a) in bits.iter().enumerate() {
            for (j, &b) in bits.iter().enumerate().skip(i + 1) {
                survives(&[a, b]);
                for &c in &bits[j + 1..] {
                    survives(&[a, b, c]);
                }
            }
        }
    }

    #[test]
    fn two_hits_in_each_copy_stop_the_machine() {
        let mut m = Mirrored::from_image(&[0; 8]);
        for bit in [0, 1, 80, 81] {
            m.flip(bit);
        }
        assert_eq!(m.load32(0), Err(Trap::Uncorrectable(0)));
    }
}
