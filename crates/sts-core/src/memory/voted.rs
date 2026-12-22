use super::{Memory, Trap, word_index, words32};

/// Three copies of everything. Each read takes a majority vote bit by bit and
/// repairs the loser. It fails only when the same bit is hit in two copies
/// before a repair, and then it fails *silently*: the wrong value wins the vote.
#[derive(Clone)]
pub struct Voted {
    copies: [Vec<u32>; 3],
    repairs: u64,
}

#[inline(always)]
fn majority(a: u32, b: u32, c: u32) -> u32 {
    (a & b) | (a & c) | (b & c)
}

impl Voted {
    #[cold]
    fn repair(&mut self, i: usize) -> u32 {
        let [a, b, c] = &mut self.copies;
        let good = majority(a[i], b[i], c[i]);
        (a[i], b[i], c[i]) = (good, good, good);
        self.repairs += 1;
        good
    }
}

impl Memory for Voted {
    const NAME: &'static str = "voted";

    fn from_image(image: &[u8]) -> Self {
        let words = words32(image);
        Voted { copies: [words.clone(), words.clone(), words], repairs: 0 }
    }

    fn len(&self) -> usize {
        self.copies[0].len() * 4
    }

    #[inline(always)]
    fn load32(&mut self, addr: u32) -> Result<u32, Trap> {
        let i = word_index(addr)?;
        let [a, b, c] = &self.copies;
        let (Some(&a), Some(&b), Some(&c)) = (a.get(i), b.get(i), c.get(i)) else {
            return Err(Trap::BadAddress(addr));
        };
        if a == b && b == c { Ok(a) } else { Ok(self.repair(i)) }
    }

    #[inline(always)]
    fn store32(&mut self, addr: u32, value: u32) -> Result<(), Trap> {
        let i = word_index(addr)?;
        for copy in &mut self.copies {
            *copy.get_mut(i).ok_or(Trap::BadAddress(addr))? = value;
        }
        Ok(())
    }

    fn scrub_range(&mut self, start: usize, count: usize) -> Result<(), Trap> {
        // Compare in blocks the compiler can turn into vector instructions, and
        // look closer only at a block that disagrees.
        const BLOCK: usize = 64;
        let end = (start + count).min(self.len()) / 4;
        let mut i = start / 4;
        while i < end {
            let stop = (i + BLOCK).min(end);
            let [a, b, c] = &self.copies;
            let differs = a[i..stop]
                .iter()
                .zip(&b[i..stop])
                .zip(&c[i..stop])
                .fold(0, |acc, ((a, b), c)| acc | (a ^ b) | (b ^ c));
            if differs != 0 {
                for j in i..stop {
                    let [a, b, c] = &self.copies;
                    if a[j] != b[j] || b[j] != c[j] {
                        self.repair(j);
                    }
                }
            }
            i = stop;
        }
        Ok(())
    }

    fn repairs(&self) -> u64 {
        self.repairs
    }

    fn raw_bits(&self) -> usize {
        self.copies.iter().map(|c| c.len() * 32).sum()
    }

    fn flip(&mut self, bit: usize) {
        let per_copy = self.copies[0].len() * 32;
        let inside = bit % per_copy;
        self.copies[bit / per_copy][inside / 32] ^= 1 << (inside % 32);
    }

    fn locate(&self, bit: usize) -> usize {
        bit % (self.len() * 8) / 8
    }

    fn raw(&self) -> Vec<u8> {
        self.copies.iter().flatten().flat_map(|w| w.to_le_bytes()).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_hits_on_one_bit_win_the_vote_silently() {
        let mut m = Voted::from_image(&[0; 64]);
        m.flip(5);
        m.flip(64 * 8 + 5);
        assert_eq!(m.load32(0), Ok(1 << 5));
    }

    #[test]
    fn two_hits_on_different_bits_of_one_word_are_repaired() {
        let mut m = Voted::from_image(&[0; 64]);
        m.flip(5);
        m.flip(64 * 8 + 6);
        assert_eq!(m.load32(0), Ok(0));
    }
}
