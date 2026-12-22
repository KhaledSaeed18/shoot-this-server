//! The interpreter. [`step`] is a plain function: it owns no state, so between
//! two instructions everything the program knows is in the arena, where it can
//! be hit. That includes the registers, the program counter and the stack
//! pointer, which live at the fixed addresses below.

use crate::isa::Op;
use crate::memory::{Memory, Trap};

pub const REGISTERS: u32 = 0;
pub const REGISTER_COUNT: u32 = 16;
pub const PC: u32 = 64;
pub const SP: u32 = 68;
/// Bytes at the start of the arena reserved for the machine state above.
pub const CPU_SIZE: u32 = 72;

/// The program's only link to the outside.
pub trait Io {
    /// Hands over the next request once, or `None` if there is none yet.
    fn take_request(&mut self) -> Option<&[u8]>;
    fn send(&mut self, byte: u8) -> Result<(), Trap>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Ran,
    /// The program is waiting for a request that has not arrived. Nothing
    /// changed; the same instruction runs again next time.
    Waiting,
}

#[inline(always)]
fn reg(n: u8) -> u32 {
    REGISTERS + 4 * (u32::from(n) % REGISTER_COUNT)
}

/// Runs one instruction.
#[inline(always)]
pub fn step<M: Memory>(m: &mut M, io: &mut impl Io) -> Result<Step, Trap> {
    let pc = m.load32(PC)?;
    let [code, a, b, c] = m.load32(pc)?.to_le_bytes();
    let op = Op::decode(code).ok_or(Trap::IllegalInstruction(code))?;
    let wide = u32::from(u16::from_le_bytes([b, c]));
    let mut next = pc.wrapping_add(4);

    macro_rules! compute {
        ($f:expr) => {{
            let (x, y) = (m.load32(reg(b))?, m.load32(reg(c))?);
            let f: fn(u32, u32) -> u32 = $f;
            m.store32(reg(a), f(x, y))?;
        }};
    }
    macro_rules! divide {
        ($f:expr) => {{
            let (x, y) = (m.load32(reg(b))?, m.load32(reg(c))?);
            let f: fn(u32, u32) -> Option<u32> = $f;
            m.store32(reg(a), f(x, y).ok_or(Trap::DivideByZero)?)?;
        }};
    }
    macro_rules! branch {
        ($f:expr) => {{
            let (x, y) = (m.load32(reg(a >> 4))?, m.load32(reg(a & 15))?);
            let f: fn(u32, u32) -> bool = $f;
            if f(x, y) {
                next = wide;
            }
        }};
    }

    match op {
        Op::Halt => return Err(Trap::Halted),
        Op::Li => m.store32(reg(a), wide)?,
        Op::Mov => {
            let value = m.load32(reg(b))?;
            m.store32(reg(a), value)?;
        }
        Op::Addi => {
            let value = m.load32(reg(b))?;
            m.store32(reg(a), value.wrapping_add_signed(i32::from(c as i8)))?;
        }
        Op::Add => compute!(u32::wrapping_add),
        Op::Sub => compute!(u32::wrapping_sub),
        Op::Mul => compute!(u32::wrapping_mul),
        Op::And => compute!(|x, y| x & y),
        Op::Or => compute!(|x, y| x | y),
        Op::Xor => compute!(|x, y| x ^ y),
        Op::Shl => compute!(u32::wrapping_shl),
        Op::Shr => compute!(u32::wrapping_shr),
        Op::Divu => divide!(u32::checked_div),
        Op::Remu => divide!(u32::checked_rem),
        Op::Ld8 => {
            let base = m.load32(reg(b))?;
            let value = m.load8(base.wrapping_add(u32::from(c)))?;
            m.store32(reg(a), u32::from(value))?;
        }
        Op::Ld32 => {
            let base = m.load32(reg(b))?;
            let value = m.load32(base.wrapping_add(u32::from(c)))?;
            m.store32(reg(a), value)?;
        }
        Op::St8 => {
            let (value, base) = (m.load32(reg(a))?, m.load32(reg(b))?);
            m.store8(base.wrapping_add(u32::from(c)), value as u8)?;
        }
        Op::St32 => {
            let (value, base) = (m.load32(reg(a))?, m.load32(reg(b))?);
            m.store32(base.wrapping_add(u32::from(c)), value)?;
        }
        Op::Jmp => next = wide,
        Op::Jz => {
            if m.load32(reg(a))? == 0 {
                next = wide;
            }
        }
        Op::Jnz => {
            if m.load32(reg(a))? != 0 {
                next = wide;
            }
        }
        Op::Jeq => branch!(|x, y| x == y),
        Op::Jne => branch!(|x, y| x != y),
        Op::Jlt => branch!(|x, y| x < y),
        Op::Jge => branch!(|x, y| x >= y),
        Op::Call => {
            push(m, next)?;
            next = wide;
        }
        Op::Ret => next = pop(m)?,
        Op::Push => {
            let value = m.load32(reg(a))?;
            push(m, value)?;
        }
        Op::Pop => {
            let value = pop(m)?;
            m.store32(reg(a), value)?;
        }
        Op::Recv => {
            let (at, room) = (m.load32(reg(a))?, m.load32(reg(b))?);
            let Some(request) = io.take_request() else {
                return Ok(Step::Waiting);
            };
            let mut length = 0;
            for &byte in request.iter().take(room as usize) {
                m.store8(at.wrapping_add(length), byte)?;
                length += 1;
            }
            m.store32(reg(b), length)?;
        }
        Op::Send => {
            let (at, length) = (m.load32(reg(a))?, m.load32(reg(b))?);
            for i in 0..length {
                io.send(m.load8(at.wrapping_add(i))?)?;
            }
        }
    }
    m.store32(PC, next)?;
    Ok(Step::Ran)
}

