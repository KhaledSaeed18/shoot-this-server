//! Eight check bits for every 32 data bits (a Hsiao code). One flip among the
//! 40 can be located, two flips can always be noticed, three or more may fool it.
//!
//! Eight check bits could guard 64 data bits, which is what memory hardware
//! does. But this machine reads and writes 32 bits at a time, so a wider word
//! means checking data nobody asked for, and re-checking it on every store.

/// The check pattern of each data bit: 32 different values with an odd number of
/// ones. Values with a single one belong to the check bits. Any two patterns
/// combine to an even number of ones, which is how a double flip shows.
///
/// Any such set works. This one came out of a random search for the set that
/// triple flips fool least often: 28% of the time, against 56% for the first 32
/// patterns in counting order.
const COLUMNS: [u8; 32] = [
    0x0E, 0x19, 0x25, 0x2A, 0x37, 0x4A, 0x4C, 0x52, 0x70, 0x75, 0x8C, 0x92, 0x97, 0xA4, 0xA7, 0xA8,
    0xAD, 0xB9, 0xBC, 0xBF, 0xC1, 0xC7, 0xCB, 0xD3, 0xD6, 0xDC, 0xDF, 0xE0, 0xE3, 0xEA, 0xF1, 0xFE,
];

/// The check bits of every value of every data byte. Four lookups are faster
/// here than computing eight parities.
static CHECK_OF_BYTE: [[u8; 256]; 4] = {
    let mut table = [[0; 256]; 4];
    let mut byte = 0;
    while byte < 4 {
        let mut value = 0;
        while value < 256 {
            let mut bit = 0;
            while bit < 8 {
                if value >> bit & 1 == 1 {
                    table[byte][value] ^= COLUMNS[byte * 8 + bit];
                }
                bit += 1;
            }
            value += 1;
        }
        byte += 1;
    }
    table
};

const NOT_A_SINGLE_FLIP: u8 = 255;

/// From a check mismatch to the flipped bit: 0..32 is data, 32..40 is check.
static CULPRIT: [u8; 256] = {
    let mut table = [NOT_A_SINGLE_FLIP; 256];
    let mut bit = 0;
    while bit < 32 {
        table[COLUMNS[bit] as usize] = bit as u8;
        bit += 1;
    }
    let mut row = 0;
    while row < 8 {
        table[1 << row] = 32 + row as u8;
        row += 1;
    }
    table
};

/// The share of triple flips in one word that look like a single flip elsewhere.
pub const TRIPLE_FLIPS_THAT_FOOL_IT: f64 = 2732.0 / 9880.0;

#[inline(always)]
pub fn encode(data: u32) -> u8 {
    let b = data.to_le_bytes();
    let t = &CHECK_OF_BYTE;
    t[0][b[0] as usize] ^ t[1][b[1] as usize] ^ t[2][b[2] as usize] ^ t[3][b[3] as usize]
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Clean,
    /// One flip explains the mismatch; this is the data without it.
    Fixed(u32),
    Broken,
}

#[inline]
pub fn inspect(data: u32, check: u8) -> Verdict {
    match encode(data) ^ check {
        0 => Verdict::Clean,
        mismatch => match CULPRIT[mismatch as usize] {
            NOT_A_SINGLE_FLIP => Verdict::Broken,
            bit @ 0..32 => Verdict::Fixed(data ^ 1 << bit),
            _ => Verdict::Fixed(data), // The flip hit a check bit.
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DATA: u32 = 0xDEAD_BEEF;

    fn flipped(bits: &[u32]) -> Verdict {
        let (mut data, mut check) = (DATA, encode(DATA));
        for &bit in bits {
            if bit < 32 { data ^= 1 << bit } else { check ^= 1 << (bit - 32) }
        }
        inspect(data, check)
    }

    #[test]
    fn fixes_every_single_flip_and_notices_every_double() {
        assert_eq!(flipped(&[]), Verdict::Clean);
        for a in 0..40 {
            assert_eq!(flipped(&[a]), Verdict::Fixed(DATA), "bit {a}");
            for b in a + 1..40 {
                assert_eq!(flipped(&[a, b]), Verdict::Broken, "bits {a} and {b}");
            }
        }
    }

    /// The siege predictions need the exact share.
    #[test]
    fn some_triple_flips_look_like_a_single_one() {
        let (mut fooled, mut all) = (0, 0);
        for a in 0..40 {
            for b in a + 1..40 {
                for c in b + 1..40 {
                    all += 1;
                    fooled += u32::from(flipped(&[a, b, c]) != Verdict::Broken);
                }
            }
        }
        assert_eq!((fooled, all), (2732, 9880));
        assert_eq!(f64::from(fooled) / f64::from(all), TRIPLE_FLIPS_THAT_FOOL_IT);
    }
}
