use super::{Memory, Trap, word_index, words32};

/// One copy plus 8 check bits for every 64 data bits (a Hsiao code). It repairs
/// any single flip in a word and detects any double flip, so unlike [`Voted`] a
/// double hit stops the machine instead of producing a wrong answer. Three or
/// more hits in one word can still fool it.
#[derive(Clone)]
pub struct Secded {
    data: Vec<u64>,
    check: Vec<u8>,
    repairs: u64,
}

/// The check pattern of each data bit: 64 different 8-bit values with an odd
/// number of ones, and never just one (those belong to the check bits). Any two
/// patterns combine to an even number of ones, which is how a double flip shows.
const COLUMNS: [u8; 64] = {
    let mut columns = [0; 64];
    let mut n = 0;
    let mut weight = 3;
    while n < 64 {
        let mut v = 0usize;
        while v < 256 && n < 64 {
            if v.count_ones() == weight {
                columns[n] = v as u8;
                n += 1;
            }
            v += 1;
        }
        weight += 2;
    }
    columns
};

/// For each check bit, which data bits it covers.
const MASKS: [u64; 8] = {
    let mut masks = [0; 8];
    let mut bit = 0;
    while bit < 64 {
        let mut row = 0;
        while row < 8 {
            if COLUMNS[bit] >> row & 1 == 1 {
                masks[row] |= 1 << bit;
            }
            row += 1;
        }
        bit += 1;
    }
    masks
};

const NOT_A_SINGLE_FLIP: u8 = 255;

/// From a check mismatch to the flipped bit: 0..64 is data, 64..72 is check.
const CULPRIT: [u8; 256] = {
    let mut table = [NOT_A_SINGLE_FLIP; 256];
    let mut bit = 0;
    while bit < 64 {
        table[COLUMNS[bit] as usize] = bit as u8;
        bit += 1;
    }
    let mut row = 0;
    while row < 8 {
        table[1 << row] = 64 + row as u8;
        row += 1;
    }
    table
};

#[inline(always)]
fn encode(data: u64) -> u8 {
    let mut check = 0;
    for (row, mask) in MASKS.iter().enumerate() {
        check |= (((data & mask).count_ones() & 1) as u8) << row;
    }
    check
}

impl Secded {
    /// Reads word `i`, repairing it first if needed.
    #[inline(always)]
    fn checked(&mut self, i: usize, addr: u32) -> Result<u64, Trap> {
        let (Some(&data), Some(&check)) = (self.data.get(i), self.check.get(i)) else {
            return Err(Trap::BadAddress(addr));
        };
        let mismatch = encode(data) ^ check;
        if mismatch == 0 { Ok(data) } else { self.repair(i, mismatch) }
    }

    #[cold]
    fn repair(&mut self, i: usize, mismatch: u8) -> Result<u64, Trap> {
        match CULPRIT[mismatch as usize] {
            NOT_A_SINGLE_FLIP => return Err(Trap::Uncorrectable(i as u32 * 8)),
            bit @ 0..64 => self.data[i] ^= 1 << bit,
            bit => self.check[i] ^= 1 << (bit - 64),
        }
        self.repairs += 1;
        Ok(self.data[i])
    }
}

impl Memory for Secded {
    const NAME: &'static str = "secded";

    fn from_image(image: &[u8]) -> Self {
        let data: Vec<u64> = words32(image)
            .as_chunks::<2>()
            .0
            .iter()
            .map(|[low, high]| u64::from(*low) | u64::from(*high) << 32)
            .collect();
        let check = data.iter().map(|&d| encode(d)).collect();
        Secded { data, check, repairs: 0 }
    }

    fn len(&self) -> usize {
        self.data.len() * 8
    }

    #[inline(always)]
    fn load32(&mut self, addr: u32) -> Result<u32, Trap> {
        let i = word_index(addr)?;
        Ok((self.checked(i / 2, addr)? >> (32 * (i % 2))) as u32)
    }

    #[inline(always)]
    fn store32(&mut self, addr: u32, value: u32) -> Result<(), Trap> {
        let i = word_index(addr)?;
        let shift = 32 * (i % 2);
        let old = self.checked(i / 2, addr)?;
        let new = old & !(0xFFFF_FFFF << shift) | u64::from(value) << shift;
        self.data[i / 2] = new;
        self.check[i / 2] = encode(new);
        Ok(())
    }

    fn scrub_range(&mut self, start: usize, count: usize) -> Result<(), Trap> {
        for i in start / 8..(start + count).min(self.len()) / 8 {
            self.checked(i, i as u32 * 8)?;
        }
        Ok(())
    }

    fn repairs(&self) -> u64 {
        self.repairs
    }

    fn raw_bits(&self) -> usize {
        self.data.len() * 72
    }

    fn flip(&mut self, bit: usize) {
        let data_bits = self.data.len() * 64;
        if bit < data_bits {
            self.data[bit / 64] ^= 1 << (bit % 64);
        } else {
            let bit = bit - data_bits;
            self.check[bit / 8] ^= 1 << (bit % 8);
        }
    }

    fn locate(&self, bit: usize) -> usize {
        let data_bits = self.data.len() * 64;
        if bit < data_bits { bit / 8 } else { bit - data_bits }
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
    fn every_double_flip_in_a_word_is_detected() {
        let clean = Secded::from_image(&0xDEAD_BEEF_0123_4567u64.to_le_bytes());
        for a in 0..72 {
            for b in a + 1..72 {
                let mut m = clean.clone();
                m.flip(a);
                m.flip(b);
                assert_eq!(m.scrub(), Err(Trap::Uncorrectable(0)), "bits {a} and {b}");
            }
        }
    }
}
