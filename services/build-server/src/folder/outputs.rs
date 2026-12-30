//! The sender reads only files named by the validated plan. The receiver
//! never unpacks an archive, follows a path or keeps a partial result.

use super::*;
use sha2::{Digest, Sha256};
use std::os::fd::AsRawFd;

const MAX_METADATA: u64 = 8 * 1024 * 1024;
const MAX_RESULT: u64 = 16 * 1024 * 1024 * 1024;

#[derive(Default)]
struct Stream {
    size: u64,
    hash: Sha256,
}

impl Stream {
    fn append(&mut self, input: &mut impl Read, out: &mut impl Write, size: u64) -> Result<()> {
        ensure!(
            size > 0
                && (self.size != 0 || size <= MAX_METADATA)
                && size <= MAX_RESULT.saturating_sub(self.size + 8),
            "A program or its description is missing or too large."
        );
        self.size += 8 + size;
        out.write_all(&size.to_be_bytes())?;
        self.hash.update(size.to_be_bytes());
        let mut file = input.take(size);
        let mut buffer = [0; 60 * 1024];
        while file.limit() > 0 {
            let count = file.read(&mut buffer)?;
            ensure!(
                count > 0,
                "The program transfer was interrupted. Try again."
            );
            out.write_all(&buffer[..count])?;
            self.hash.update(&buffer[..count]);
        }
        Ok(())
    }
}

pub(super) fn write(wire: &mut impl Write, plan: &Plan, output: &Path) -> Result<(u64, String)> {
    let root = File::open(output)?;
    let mut stream = Stream::default();
    let mut append = |name: &str| -> Result<()> {
        let mut input = files::open(&root, Path::new(name))?;
        let size = input.metadata()?.len();
        stream.append(&mut input, wire, size)
    };
    append("paths.json")?;
    for path in &plan.outputs {
        let (hash, _) = path
            .trim_start_matches("/nix/store/")
            .split_once('-')
            .unwrap();
        append(&format!("{hash}.nar"))?;
    }
    Ok((stream.size, hex::encode(stream.hash.finalize())))
}

pub(super) fn read(wire: &mut impl Read, plan: &Plan, cache: &Path) -> Result<(File, String)> {
    let mut out = tempfile::tempfile_in(cache)?;
    let mut stream = Stream::default();
    for _ in 0..=plan.outputs.len() {
        let mut size = [0; 8];
        wire.read_exact(&mut size)?;
        stream.append(wire, &mut out, u64::from_be_bytes(size))?;
    }
    let file = File::open(format!("/proc/self/fd/{}", out.as_raw_fd()))?;
    Ok((file, hex::encode(stream.hash.finalize())))
}
