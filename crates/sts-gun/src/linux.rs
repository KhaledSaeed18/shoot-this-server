//! Finds and changes pages through `/proc`.

use crate::Pages;
use std::fs::File;
use std::io;
use std::os::unix::fs::FileExt;

const PRESENT: u64 = 1 << 63;
/// Set for pages that belong to a file or are shared with other processes.
const FILE_OR_SHARED: u64 = 1 << 61;

/// Files that stay open, because a caged process cannot open any.
pub struct Access {
    page: usize,
    maps: File,
    pagemap: File,
    /// Reaches every page whatever its protection, the way a debugger does. A
    /// changed page becomes a private copy; the file on disk is not touched.
    memory: File,
}

impl Access {
    pub fn new() -> io::Result<Self> {
        let access = Access {
            page: page_size()?,
            maps: File::open("/proc/self/maps")?,
            pagemap: File::open("/proc/self/pagemap")?,
            memory: File::options().read(true).write(true).open("/proc/self/mem")?,
        };
        // Some systems forbid this. Then say so now, instead of missing silently.
        access.change(page_size as fn() -> io::Result<usize> as usize, 0)?;
        Ok(access)
    }

    pub fn pages(&self) -> io::Result<Pages> {
        let mut text = Vec::new();
        let mut buffer = [0; 4096];
        loop {
            match self.maps.read_at(&mut buffer, text.len() as u64)? {
                0 => break,
                n => text.extend(&buffer[..n]),
            }
        }
        let mut pages = Pages::default();
        for line in String::from_utf8_lossy(&text).lines() {
            self.collect(line, &mut pages).ok_or_else(|| {
                io::Error::other(format!("cannot understand /proc/self/maps: {line}"))
            })??;
        }
        Ok(pages)
    }

    /// Sorts the pages of one line of `maps`, such as
    /// `7f12a000-7f12c000 rw-p 00000000 00:00 0  [heap]`.
    fn collect(&self, line: &str, pages: &mut Pages) -> Option<io::Result<()>> {
        let mut words = line.split_ascii_whitespace();
        let (start, end) = words.next()?.split_once('-')?;
        let (start, end) =
            (usize::from_str_radix(start, 16).ok()?, usize::from_str_radix(end, 16).ok()?);
        let &[read, write, _, private] = words.next()?.as_bytes() else { return None };
        // The kernel's own pages have names such as [vdso] and [vvar].
        let kernel = words.nth(3).is_some_and(|name| name.starts_with("[v"));
        if read != b'r' || private != b'p' || kernel {
            return Some(Ok(()));
        }
        for address in (start..end).step_by(self.page) {
            let mut entry = [0; 8];
            let at = (address / self.page * 8) as u64;
            if let Err(e) = self.pagemap.read_exact_at(&mut entry, at) {
                return Some(Err(e));
            }
            let entry = u64::from_le_bytes(entry);
            let range = address..address + self.page;
            if entry & PRESENT == 0 {
                continue;
            } else if write != b'w' {
                pages.program.push(range);
            } else if entry & FILE_OR_SHARED == 0 {
                pages.data.push(range);
            }
        }
        Some(Ok(()))
    }

    pub fn flip_program(&self, address: usize, mask: u8) {
        // It worked in `new`. If it fails now, the page is gone and there is
        // nothing left to hit.
        let _ = self.change(address, mask);
    }

    fn change(&self, address: usize, mask: u8) -> io::Result<()> {
        let mut byte = [0];
        self.memory.read_exact_at(&mut byte, address as u64)?;
        self.memory.write_all_at(&[byte[0] ^ mask], address as u64)
    }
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
