//! A tar, packed or not, and single files that are packed.

use crate::Error;
use crate::place::{Halt, Item, Place, What};
use flate2::bufread::MultiGzDecoder;
use ruzstd::decoding::errors::{FrameDecoderError, ReadFrameHeaderError};
use ruzstd::decoding::{FrameDecoder, StreamingDecoder};
use std::cell::{Cell, RefCell};
use std::io::{self, BufRead, Read};
use std::rc::Rc;
use tar::EntryType;

/// Room for the names and other notes in front of a file. No real one needs more.
const NOTES: u64 = 1 << 20;
/// Zeros after the end of a tar, and the checksum of what it was packed with.
const END: u64 = 16 << 20;
/// As much of the past as a decoder may remember, in KB. `xz -9` needs 64 MB, and `zstd --long` 128.
const MEMORY: u32 = 1 << 20;

/// What a file or a tar was packed with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Packing {
    Not,
    Gzip,
    Xz,
    Zstd,
    Bzip2,
}

impl Packing {
    pub fn of(head: &[u8]) -> Option<Packing> {
        let begins = |sign: &[u8]| head.starts_with(sign);
        Some(match () {
            _ if begins(b"\x1f\x8b") => Packing::Gzip,
            _ if begins(b"\xfd7zXZ\0") => Packing::Xz,
            _ if begins(b"\x28\xb5\x2f\xfd") => Packing::Zstd,
            _ if begins(b"BZh") => Packing::Bzip2,
            _ if is_tar(head) => Packing::Not,
            _ => return None,
        })
    }
}

/// Whether this is the first block of a tar: its checksum says so.
fn is_tar(head: &[u8]) -> bool {
    let Some(block) = head.get(..512) else {
        return false;
    };
    // An empty one is nothing but zeros.
    if block.iter().all(|byte| *byte == 0) {
        return true;
    }
    let digits = block[148..156]
        .iter()
        .filter(|byte| (b'0'..=b'7').contains(*byte));
    let says = digits.fold(0u32, |sum, digit| {
        (sum << 3).wrapping_add(u32::from(digit - b'0'))
    });
    let sum = block.iter().enumerate().map(|(at, byte)| match at {
        148..156 => u32::from(b' '),
        _ => u32::from(*byte),
    });
    says == sum.sum::<u32>()
}

/// Counts what is read of the archive itself.
struct Counted<R> {
    inner: R,
    read: Rc<Cell<u64>>,
}

impl<R: BufRead> Read for Counted<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let read = self.inner.read(buf)?;
        self.read.set(self.read.get() + read as u64);
        Ok(read)
    }
}

impl<R: BufRead> BufRead for Counted<R> {
    fn fill_buf(&mut self) -> io::Result<&[u8]> {
        self.inner.fill_buf()
    }
    fn consume(&mut self, amount: usize) {
        self.read.set(self.read.get() + amount as u64);
        self.inner.consume(amount);
    }
}

/// Zstandard files can have several parts, and some that hold nothing for us.
struct Frames<R: Read> {
    source: Rc<RefCell<R>>,
    now: Option<StreamingDecoder<Shared<R>, FrameDecoder>>,
}

struct Shared<R>(Rc<RefCell<R>>);

impl<R: Read> Read for Shared<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.0.borrow_mut().read(buf)
    }
}

impl<R: BufRead> Frames<R> {
    /// Goes on to the next part that has something in it. `false` at the end.
    fn next(&mut self) -> io::Result<bool> {
        loop {
            if self.source.borrow_mut().fill_buf()?.is_empty() {
                return Ok(false);
            }
            let source = Shared(self.source.clone());
            let window = u64::from(MEMORY) << 10;
            match StreamingDecoder::new_with_max_window_size(source, window) {
                Ok(decoder) => {
                    self.now = Some(decoder);
                    return Ok(true);
                }
                Err(FrameDecoderError::ReadFrameHeaderError(ReadFrameHeaderError::SkipFrame {
                    length,
                    ..
                })) => {
                    let source = Shared(self.source.clone());
                    io::copy(&mut source.take(u64::from(length)), &mut io::sink())?;
                }
                Err(e) => return Err(io::Error::other(e.to_string())),
            }
        }
    }
}

impl<R: BufRead> Read for Frames<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        loop {
            if let Some(decoder) = &mut self.now {
                let read = decoder.read(buf)?;
                if read > 0 || buf.is_empty() {
                    return Ok(read);
                }
                let (says, is) = (
                    decoder.decoder.get_checksum_from_data(),
                    decoder.decoder.get_calculated_checksum(),
                );
                if says.is_some() && says != is {
                    return Err(io::Error::other("the checksum is wrong"));
                }
                self.now = None;
            }
            if !self.next()? {
                return Ok(0);
            }
        }
    }
}

