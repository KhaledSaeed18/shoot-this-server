//! Finds written pages through `/proc`.

use std::fs::{File, read_to_string};
use std::io;
use std::ops::Range;
use std::os::unix::fs::FileExt;

const PRESENT: u64 = 1 << 63;
/// Set for pages that belong to a file or are shared with other processes.
const FILE_OR_SHARED: u64 = 1 << 61;

pub fn written_pages() -> io::Result<Vec<Range<usize>>> {
    let bad = |what: &str| io::Error::other(format!("cannot read /proc/self/maps: {what}"));
    let page = page_size()?;
    let map = File::open("/proc/self/pagemap")?;
    let mut found = Vec::new();
    for line in read_to_string("/proc/self/maps")?.lines() {
        let (place, rest) = line.split_once(' ').ok_or_else(|| bad(line))?;
        // Writable and private, for example `rw-p`.
        if !(rest.as_bytes().get(1) == Some(&b'w') && rest.as_bytes().get(3) == Some(&b'p')) {
            continue;
        }
        let (start, end) = place.split_once('-').ok_or_else(|| bad(line))?;
        let parse = |text| usize::from_str_radix(text, 16).map_err(|_| bad(line));
        for address in (parse(start)?..parse(end)?).step_by(page) {
            let mut entry = [0; 8];
            map.read_exact_at(&mut entry, (address / page * 8) as u64)?;
            let entry = u64::from_le_bytes(entry);
            if entry & PRESENT != 0 && entry & FILE_OR_SHARED == 0 {
                found.push(address..address + page);
            }
        }
    }
    Ok(found)
}

fn page_size() -> io::Result<usize> {
    // AT_PAGESZ in the list the kernel hands every new process.
    let auxv = std::fs::read("/proc/self/auxv")?;
    let word = size_of::<usize>();
    let read = |bytes: &[u8]| bytes.iter().rev().fold(0usize, |n, &b| n << 8 | usize::from(b));
    auxv.chunks_exact(2 * word)
        .find(|pair| read(&pair[..word]) == 6)
        .map(|pair| read(&pair[word..]))
        .ok_or_else(|| io::Error::other("the kernel did not say how big a page is"))
}
