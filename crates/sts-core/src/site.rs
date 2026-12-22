//! The program that gets shot: a small website written in assembly.

use crate::asm::{Program, assemble};
use std::sync::LazyLock;

pub const SOURCE: &str = include_str!("../../../site/site.asm");

/// The longest request the program has room for. The host cuts longer ones,
/// which only loses headers the program never reads.
pub const REQUEST_ROOM: usize = 127;

pub static SITE: LazyLock<Program> =
    LazyLock::new(|| assemble(SOURCE).unwrap_or_else(|e| panic!("site.asm: {e}")));

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::{Outcome, get, serve};
    use crate::{Memory, Mirrored, Plain, Secded, Voted};

    fn body<M: Memory>(m: &mut M, request: &[u8]) -> (String, String) {
        let Outcome::Reply(reply) = serve(m, request) else {
            panic!("no reply to {:?}", String::from_utf8_lossy(request));
        };
        let text = String::from_utf8(reply).unwrap();
        let (head, body) = text.split_once("\r\n\r\n").unwrap();
        let length = head.split_once("Content-Length: ").unwrap().1;
        assert_eq!(length.parse(), Ok(body.len()), "wrong Content-Length in {head}");
        (head.lines().next().unwrap().into(), body.into())
    }

    fn works<M: Memory>() {
        let mut m = M::from_image(&SITE.image);
        let mut ask = |path: &str| body(&mut m, &get(path));
        let ok = "HTTP/1.1 200 OK";

        let (status, home) = ask("/");
        assert_eq!(status, ok);
        assert!(home.contains("Still here.") && home.ends_with("</p>\n"));

        for n in 1..=12 {
            let (status, text) = ask("/visits");
            assert_eq!(
                (status.as_str(), text),
                (ok, format!("<!doctype html><p>Visit number {n}.</p>\n"))
            );
        }

        let is_prime =
            |n: u32| n > 1 && (2..n).take_while(|d| d * d <= n).all(|d| !n.is_multiple_of(d));
        for n in (0..200).chain([7919, 7921, 9_999_991, 9_999_999]) {
            let answer = if is_prime(n) { "is" } else { "is not" };
            let expected = format!("<!doctype html><p>{n} {answer} prime.</p>\n");
            assert_eq!(ask(&format!("/prime?n={n}")), (ok.into(), expected));
        }

        for path in
            ["/prime", "/prime?", "/prime?n=12345678", "/prime?n=1x", "/prime?m=1", "/prime?n=-1"]
        {
            assert_eq!(ask(path).0, "HTTP/1.1 400 Bad Request", "{path}");
        }
        for path in ["/nope", "/visitsx", "/visit", "/favicon.ico"] {
            assert_eq!(ask(path).0, "HTTP/1.1 404 Not Found", "{path}");
        }
        assert_eq!(ask("/?utm=x").0, ok);

        assert_eq!(body(&mut m, b"POST / HTTP/1.1\r\n\r\n").0, "HTTP/1.1 405 Method Not Allowed");
        assert_eq!(body(&mut m, b"").0, "HTTP/1.1 405 Method Not Allowed");
        let long = format!("GET /{} HTTP/1.1\r\n\r\n", "a".repeat(5000));
        assert_eq!(body(&mut m, long.as_bytes()).0, "HTTP/1.1 404 Not Found");
        assert_eq!(m.repairs(), 0);
    }

    #[test]
    fn works_on_plain_memory() {
        works::<Plain>();
    }

    #[test]
    fn works_on_voted_memory() {
        works::<Voted>();
    }

    #[test]
    fn works_on_mirrored_memory() {
        works::<Mirrored>();
    }

    #[test]
    fn works_on_secded_memory() {
        works::<Secded>();
    }

    #[test]
    fn the_room_matches_the_program() {
        assert_eq!(SITE.symbols["ROOM"] as usize, REQUEST_ROOM);
    }

    /// Prints the memory map: `cargo test -p sts-core map -- --nocapture`.
    #[test]
    fn map() {
        for r in &SITE.regions {
            println!("{:8} {:5} bytes at {:#06x}", r.name, r.range.len(), r.range.start);
        }
        println!("total    {:5} bytes", SITE.image.len());
        assert!(SITE.image.len() < 4096, "the target should stay small and dense");
    }
}
