//! A two-pass assembler. The whole arena image is written in its language:
//! code, page text, buffers and stack.
//!
//! ```text
//! .region code            ; starts a named region (for the memory map)
//! .equ ROOM, 255          ; names a number
//! loop:                   ; names the current address
//!     li   r1, buffer+4   ; expressions use + and - only
//!     ld8  r2, [r1+3]
//!     jne  r2, r3, loop
//! .ascii "GET \r\n"       ; also .word, .space, .align
//! ```

use crate::isa::{Op, Shape};
use std::collections::HashMap;
use std::ops::Range;

#[derive(Clone, Debug)]
pub struct Program {
    /// The arena's starting content, padded to a multiple of eight bytes.
    pub image: Vec<u8>,
    pub regions: Vec<Region>,
    pub symbols: HashMap<String, u32>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Region {
    pub name: String,
    pub range: Range<usize>,
}

impl Program {
    pub fn region_of(&self, addr: usize) -> &str {
        let found = self.regions.iter().find(|r| r.range.contains(&addr));
        found.map_or("padding", |r| &r.name)
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct AsmError {
    pub line: usize,
    pub message: String,
}

impl std::fmt::Display for AsmError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "line {}: {}", self.line, self.message)
    }
}

impl std::error::Error for AsmError {}

type Symbols = HashMap<String, u32>;

pub fn assemble(source: &str) -> Result<Program, AsmError> {
    let mut symbols = Symbols::new();
    // The first pass only learns the symbols, so unknown names count as zero.
    let first = pass(source, &mut symbols, false)?.0.len();
    let (mut image, mut regions) = pass(source, &mut symbols, true)?;
    let used = image.len();
    if used != first {
        return Err(AsmError { line: 0, message: "a size depends on a name defined later".into() });
    }
    image.resize(used.next_multiple_of(8), 0);
    if image.len() > 1 << 16 {
        return Err(AsmError { line: 0, message: "program is larger than 64 KiB".into() });
    }
    if let Some(last) = regions.last_mut() {
        last.range.end = used;
    }
    regions.retain(|r| !r.range.is_empty());
    Ok(Program { image, regions, symbols })
}

fn pass(
    source: &str,
    symbols: &mut Symbols,
    last: bool,
) -> Result<(Vec<u8>, Vec<Region>), AsmError> {
    let mut out = Vec::new();
    let mut regions: Vec<Region> = Vec::new();
    for (i, line) in source.lines().enumerate() {
        let mut text = strip_comment(line).trim();
        let result = (|| {
            if let Some((name, rest)) = text.split_once(':')
                && is_name(name)
            {
                if symbols.insert(name.into(), out.len() as u32).is_some() && !last {
                    return Err(format!("`{name}` is defined twice"));
                }
                text = rest.trim();
            }
            if text.is_empty() {
                return Ok(());
            }
            let (word, rest) = text.split_once(char::is_whitespace).unwrap_or((text, ""));
            let rest = rest.trim();
            let known = if last { Some(&*symbols) } else { None };
            match word {
                ".region" => {
                    out.resize(out.len().next_multiple_of(4), 0);
                    let here = out.len();
                    if let Some(previous) = regions.last_mut() {
                        previous.range.end = here;
                    }
                    regions.push(Region { name: rest.into(), range: here..here });
                }
                ".equ" => {
                    let (name, value) =
                        rest.split_once(',').ok_or("expected `.equ NAME, value`")?;
                    let value = evaluate(value, known)?;
                    symbols.insert(name.trim().into(), value);
                }
                ".ascii" => out.extend(string(rest)?),
                ".word" => {
                    for item in rest.split(',') {
                        out.extend(evaluate(item, known)?.to_le_bytes());
                    }
                }
                ".space" => {
                    // Must be known in the first pass, since it moves addresses.
                    let count = evaluate(rest, Some(symbols))? as usize;
                    out.resize(out.len() + count, 0);
                }
                ".align" => {
                    let to = evaluate(rest, Some(symbols))? as usize;
                    out.resize(out.len().next_multiple_of(to.max(1)), 0);
                }
                _ => {
                    if !out.len().is_multiple_of(4) {
                        return Err("instruction does not start on a multiple of four".into());
                    }
                    out.extend(instruction(word, rest, known)?);
                }
            }
            Ok(())
        })();
        result.map_err(|message: String| AsmError { line: i + 1, message })?;
    }
    Ok((out, regions))
}

