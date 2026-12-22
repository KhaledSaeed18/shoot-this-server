//! The trusted front door. It speaks just enough HTTP for the page, and passes
//! on a damaged server's reply only when the reply is right.

use crate::range::{Answer, Range, Side, Victim};
use std::io::{self, Read, Write};
use std::net::{IpAddr, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

pub const PAGE: &str = include_str!("page.html");
const MOST_CONNECTIONS: usize = 600;
const MOST_HEAD: usize = 8 * 1024;
const PATIENCE: Duration = Duration::from_secs(5);
const MOST_SHOTS: u32 = 25;

pub fn accept(listener: &TcpListener, range: &Arc<Range>, behind_proxy: bool) {
    let open = Arc::new(AtomicUsize::new(0));
    for stream in listener.incoming() {
        let Ok(stream) = stream else { continue };
        if open.fetch_add(1, Ordering::Relaxed) >= MOST_CONNECTIONS {
            open.fetch_sub(1, Ordering::Relaxed);
            continue; // Closes the connection.
        }
        let (range, open) = (Arc::clone(range), Arc::clone(&open));
        std::thread::spawn(move || {
            // Errors here mean the visitor left; there is nobody to tell.
            let _ = handle(stream, &range, behind_proxy);
            open.fetch_sub(1, Ordering::Relaxed);
        });
    }
}

struct Request {
    method: String,
    path: String,
    forwarded_for: Option<IpAddr>,
}

/// Reads up to the blank line that ends the headers.
fn read_head(stream: &mut impl Read) -> io::Result<Option<String>> {
    let deadline = Instant::now() + PATIENCE;
    let mut head = Vec::new();
    let mut buffer = [0; 1024];
    while !head.windows(4).any(|w| w == b"\r\n\r\n") {
        if head.len() > MOST_HEAD || Instant::now() > deadline {
            return Ok(None);
        }
        match stream.read(&mut buffer)? {
            0 => return Ok(None),
            n => head.extend_from_slice(&buffer[..n]),
        }
    }
    Ok(String::from_utf8(head).ok())
}

fn parse(head: &str) -> Option<Request> {
    let mut lines = head.split("\r\n");
    let mut first = lines.next()?.split(' ');
    let (method, path) = (first.next()?, first.next()?);
    // The proxy appends the address it saw, so only the last one can be trusted.
    let forwarded_for = lines
        .filter_map(|line| line.split_once(':'))
        .filter(|(name, _)| name.eq_ignore_ascii_case("x-forwarded-for"))
        .last()
        .and_then(|(_, value)| value.rsplit(',').next()?.trim().parse().ok());
    path.starts_with('/').then(|| Request {
        method: method.into(),
        path: path.into(),
        forwarded_for,
    })
}

fn handle(mut stream: TcpStream, range: &Range, behind_proxy: bool) -> io::Result<()> {
    stream.set_read_timeout(Some(PATIENCE))?;
    stream.set_write_timeout(Some(PATIENCE))?;
    let peer = stream.peer_addr()?.ip();
    let Some(request) = read_head(&mut stream)?.as_deref().and_then(parse) else {
        return respond(&mut stream, "400 Bad Request", "text/plain", "Bad request.\n");
    };
    let visitor = request.forwarded_for.filter(|_| behind_proxy).unwrap_or(peer);
    let (path, query) = request.path.split_once('?').unwrap_or((&request.path, ""));
    match (request.method.as_str(), path) {
        ("GET", "/") => respond(&mut stream, "200 OK", "text/html; charset=utf-8", PAGE),
        ("GET", "/events") => watch(stream, range),
        ("GET", "/healthz") => respond(&mut stream, "200 OK", "text/plain", "ok\n"),
        ("POST", "/shoot") => {
            let wanted = query.strip_prefix("n=").map_or(Some(1), |n| n.parse().ok());
            let Some(wanted @ 1..=MOST_SHOTS) = wanted else {
                let text = format!("Ask for 1 to {MOST_SHOTS} shots.\n");
                return respond(&mut stream, "400 Bad Request", "text/plain", &text);
            };
            let fired = range.shoot(visitor, wanted);
            let status = if fired == 0 { "429 Too Many Requests" } else { "200 OK" };
            respond(&mut stream, status, "text/plain", &format!("{fired}\n"))
        }
        ("POST", path @ ("/wreck/engine" | "/wreck/supervisor")) => {
            let victim = if path.ends_with("engine") { Victim::Engine } else { Victim::Supervisor };
            let (status, text) = if range.wreck(visitor, victim) {
                ("200 OK", "1\n")
            } else {
                ("429 Too Many Requests", "One process a second, please.\n")
            };
            respond(&mut stream, status, "text/plain", text)
        }
        ("GET", _) => {
            let (side, rest) = if let Some(rest) = request.path.strip_prefix("/unprotected/") {
                (Side::Unprotected, rest)
            } else if let Some(rest) = request.path.strip_prefix("/protected/") {
                (Side::Protected, rest)
            } else {
                return respond(&mut stream, "404 Not Found", "text/plain", "Nothing here.\n");
            };
            let request = format!("GET /{rest} HTTP/1.1\r\n\r\n");
            match range.ask(visitor, &side, request.as_bytes()) {
                Answer::Reply(reply) => stream.write_all(&reply),
                Answer::Blocked => respond(
                    &mut stream,
                    "502 Bad Gateway",
                    "text/plain",
                    "The server sent a damaged page, so it was blocked here.\n",
                ),
                Answer::Down => respond(
                    &mut stream,
                    "503 Service Unavailable",
                    "text/plain",
                    "The server is down. A fresh one starts within seconds.\n",
                ),
                Answer::TooFast => {
                    respond(&mut stream, "429 Too Many Requests", "text/plain", "Slow down.\n")
                }
            }
        }
        _ => respond(&mut stream, "405 Method Not Allowed", "text/plain", "Not allowed.\n"),
    }
}

fn respond(stream: &mut TcpStream, status: &str, kind: &str, body: &str) -> io::Result<()> {
    let head = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\n\
         Content-Security-Policy: default-src 'none'; style-src 'unsafe-inline'; \
         script-src 'unsafe-inline'; connect-src 'self'; img-src data:; \
         base-uri 'none'; form-action 'none'; frame-ancestors 'none'\r\n\
         X-Content-Type-Options: nosniff\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(head.as_bytes())?;
    stream.write_all(body.as_bytes())
}

/// Streams updates until the visitor leaves.
fn watch(mut stream: TcpStream, range: &Range) -> io::Result<()> {
    let Some((first, updates)) = range.watch() else {
        let text = "Too many people are watching. Try again soon.\n";
        return respond(&mut stream, "503 Service Unavailable", "text/plain", text);
    };
    stream.write_all(
        b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-store\r\n\
          X-Accel-Buffering: no\r\nConnection: close\r\n\r\nretry: 1000\n\n",
    )?;
    write!(stream, "data: {first}\n\n")?;
    for update in updates {
        write!(stream, "data: {update}\n\n")?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_requests() {
        let head = "GET /a?b=1 HTTP/1.1\r\nHost: x\r\nX-Forwarded-For: 1.1.1.1, 9.8.7.6\r\n\r\n";
        let request = parse(head).unwrap();
        assert_eq!((request.method.as_str(), request.path.as_str()), ("GET", "/a?b=1"));
        assert_eq!(request.forwarded_for, Some(IpAddr::from([9, 8, 7, 6])));
        assert!(parse("GET http://x/ HTTP/1.1\r\n\r\n").is_none());
        assert!(parse("\r\n\r\n").is_none());
    }

    #[test]
    fn refuses_endless_and_cut_off_headers() {
        assert!(read_head(&mut io::repeat(b'a')).unwrap().is_none());
        assert!(read_head(&mut &b"GET / HTTP/1.1\r\n"[..]).unwrap().is_none());
        assert!(read_head(&mut &b"GET / HTTP/1.1\r\n\r\n"[..]).unwrap().is_some());
    }
}