/// Stops a tar that tries to fill the memory: names are read whole, and it can say that one is as long as it likes.
struct Metered<R> {
    inner: R,
    may: Rc<Cell<u64>>,
}

impl<R: Read> Read for Metered<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let may = self.may.get();
        if may == 0 && !buf.is_empty() {
            return Err(io::Error::other("its headers are longer than any real one"));
        }
        let most = usize::try_from(may).map_or(buf.len(), |may| may.min(buf.len()));
        let read = self.inner.read(&mut buf[..most])?;
        self.may.set(may - read as u64);
        Ok(read)
    }
}

/// What is in it, without its packing.
pub fn plain(input: impl BufRead + 'static, packing: Packing) -> Box<dyn Read> {
    match packing {
        Packing::Not => Box::new(input),
        Packing::Gzip => Box::new(MultiGzDecoder::new(input)),
        Packing::Xz => Box::new(lzma_rust2::XzReader::new_mem_limit(input, true, MEMORY)),
        Packing::Zstd => Box::new(Frames {
            source: Rc::new(RefCell::new(input)),
            now: None,
        }),
        Packing::Bzip2 => Box::new(bzip2::bufread::MultiBzDecoder::new(input)),
    }
}

pub fn unpack(
    input: impl BufRead + 'static,
    size: u64,
    packing: Packing,
    stem: &str,
    place: &mut Place,
) -> Result<(), Error> {
    let read = Rc::new(Cell::new(0));
    let input = Counted {
        inner: input,
        read: read.clone(),
    };
    let mut plain = plain(input, packing);
    // A look at what is inside. Names of downloads often don't say.
    let mut head = Vec::new();
    let looked = plain.by_ref().take(512).read_to_end(&mut head);
    if looked.is_err() && head.is_empty() {
        return Err(Error::Damaged);
    }
    place.progress.bytes = size;
    let is_tar = packing == Packing::Not || is_tar(&head);
    let mut plain = io::Cursor::new(head).chain(plain);
    let result = if is_tar {
        entries(&mut plain, &read, place)
    } else {
        let item = Item {
            name: stem.replace('/', "_").into_bytes(),
            ..Item::default()
        };
        place.put(&item, What::File(&mut plain))
    };
    match result {
        Ok(()) => Ok(()),
        Err(Halt::Over(e)) => Err(e),
        // The rest can't be found without what is broken here. What came before was whole.
        Err(Halt::Broken) if place.report.files > 0 => {
            place.report.damaged = true;
            Ok(())
        }
        Err(Halt::Broken) => Err(Error::Damaged),
    }
}

fn entries(plain: &mut dyn Read, read: &Cell<u64>, place: &mut Place) -> Result<(), Halt> {
    let may = Rc::new(Cell::new(NOTES));
    let mut archive = tar::Archive::new(Metered {
        inner: plain,
        may: may.clone(),
    });
    let mut entries = archive.entries().map_err(|_| Halt::Broken)?;
    loop {
        may.set(NOTES);
        let Some(entry) = entries.next() else { break };
        let mut entry = entry.map_err(|_| Halt::Broken)?;
        let header = entry.header();
        let kind = header.entry_type();
        let mut item = Item {
            name: entry.path_bytes().into_owned(),
            mode: header.mode().ok(),
            changed: header.mtime().ok().and_then(|time| time.try_into().ok()),
            size: Some(entry.size()),
        };
        let link = entry.link_name_bytes().map(|link| link.into_owned());
        may.set(entry.size().saturating_add(NOTES));
        // The bytes of a tar say how far it is, and not those of its files.
        place.progress.bytes_done = read.get().min(place.progress.bytes);
        let what = match kind {
            // Very old ones have no kind for folders.
            EntryType::Regular if item.name.ends_with(b"/") => What::Folder,
            EntryType::Regular | EntryType::Continuous | EntryType::GNUSparse => {
                let done = place.progress.bytes_done;
                let result = place.put(&item, What::File(&mut entry));
                place.progress.bytes_done = done;
                result?;
                continue;
            }
            EntryType::Directory => What::Folder,
            EntryType::Symlink => What::Link(link.unwrap_or_default()),
            EntryType::Link => What::Twin(link.unwrap_or_default()),
            EntryType::Char | EntryType::Block | EntryType::Fifo => What::Odd,
            // Notes about the archive itself.
            _ => continue,
        };
        item.size = None;
        place.put(&item, what)?;
    }
    // To the very end, because that is where the checksum of a packed one is.
    may.set(END);
    let mut rest = archive.into_inner();
    match io::copy(&mut rest, &mut io::sink()) {
        Err(_) if may.get() > 0 => Err(Halt::Broken),
        _ => Ok(()),
    }
}
