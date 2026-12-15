//! One line, at exit, about whether Roblox's own storage came up.
//!
//! The engine's `RbxStorage::init [INIT]` line is logged before its own log
//! file opens, so it never reaches disk. Inspecting `rbx-storage.db` from
//! outside is the honest alternative. Adapted from Cordial's `storage.rs`
//! (GPL-3.0-or-later).

use std::path::Path;

#[derive(Debug, PartialEq, Eq)]
pub enum Storage {
    Missing,
    Unreadable(&'static str),
    Present { bytes: u64, pages: u32, rows: u64 },
}

fn scan(data: &[u8]) -> Storage {
    if data.len() < 100 || !data.starts_with(b"SQLite format 3\0") {
        return Storage::Unreadable("not a SQLite database");
    }
    let page_size = match u16::from_be_bytes([data[16], data[17]]) {
        1 => 65536u32,
        n if n >= 512 && n.is_power_of_two() => u32::from(n),
        _ => return Storage::Unreadable("implausible page size"),
    };
    let pages = u32::from_be_bytes([data[28], data[29], data[30], data[31]]);
    let mut rows: u64 = 0;
    for i in 0..pages {
        let header_offset = if i == 0 { 100usize } else { 0 };
        let Some(start) = (i as usize).checked_mul(page_size as usize) else {
            return Storage::Unreadable("page count overflows the file");
        };
        let at = start + header_offset;
        if at + 5 > data.len() {
            break;
        }
        if data[at] == 0x0D {
            rows += u64::from(u16::from_be_bytes([data[at + 3], data[at + 4]]));
        }
    }
    Storage::Present {
        bytes: data.len() as u64,
        pages,
        rows,
    }
}

pub fn inspect(path: &Path) -> Storage {
    match std::fs::read(path) {
        Ok(data) => scan(&data),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Storage::Missing,
        Err(_) => Storage::Unreadable("could not be read"),
    }
}

pub fn report(files_dir: &Path) {
    let path = files_dir.join("appData/rbx-storage.db");
    match inspect(&path) {
        Storage::Present { bytes, pages, rows } => println!(
            "[storage] rbx-storage.db: {bytes} bytes, {pages} pages, {rows} rows across its tables"
        ),
        Storage::Missing => println!("[storage] no rbx-storage.db at {}", path.display()),
        Storage::Unreadable(why) => {
            println!("[storage] rbx-storage.db at {}: {why}", path.display())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn synthetic() -> Vec<u8> {
        let mut d = vec![0u8; 8192];
        d[..16].copy_from_slice(b"SQLite format 3\0");
        d[16..18].copy_from_slice(&4096u16.to_be_bytes());
        d[28..32].copy_from_slice(&2u32.to_be_bytes());
        d[100] = 0x0D;
        d[103..105].copy_from_slice(&3u16.to_be_bytes());
        d[4096] = 0x0A;
        d[4099..4101].copy_from_slice(&9u16.to_be_bytes());
        d
    }

    #[test]
    fn index_leaves_are_not_rows() {
        assert_eq!(
            scan(&synthetic()),
            Storage::Present {
                bytes: 8192,
                pages: 2,
                rows: 3
            }
        );
    }

    #[test]
    fn a_file_that_is_not_a_database_says_so() {
        assert_eq!(
            scan(b"not a database at all, but long enough to have a header\0\0\0"),
            Storage::Unreadable("not a SQLite database")
        );
    }

    #[test]
    fn a_page_count_past_the_end_counts_what_is_there() {
        let mut d = synthetic();
        d[28..32].copy_from_slice(&9u32.to_be_bytes());
        assert_eq!(
            scan(&d),
            Storage::Present {
                bytes: 8192,
                pages: 9,
                rows: 3
            }
        );
    }

    #[test]
    fn a_missing_file_is_missing_not_an_error() {
        assert_eq!(
            inspect(Path::new("/nonexistent/rbx-storage.db")),
            Storage::Missing
        );
    }
}
