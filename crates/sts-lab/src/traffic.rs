//! The fixed list of requests every experiment plays.

use sts_core::host::get;

pub fn requests() -> Vec<Vec<u8>> {
    let paths = [
        "/",
        "/visits",
        "/prime?n=97",
        "/",
        "/visits",
        "/prime?n=7919",
        "/missing",
        "/visits",
        "/",
        "/prime?n=7921",
        "/visits",
        "/prime?n=x",
        "/",
        "/prime?n=2",
        "/visits",
        "/prime?n=1",
        "/",
        "/visits",
        "/prime?n=104729",
    ];
    let mut all: Vec<_> = paths.iter().map(|p| get(p)).collect();
    all.push(b"POST / HTTP/1.1\r\n\r\n".to_vec());
    all
}