/// Cuts a `;` comment, unless the `;` is inside quotes.
fn strip_comment(line: &str) -> &str {
    let mut quote = None;
    let mut escaped = false;
    for (i, ch) in line.char_indices() {
        match (quote, ch) {
            _ if escaped => escaped = false,
            (Some(_), '\\') => escaped = true,
            (Some(q), _) if q == ch => quote = None,
            (None, '"' | '\'') => quote = Some(ch),
            (None, ';') => return &line[..i],
            _ => {}
        }
    }
    line
}

fn is_name(text: &str) -> bool {
    text.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && text.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn instruction(word: &str, rest: &str, known: Option<&Symbols>) -> Result<[u8; 4], String> {
    let op = Op::ALL
        .iter()
        .copied()
        .find(|op| op.text() == word)
        .ok_or_else(|| format!("unknown instruction `{word}`"))?;
    let operands: Vec<&str> = match rest {
        "" => Vec::new(),
        _ => rest.split(',').map(str::trim).collect(),
    };
    let wide = |text| -> Result<[u8; 2], String> {
        let value = evaluate(text, known)?;
        let value =
            u16::try_from(value).map_err(|_| format!("`{text}` does not fit in 16 bits"))?;
        Ok(value.to_le_bytes())
    };
    let [a, b, c] = match (op.shape(), operands.as_slice()) {
        (Shape::None, []) => [0, 0, 0],
        (Shape::A, [a]) => [register(a)?, 0, 0],
        (Shape::Ab, [a, b]) => [register(a)?, register(b)?, 0],
        (Shape::Abc, [a, b, c]) => [register(a)?, register(b)?, register(c)?],
        (Shape::AbSmall, [a, b, n]) => {
            let value = evaluate(n, known)? as i32;
            let value = i8::try_from(value).map_err(|_| format!("`{n}` does not fit in 8 bits"))?;
            [register(a)?, register(b)?, value as u8]
        }
        (Shape::AWide, [a, n]) => {
            let [low, high] = wide(n)?;
            [register(a)?, low, high]
        }
        (Shape::Wide, [n]) => {
            let [low, high] = wide(n)?;
            [0, low, high]
        }
        (Shape::PairWide, [x, y, n]) => {
            let [low, high] = wide(n)?;
            [register(x)? << 4 | register(y)?, low, high]
        }
        (Shape::Load, [a, place]) => {
            let inner = place
                .strip_prefix('[')
                .and_then(|p| p.strip_suffix(']'))
                .ok_or("expected an address like `[r1+4]`")?;
            let (base, offset) = inner.split_once('+').unwrap_or((inner, "0"));
            let offset = evaluate(offset, known)?;
            let offset = u8::try_from(offset).map_err(|_| "offset does not fit in 8 bits")?;
            [register(a)?, register(base.trim())?, offset]
        }
        _ => return Err(format!("wrong operands for `{word}`")),
    };
    Ok([op as u8, a, b, c])
}

fn register(text: &str) -> Result<u8, String> {
    let number = text.strip_prefix('r').and_then(|n| n.parse::<u8>().ok());
    number.filter(|&n| n < 16).ok_or_else(|| format!("`{text}` is not a register"))
}

/// Adds and subtracts numbers, characters and names. Without `known`, names
/// count as zero.
fn evaluate(text: &str, known: Option<&Symbols>) -> Result<u32, String> {
    let text = text.trim();
    if let Some(inner) = text.strip_prefix('\'').and_then(|t| t.strip_suffix('\'')) {
        return match unescape(inner)?.as_slice() {
            [byte] => Ok(u32::from(*byte)),
            _ => Err(format!("{text} is not one character")),
        };
    }
    let mut total = 0u32;
    let mut rest = text;
    let mut sign = '+';
    if let Some(negative) = text.strip_prefix('-') {
        (sign, rest) = ('-', negative);
    }
    loop {
        let end = rest.find(['+', '-']).unwrap_or(rest.len());
        let term = rest[..end].trim();
        let value = if let Some(hex) = term.strip_prefix("0x") {
            u32::from_str_radix(hex, 16).map_err(|_| format!("bad number `{term}`"))?
        } else if term.starts_with(|c: char| c.is_ascii_digit()) {
            term.parse().map_err(|_| format!("bad number `{term}`"))?
        } else if !is_name(term) {
            return Err(format!("cannot read `{text}`"));
        } else if let Some(symbols) = known {
            *symbols.get(term).ok_or_else(|| format!("unknown name `{term}`"))?
        } else {
            0
        };
        total = if sign == '+' { total.wrapping_add(value) } else { total.wrapping_sub(value) };
        let Some(next) = rest[end..].chars().next() else {
            return Ok(total);
        };
        (sign, rest) = (next, &rest[end + 1..]);
    }
}

fn string(text: &str) -> Result<Vec<u8>, String> {
    let inner = text.strip_prefix('"').and_then(|t| t.strip_suffix('"'));
    unescape(inner.ok_or("expected text in double quotes")?)
}

fn unescape(text: &str) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let mut chars = text.chars();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            out.extend(ch.encode_utf8(&mut [0; 4]).bytes());
            continue;
        }
        out.push(match chars.next() {
            Some('n') => b'\n',
            Some('r') => b'\r',
            Some('0') => 0,
            Some(c @ ('\\' | '"' | '\'')) => c as u8,
            other => return Err(format!("unknown escape {other:?}")),
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_every_shape() {
        let p = assemble(
            "ret\npush r3\nmov r1, r2\nadd r1, r2, r3\naddi r1, r2, -2\nli r4, 0x1234\n\
             jmp end\njlt r5, r6, end\nld8 r7, [r8+9]\nend:",
        )
        .unwrap();
        let expected = [
            [0x1B, 0, 0, 0],
            [0x1C, 3, 0, 0],
            [0x03, 1, 2, 0],
            [0x04, 1, 2, 3],
            [0x05, 1, 2, 0xFE],
            [0x02, 4, 0x34, 0x12],
            [0x13, 0, 36, 0],
            [0x18, 0x56, 36, 0],
            [0x0F, 7, 8, 9],
        ];
        assert_eq!(p.image[..36], expected.concat());
        assert_eq!(p.image.len(), 40);
    }

    #[test]
    fn data_regions_and_expressions() {
        let p = assemble(
            ".region one\n.equ N, 3\na: .ascii \"x;\\n\" ; not text\n.region two\nb: .word b-a, 'A', N+1\n.space N",
        )
        .unwrap();
        assert_eq!(&p.image[..4], b"x;\n\0");
        assert_eq!(p.image[4..16], [4, 0, 0, 0, 65, 0, 0, 0, 4, 0, 0, 0]);
        assert_eq!(p.regions[0], Region { name: "one".into(), range: 0..4 });
        assert_eq!(p.regions[1], Region { name: "two".into(), range: 4..19 });
        assert_eq!(p.region_of(5), "two");
        assert_eq!(p.region_of(23), "padding");
    }

    #[test]
    fn mistakes_name_the_line() {
        let error = |source: &str| assemble(source).unwrap_err();
        assert_eq!(error("ret\nfly r1").line, 2);
        assert_eq!(error("jmp nowhere").message, "unknown name `nowhere`");
        assert_eq!(error("x:\nx:").message, "`x` is defined twice");
        assert_eq!(error("mov r1, r16").message, "`r16` is not a register");
        assert_eq!(error("li r1, 70000").message, "`70000` does not fit in 16 bits");
        assert_eq!(error("addi r1, r1, 128").message, "`128` does not fit in 8 bits");
        assert_eq!(error("add r1, r2").message, "wrong operands for `add`");
        assert_eq!(error(".ascii \"x\"\nret").line, 2);
        assert_eq!(error(".equ A, B\n.space A\n.equ B, 8").line, 0);
    }
}
