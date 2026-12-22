//! Just enough JSON to write our own messages.

use std::fmt::Write;

/// Quotes raw bytes, one character per byte, so that the page can compare two
/// replies byte by byte even when one of them is no longer valid text.
pub fn bytes(raw: &[u8]) -> String {
    let mut out = String::with_capacity(raw.len() + 2);
    out.push('"');
    for &byte in raw {
        match byte {
            b'"' => out.push_str("\\\""),
            b'\\' => out.push_str("\\\\"),
            // `<` is escaped too, so a reply can never close a script element.
            0..0x20 | 0x7F.. | b'<' => {
                let _ = write!(out, "\\u{byte:04x}");
            }
            _ => out.push(byte as char),
        }
    }
    out.push('"');
    out
}

pub fn list<T: std::fmt::Display>(items: impl IntoIterator<Item = T>) -> String {
    let items: Vec<String> = items.into_iter().map(|i| i.to_string()).collect();
    format!("[{}]", items.join(","))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_byte_is_safe() {
        assert_eq!(bytes(b"a\"\\\r\n<\xFF"), r#""a\"\\\u000d\u000a\u003c\u00ff""#);
        let all: Vec<u8> = (0..=255).collect();
        assert!(bytes(&all).bytes().all(|b| (0x20..0x7F).contains(&b)));
        assert_eq!(list([1, 2]), "[1,2]");
    }
}
