//! The arena: the only place where the program inside the machine may keep
//! anything. Every byte of an arena's storage, including spare copies and check
//! bits, is counted by [`Memory::raw_bits`] and can be hit by [`Memory::flip`].

pub mod ecc;
mod mirrored;
mod plain;
mod secded;
mod voted;

pub use mirrored::Mirrored;
pub use plain::Plain;
pub use secded::Secded;
pub use voted::Voted;

use std::fmt;

/// Why the machine stopped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trap {
    /// A load or store outside the arena.
    BadAddress(u32),
    /// A 32-bit access that does not start on a multiple of four.
    Misaligned(u32),
    /// The byte at this value is not an instruction.
    IllegalInstruction(u8),
    DivideByZero,
    /// The program executed `halt`. A server should never do this.
    Halted,
    /// Damage was detected but is too large to repair.
    Uncorrectable(u32),
    /// The program tried to send more than any real reply needs.
    ReplyTooLong,
}

impl fmt::Display for Trap {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Trap::BadAddress(a) => write!(f, "touched address {a:#x}, outside its memory"),
            Trap::Misaligned(a) => write!(f, "read or wrote across a word boundary at {a:#x}"),
            Trap::IllegalInstruction(op) => write!(f, "met illegal instruction {op:#04x}"),
            Trap::DivideByZero => write!(f, "divided by zero"),
            Trap::Halted => write!(f, "halted itself"),
            Trap::Uncorrectable(a) => write!(f, "found damage it could not repair at {a:#x}"),
            Trap::ReplyTooLong => write!(f, "sent an endless reply"),
        }
    }
}

pub trait Memory: Clone + Send + Sync {
    const NAME: &'static str;

    /// Builds an arena holding `image`. The length must be a multiple of eight.
    fn from_image(image: &[u8]) -> Self;

    /// Bytes the program can address.
    fn len(&self) -> usize;

    fn is_empty(&self) -> bool {
        self.len() == 0
    }

    fn load32(&mut self, addr: u32) -> Result<u32, Trap>;
    fn store32(&mut self, addr: u32, value: u32) -> Result<(), Trap>;

    #[inline(always)]
    fn load8(&mut self, addr: u32) -> Result<u8, Trap> {
        let word = self.load32(addr & !3)?;
        Ok((word >> (8 * (addr & 3))) as u8)
    }

    #[inline(always)]
    fn store8(&mut self, addr: u32, value: u8) -> Result<(), Trap> {
        let shift = 8 * (addr & 3);
        let word = self.load32(addr & !3)?;
        self.store32(addr & !3, word & !(0xFF << shift) | u32::from(value) << shift)
    }

    /// Checks and repairs `count` bytes from `start` (both multiples of eight),
    /// so that damage in data nobody reads cannot pile up.
    fn scrub_range(&mut self, start: usize, count: usize) -> Result<(), Trap>;

    fn scrub(&mut self) -> Result<(), Trap> {
        self.scrub_range(0, self.len())
    }

    /// Words repaired since the arena was built. Bookkeeping, not program state.
    fn repairs(&self) -> u64;

    /// Bits that can be hit, counting spare copies and check bits.
    fn raw_bits(&self) -> usize;

    /// Flips one stored bit, chosen from `0..raw_bits()`.
    fn flip(&mut self, bit: usize);

    /// The program address whose protection stored bit `bit` belongs to.
    fn locate(&self, bit: usize) -> usize;

    /// Whether stored bit `bit` is a check bit rather than data.
    fn is_check(&self, _bit: usize) -> bool {
        false
    }

    /// Every stored byte, in the order [`Memory::flip`] counts them.
    fn raw(&self) -> Vec<u8>;

    /// What the program would read back, address by address.
    fn image(&mut self) -> Result<Vec<u8>, Trap> {
        let mut out = Vec::with_capacity(self.len());
        for addr in (0..self.len() as u32).step_by(4) {
            out.extend_from_slice(&self.load32(addr)?.to_le_bytes());
        }
        Ok(out)
    }
}

/// Turns a byte address into a 32-bit word index.
#[inline(always)]
fn word_index(addr: u32) -> Result<usize, Trap> {
    if addr & 3 != 0 {
        return Err(Trap::Misaligned(addr));
    }
    Ok(addr as usize / 4)
}

