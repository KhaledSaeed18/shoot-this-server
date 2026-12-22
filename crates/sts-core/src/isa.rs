//! The instruction set. Every instruction is four bytes: an operation and three
//! operand bytes `a`, `b`, `c`. A 16-bit constant or address uses `b` and `c`.
//!
//! Unused operand bits are ignored, not rejected. Rejecting them would make
//! damaged programs crash more often and flatter the protected memory.

macro_rules! instructions {
    ($($name:ident = $code:literal, $text:literal, $shape:ident;)*) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        #[repr(u8)]
        pub enum Op { $($name = $code),* }

        impl Op {
            pub const ALL: &[Op] = &[$(Op::$name),*];

            #[inline(always)]
            pub fn decode(byte: u8) -> Option<Op> {
                match byte { $($code => Some(Op::$name),)* _ => None }
            }

            pub fn text(self) -> &'static str {
                match self { $(Op::$name => $text),* }
            }

            pub fn shape(self) -> Shape {
                match self { $(Op::$name => Shape::$shape),* }
            }
        }
    };
}

/// Which operands an instruction takes, as written in assembly.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    /// `ret`
    None,
    /// `push a`
    A,
    /// `mov a, b`
    Ab,
    /// `add a, b, c`
    Abc,
    /// `addi a, b, -1`
    AbSmall,
    /// `li a, 1234`
    AWide,
    /// `jmp label`
    Wide,
    /// `jeq a, b, label`: both registers share operand byte `a`
    PairWide,
    /// `ld8 a, [b+4]`
    Load,
}

instructions! {
    // 0 is deliberately not an instruction: running into empty memory stops.
    Halt = 0x01, "halt", None;
    Li   = 0x02, "li",   AWide;
    Mov  = 0x03, "mov",  Ab;
    Add  = 0x04, "add",  Abc;
    Addi = 0x05, "addi", AbSmall;
    Sub  = 0x06, "sub",  Abc;
    Mul  = 0x07, "mul",  Abc;
    Divu = 0x08, "divu", Abc;
    Remu = 0x09, "remu", Abc;
    And  = 0x0A, "and",  Abc;
    Or   = 0x0B, "or",   Abc;
    Xor  = 0x0C, "xor",  Abc;
    Shl  = 0x0D, "shl",  Abc;
    Shr  = 0x0E, "shr",  Abc;
    Ld8  = 0x0F, "ld8",  Load;
    Ld32 = 0x10, "ld32", Load;
    St8  = 0x11, "st8",  Load;
    St32 = 0x12, "st32", Load;
    Jmp  = 0x13, "jmp",  Wide;
    Jz   = 0x14, "jz",   AWide;
    Jnz  = 0x15, "jnz",  AWide;
    Jeq  = 0x16, "jeq",  PairWide;
    Jne  = 0x17, "jne",  PairWide;
    Jlt  = 0x18, "jlt",  PairWide;
    Jge  = 0x19, "jge",  PairWide;
    Call = 0x1A, "call", Wide;
    Ret  = 0x1B, "ret",  None;
    Push = 0x1C, "push", A;
    Pop  = 0x1D, "pop",  A;
    // Wait for a request, store it at address a, and put its length in b.
    // On entry b holds the room available.
    Recv = 0x1E, "recv", Ab;
    // Send b bytes from address a.
    Send = 0x1F, "send", Ab;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decode_inverts_the_encoding() {
        for &op in Op::ALL {
            assert_eq!(Op::decode(op as u8), Some(op));
        }
        let valid = (0..=255).filter(|&b| Op::decode(b).is_some()).count();
        assert_eq!(valid, Op::ALL.len());
        assert_eq!(Op::decode(0), None);
    }
}