#[inline(always)]
fn push<M: Memory>(m: &mut M, value: u32) -> Result<(), Trap> {
    let sp = m.load32(SP)?.wrapping_sub(4);
    m.store32(sp, value)?;
    m.store32(SP, sp)
}

#[inline(always)]
fn pop<M: Memory>(m: &mut M) -> Result<u32, Trap> {
    let sp = m.load32(SP)?;
    let value = m.load32(sp)?;
    m.store32(SP, sp.wrapping_add(4))?;
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Plain, Secded, Voted, asm::assemble};

    struct NoIo;
    impl Io for NoIo {
        fn take_request(&mut self) -> Option<&[u8]> {
            None
        }
        fn send(&mut self, _: u8) -> Result<(), Trap> {
            Ok(())
        }
    }

    /// Runs `body` until it halts and returns the first registers.
    fn run<M: Memory>(body: &str) -> (Trap, [u32; 4]) {
        let source = format!(
            ".region cpu\n.space 64\n.word start\n.word stack_end\n.region code\nstart:\n{body}\n\
             .region stack\n.space 32\nstack_end:\n"
        );
        let mut m = M::from_image(&assemble(&source).unwrap().image);
        for _ in 0..10_000 {
            if let Err(trap) = step(&mut m, &mut NoIo) {
                return (trap, std::array::from_fn(|i| m.load32(4 * i as u32).unwrap()));
            }
        }
        panic!("did not halt");
    }

    fn everywhere(body: &str, trap: Trap, registers: [u32; 4]) {
        assert_eq!(run::<Plain>(body), (trap, registers), "plain");
        assert_eq!(run::<Voted>(body), (trap, registers), "voted");
        assert_eq!(run::<Secded>(body), (trap, registers), "secded");
    }

    #[test]
    fn arithmetic() {
        everywhere(
            "li r0, 1000\nli r1, 7\nremu r2, r0, r1\ndivu r3, r0, r1\nmul r0, r3, r1\nadd r0, r0, r2\nhalt",
            Trap::Halted,
            [1000, 7, 6, 142],
        );
        everywhere(
            "li r0, 5\naddi r0, r0, -6\nli r1, 31\nshr r2, r0, r1\nshl r3, r2, r1\nhalt",
            Trap::Halted,
            [u32::MAX, 31, 1, 1 << 31],
        );
    }

    #[test]
    fn calls_loops_and_the_stack() {
        // Sum 1..=10 in a subroutine that saves the register it uses.
        everywhere(
            "li r1, 10\nli r2, 99\ncall sum\nhalt\n\
             sum:\npush r2\nli r0, 0\nli r2, 0\nmore:\naddi r2, r2, 1\nadd r0, r0, r2\n\
             jlt r2, r1, more\npop r2\nret",
            Trap::Halted,
            [55, 10, 99, 0],
        );
    }

    #[test]
    fn bytes_and_words_share_memory() {
        everywhere(
            "li r0, cell\nli r1, 0x1234\nst32 r1, [r0]\nld8 r2, [r0+1]\nst8 r2, [r0+3]\n\
             ld32 r3, [r0]\nhalt\ncell:\n.word 0",
            Trap::Halted,
            [100, 0x1234, 0x12, 0x1200_1234],
        );
    }

    #[test]
    fn mistakes_trap() {
        everywhere("li r0, 1\ndivu r0, r0, r1\nhalt", Trap::DivideByZero, [1, 0, 0, 0]);
        everywhere("li r0, 65532\nld32 r1, [r0]\nhalt", Trap::BadAddress(65532), [65532, 0, 0, 0]);
        everywhere("li r0, 1\nld32 r1, [r0]\nhalt", Trap::Misaligned(1), [1, 0, 0, 0]);
        everywhere(".word 0xEE", Trap::IllegalInstruction(0xEE), [0; 4]);
    }

    #[test]
    fn waiting_changes_nothing() {
        let source =
            ".region cpu\n.space 64\n.word start\n.word 0\n.region code\nstart:\nrecv r0, r1\n";
        let mut m = Plain::from_image(&assemble(source).unwrap().image);
        let before = m.raw();
        for _ in 0..5 {
            assert_eq!(step(&mut m, &mut NoIo), Ok(Step::Waiting));
        }
        assert_eq!(m.raw(), before);
    }
}