fn words32(image: &[u8]) -> Vec<u32> {
    let (words, rest) = image.as_chunks::<4>();
    assert!(rest.is_empty() && words.len() % 2 == 0, "image length must be a multiple of 8");
    words.iter().map(|w| u32::from_le_bytes(*w)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Rng;

    fn image(len: usize) -> Vec<u8> {
        let mut rng = Rng::new(99);
        (0..len).map(|_| rng.next_u64() as u8).collect()
    }

    fn behaves_like_memory<M: Memory>() {
        let img = image(256);
        let mut m = M::from_image(&img);
        assert_eq!(m.image().unwrap(), img);
        assert_eq!(m.raw().len() * 8, m.raw_bits());

        let mut model = img;
        let mut rng = Rng::new(3);
        for _ in 0..20_000 {
            let addr = rng.below(256) as u32;
            let value = rng.next_u64() as u32;
            if rng.below(2) == 0 {
                m.store8(addr, value as u8).unwrap();
                model[addr as usize] = value as u8;
            } else {
                let addr = addr & !3;
                m.store32(addr, value).unwrap();
                model[addr as usize..][..4].copy_from_slice(&value.to_le_bytes());
            }
            assert_eq!(m.load8(addr).unwrap(), model[addr as usize]);
        }
        assert_eq!(m.image().unwrap(), model);
        assert_eq!(m.repairs(), 0);

        assert_eq!(m.load32(256), Err(Trap::BadAddress(256)));
        assert_eq!(m.store32(256, 0), Err(Trap::BadAddress(256)));
        assert_eq!(m.load8(u32::MAX), Err(Trap::BadAddress(!3)));
        assert_eq!(m.load32(2), Err(Trap::Misaligned(2)));
    }

    /// Hits every single stored bit once, and checks reading alone hides it and
    /// scrubbing alone removes it.
    fn repairs_any_single_flip<M: Memory>() {
        let img = image(256);
        let clean = M::from_image(&img);
        for bit in 0..clean.raw_bits() {
            let mut hit = clean.clone();
            hit.flip(bit);
            assert_ne!(hit.raw(), clean.raw(), "bit {bit} did not change anything");
            assert!(hit.locate(bit) < 256);
            let mut read = hit.clone();
            assert_eq!(read.image().unwrap(), img, "bit {bit} was visible to a reader");

            hit.scrub().unwrap();
            assert_eq!(hit.raw(), clean.raw(), "bit {bit} survived the scrub");
            assert_eq!(hit.repairs(), 1);
        }
    }

    #[test]
    fn plain_is_memory() {
        behaves_like_memory::<Plain>();
    }

    #[test]
    fn mirrored_is_memory() {
        behaves_like_memory::<Mirrored>();
    }

    #[test]
    fn voted_is_memory() {
        behaves_like_memory::<Voted>();
    }

    #[test]
    fn secded_is_memory() {
        behaves_like_memory::<Secded>();
    }

    #[test]
    fn mirrored_repairs_any_single_flip() {
        repairs_any_single_flip::<Mirrored>();
    }

    #[test]
    fn voted_repairs_any_single_flip() {
        repairs_any_single_flip::<Voted>();
    }

    #[test]
    fn secded_repairs_any_single_flip() {
        repairs_any_single_flip::<Secded>();
    }

    #[test]
    fn plain_keeps_the_damage() {
        let img = image(64);
        let mut m = Plain::from_image(&img);
        m.flip(8 * 10 + 3);
        m.scrub().unwrap();
        assert_eq!(m.load8(10).unwrap(), img[10] ^ 0b1000);
        assert_eq!(m.locate(8 * 10 + 3), 10);
    }

    /// With no repairs at all, theory says three copies of B bits give their
    /// first wrong vote after about sqrt(3*pi*B/4) random hits.
    #[test]
    fn voted_breaks_when_theory_says() {
        const LEN: usize = 65_536;
        let bits = (LEN * 8) as f64;
        let expected = (0.75 * std::f64::consts::PI * bits).sqrt();
        let mut rng = Rng::new(42);
        let trials = 2_000;
        let mut total = 0u64;
        for _ in 0..trials {
            let mut hit = std::collections::HashMap::<u64, u8>::new();
            loop {
                total += 1;
                let bit = rng.below(3 * bits as u64);
                let copies = hit.entry(bit % bits as u64).or_default();
                *copies ^= 1 << (bit / bits as u64);
                if copies.count_ones() == 2 {
                    break;
                }
            }
        }
        let mean = total as f64 / f64::from(trials);
        assert!((mean / expected - 1.0).abs() < 0.05, "mean {mean}, expected {expected}");
    }
}
