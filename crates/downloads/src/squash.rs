//! The files of an AppImage, a squashfs. The program in front of them would unpack them, but nothing of a stranger's file runs
//! before it is in its room.

use crate::Error;
use backhand::kind::Kind;
use backhand::traits::CompressionAction;
use backhand::v4::compressor::Compressor;
use backhand::{BackhandError, FilesystemCompressor, FilesystemReader, InnerNode, SuperBlock};
use doma_archives::place::{Halt, Item, Place, What};
use std::fs::File;
use std::io::{BufReader, Read};
use std::os::unix::ffi::OsStrExt;

/// As much of the past as a decoder may remember, in KB. A block has at most 1 MB.
const MEMORY: u32 = 64 << 10;

/// Unpacks with Rust alone, and never more than a block has room for.
struct Unpack;

impl CompressionAction for Unpack {
    type Error = BackhandError;
    type Compressor = Compressor;
    type FilesystemCompressor = FilesystemCompressor;
    type SuperBlock = SuperBlock;

    fn decompress(
        &self,
        bytes: &[u8],
        out: &mut Vec<u8>,
        compressor: Compressor,
    ) -> Result<(), BackhandError> {
        let mut plain: Box<dyn Read + '_> = match compressor {
            Compressor::Uncompressed => Box::new(bytes),
            Compressor::Gzip => Box::new(flate2::read::ZlibDecoder::new(bytes)),
            Compressor::Xz => Box::new(lzma_rust2::XzReader::new_mem_limit(bytes, false, MEMORY)),
            Compressor::Zstd => Box::new(
                ruzstd::decoding::StreamingDecoder::new(bytes)
                    .map_err(|e| std::io::Error::other(e.to_string()))?,
            ),
            other => return Err(BackhandError::UnsupportedCompression(format!("{other:?}"))),
        };
        let most = out.capacity() as u64;
        out.clear();
        let read = plain.by_ref().take(most).read_to_end(out)? as u64;
        if read == most && plain.read(&mut [0])? > 0 {
            return Err(BackhandError::CorruptedOrInvalidSquashfs);
        }
        Ok(())
    }

    fn compress(
        &self,
        _: &[u8],
        _: FilesystemCompressor,
        _: u32,
    ) -> Result<Vec<u8>, BackhandError> {
        Err(BackhandError::Unreachable)
    }
}

static UNPACK: Unpack = Unpack;

pub fn unpack(file: File, at: u64, place: &mut Place) -> Result<(), Error> {
    let kind = Kind::new_v4(&UNPACK);
    let image = FilesystemReader::from_reader_with_offset_and_kind(BufReader::new(file), at, kind);
    let image = image.map_err(|e| match e {
        BackhandError::UnsupportedCompression(_) => Error::Old,
        _ => Error::Damaged,
    })?;
    let lengths = image.files().map(|node| match &node.inner {
        InnerNode::File(file) => file.file_len() as u64,
        _ => 0,
    });
    let bytes = lengths.fold(0u64, u64::saturating_add);
    place.expect(image.files().count() as u64, bytes)?;
    for node in image.files() {
        let mut item = Item {
            name: node.fullpath.as_os_str().as_bytes().to_vec(),
            mode: Some(node.header.permissions.into()),
            changed: Some(node.header.mtime.into()),
            size: None,
        };
        let put = match &node.inner {
            InnerNode::File(file) => {
                item.size = Some(file.file_len() as u64);
                match image.file(file).reader_checked() {
                    Ok(mut content) => place.put(&item, What::File(&mut content)),
                    Err(_) => Err(Halt::Broken),
                }
            }
            InnerNode::Symlink(to) => {
                place.put(&item, What::Link(to.link.as_os_str().as_bytes().to_vec()))
            }
            InnerNode::Dir(_) => place.put(&item, What::Folder),
            _ => place.put(&item, What::Odd),
        };
        put.map_err(Error::from)?;
    }
    Ok(())
}
