//! The files that the kernel of the machine starts with: an archive in the format `newc` of cpio, which the kernel unpacks itself.

use std::io;
use std::path::Path;

/// Collects files and gives the finished archive. Folders come along by themselves.
#[derive(Debug, Default)]
pub struct Parcel {
    bytes: Vec<u8>,
    folders: Vec<String>,
    count: u32,
}

const FOLDER: u32 = 0o040_755;
const PROGRAM: u32 = 0o100_755;
const NULL: u32 = 0o020_666;

impl Parcel {
    /// A file with these contents. `path` has no `/` in front.
    pub fn add(&mut self, path: &str, contents: &[u8]) {
        let path = self.around(path);
        self.entry(path, PROGRAM, contents, (0, 0));
    }

    /// `/dev/null`. A program in Rust ends at once if nothing is open and this isn't there, and the kernel starts the first one like
    /// that when it has no console.
    pub fn add_null(&mut self) {
        let path = self.around("dev/null");
        self.entry(path, NULL, &[], (1, 3));
    }

    /// Adds the folders around a file, and says what its name is in here.
    fn around<'a>(&mut self, path: &'a str) -> &'a str {
        let path = path.trim_start_matches('/');
        for (at, _) in path.match_indices('/') {
            let folder = &path[..at];
            if !self.folders.iter().any(|there| there == folder) {
                self.folders.push(folder.to_owned());
                self.entry(folder, FOLDER, &[], (0, 0));
            }
        }
        path
    }

    pub fn add_file(&mut self, path: &str, from: &Path) -> io::Result<()> {
        self.add(path, &std::fs::read(from)?);
        Ok(())
    }

    pub fn finish(mut self) -> Vec<u8> {
        self.entry("TRAILER!!!", 0, &[], (0, 0));
        self.bytes
    }

    fn entry(&mut self, name: &str, mode: u32, contents: &[u8], device: (u32, u32)) {
        self.count += 1;
        let links = 1;
        let fields = [
            self.count,
            mode,
            0,
            0,
            links,
            0,
            contents.len() as u32,
            0,
            0,
            device.0,
            device.1,
            name.len() as u32 + 1,
            0,
        ];
        self.bytes.extend_from_slice(b"070701");
        for field in fields {
            self.bytes
                .extend_from_slice(format!("{field:08X}").as_bytes());
        }
        self.bytes.extend_from_slice(name.as_bytes());
        self.bytes.push(0);
        self.fill();
        self.bytes.extend_from_slice(contents);
        self.fill();
    }

    /// Everything begins at a multiple of four.
    fn fill(&mut self) {
        while !self.bytes.len().is_multiple_of(4) {
            self.bytes.push(0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Reads names, sizes and contents back.
    fn read(bytes: &[u8]) -> Vec<(String, u32, Vec<u8>)> {
        let mut found = Vec::new();
        let mut at = 0;
        loop {
            assert_eq!(&bytes[at..at + 6], b"070701");
            let field = |number: usize| {
                let start = at + 6 + number * 8;
                let text = std::str::from_utf8(&bytes[start..start + 8]).unwrap();
                u32::from_str_radix(text, 16).unwrap()
            };
            let (mode, size, length) = (field(1), field(6) as usize, field(11) as usize);
            let name = &bytes[at + 110..at + 110 + length - 1];
            let start = (at + 110 + length).next_multiple_of(4);
            let name = String::from_utf8(name.to_vec()).unwrap();
            if name == "TRAILER!!!" {
                return found;
            }
            found.push((name, mode, bytes[start..start + size].to_vec()));
            at = (start + size).next_multiple_of(4);
        }
    }

    #[test]
    fn files_come_with_their_folders_once() {
        let mut parcel = Parcel::default();
        parcel.add("/init", b"program");
        parcel.add("nix/store/a/lib", b"12345");
        parcel.add("nix/store/b", b"");
        let read = read(&parcel.finish());
        let names: Vec<&str> = read.iter().map(|(name, ..)| name.as_str()).collect();
        assert_eq!(
            names,
            [
                "init",
                "nix",
                "nix/store",
                "nix/store/a",
                "nix/store/a/lib",
                "nix/store/b"
            ]
        );
        assert_eq!(read[0].1, PROGRAM);
        assert_eq!(read[1].1, FOLDER);
        assert_eq!(read[4].2, b"12345");
    }
}
