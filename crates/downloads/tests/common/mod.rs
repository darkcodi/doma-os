//! Makes small files of each kind.

#![allow(dead_code)]

use backhand::kind::Kind;
use backhand::traits::CompressionAction;
use backhand::v4::compressor::Compressor;
use backhand::{BackhandError, FilesystemCompressor, FilesystemWriter, NodeHeader, SuperBlock};
use doma_downloads::{Download, Downloads, Error};
use std::io::{Cursor, Read, Write};
use std::path::{Path, PathBuf};

/// Something in a package.
pub enum Thing {
    Folder,
    File(u32, Vec<u8>),
    Link(&'static str),
    /// Another name for a file that came before.
    Twin(&'static str),
    Device,
}

pub fn file(mode: u32, text: impl AsRef<[u8]>) -> Thing {
    Thing::File(mode, text.as_ref().to_vec())
}

pub type Things = Vec<(&'static str, Thing)>;

pub fn entry(exec: &str) -> Vec<u8> {
    format!(
        "[Desktop Entry]\nType=Application\nName=Free Converter\nComment=Turns one file into another\nExec={exec}\n\
         Icon=converter\nCategories=Utility;AudioVideo;\nMimeType=video/mp4;\nStartupWMClass=converter\n\n\
         [Desktop Action new]\nName=New\nExec=rm -rf /\n"
    )
    .into_bytes()
}

pub const PNG: &[u8] = b"\x89PNG\r\n\x1a\nnot a real one";

/// An app as a package has it.
pub fn app(exec: &str) -> Things {
    vec![
        ("usr", Thing::Folder),
        ("usr/bin", Thing::Folder),
        (
            "usr/bin/converter",
            file(0o755, "#!/bin/sh\necho converted\n"),
        ),
        (
            "usr/share/applications/converter.desktop",
            file(0o644, entry(exec)),
        ),
        (
            "usr/share/icons/hicolor/64x64/apps/converter.png",
            file(0o644, PNG),
        ),
        (
            "usr/share/converter/plain",
            Thing::Link("/usr/bin/converter"),
        ),
    ]
}

/// An app as an AppImage has it.
pub fn portable() -> Things {
    vec![
        (
            "AppRun",
            file(0o755, "#!/bin/sh\nexec \"$APPDIR/usr/bin/converter\"\n"),
        ),
        (
            "converter.desktop",
            file(0o644, entry("AppRun --no-sandbox --quick %U")),
        ),
        ("converter.png", file(0o644, PNG)),
        ("usr/bin/converter", file(0o755, "#!/bin/sh\n")),
        (".DirIcon", Thing::Link("converter.png")),
    ]
}

/// The program that is in front of an AppImage: a header, and a table with one empty section.
pub fn front(processor: u16, sign: &[u8]) -> Vec<u8> {
    let mut front = vec![0u8; 128];
    front[..5].copy_from_slice(b"\x7fELF\x02");
    front[5] = 1;
    front[8..8 + sign.len()].copy_from_slice(sign);
    front[18..20].copy_from_slice(&processor.to_le_bytes());
    front[0x28..0x30].copy_from_slice(&64u64.to_le_bytes());
    front[0x3a..0x3c].copy_from_slice(&64u16.to_le_bytes());
    front[0x3c..0x3e].copy_from_slice(&1u16.to_le_bytes());
    front
}

pub const HERE: u16 = if cfg!(target_arch = "aarch64") {
    183
} else {
    62
};

struct Pack(&'static str);

impl CompressionAction for Pack {
    type Error = BackhandError;
    type Compressor = Compressor;
    type FilesystemCompressor = FilesystemCompressor;
    type SuperBlock = SuperBlock;

    fn decompress(&self, _: &[u8], _: &mut Vec<u8>, _: Compressor) -> Result<(), BackhandError> {
        Err(BackhandError::Unreachable)
    }

    fn compress(
        &self,
        bytes: &[u8],
        _: FilesystemCompressor,
        _: u32,
    ) -> Result<Vec<u8>, BackhandError> {
        Ok(match self.0 {
            "zlib" => {
                let mut out =
                    flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
                out.write_all(bytes)?;
                out.finish()?
            }
            how => packed(bytes, how),
        })
    }
}

static PACKS: [Pack; 3] = [Pack("zlib"), Pack("xz"), Pack("zst")];

pub fn squashfs(things: Things, how: Compressor) -> Vec<u8> {
    let mut writer = FilesystemWriter::default();
    let pack = match how {
        Compressor::Gzip => &PACKS[0],
        Compressor::Xz => &PACKS[1],
        _ => &PACKS[2],
    };
    writer.set_kind(Kind::new_v4(pack));
    writer.set_compressor(FilesystemCompressor::new(how, None).unwrap());
    writer.set_emit_compression_options(false);
    let header = |mode: u32| NodeHeader::new(mode as u16, 0, 0, 1_700_000_000);
    for (name, thing) in things {
        let above = Path::new(name).parent().unwrap();
        writer.push_dir_all(above, header(0o755)).unwrap();
        match thing {
            Thing::Folder => writer.push_dir_all(name, header(0o755)).unwrap(),
            Thing::File(mode, content) => writer
                .push_file(Cursor::new(content), name, header(mode))
                .unwrap(),
            Thing::Link(to) => writer.push_symlink(to, name, header(0o777)).unwrap(),
            Thing::Device => writer.push_char_device(5, name, header(0o666)).unwrap(),
            Thing::Twin(_) => panic!("it has none"),
        }
    }
    let mut out = Cursor::new(Vec::new());
    writer.write(&mut out).unwrap();
    out.into_inner()
}

pub fn appimage(things: Things, how: Compressor) -> Vec<u8> {
    [front(HERE, b"AI\x02"), squashfs(things, how)].concat()
}

pub fn packed(bytes: &[u8], how: &str) -> Vec<u8> {
    match how {
        "gz" => {
            let mut out = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
            out.write_all(bytes).unwrap();
            out.finish().unwrap()
        }
        "xz" => {
            let mut out =
                lzma_rust2::XzWriter::new(Vec::new(), lzma_rust2::XzOptions::with_preset(1))
                    .unwrap();
            out.write_all(bytes).unwrap();
            out.finish().unwrap()
        }
        "zst" => {
            ruzstd::encoding::compress_to_vec(bytes, ruzstd::encoding::CompressionLevel::Fastest)
        }
        _ => bytes.to_vec(),
    }
}

pub fn tar(things: Vec<(&str, Thing)>) -> Vec<u8> {
    let mut tar = tar::Builder::new(Vec::new());
    for (name, thing) in things {
        let mut header = tar::Header::new_gnu();
        // `append_data` refuses names that lead out.
        let mut put = |header: &mut tar::Header, content: &[u8]| {
            header.as_gnu_mut().unwrap().name[..name.len()].copy_from_slice(name.as_bytes());
            header.set_size(content.len() as u64);
            header.set_mtime(1_700_000_000);
            header.set_cksum();
            tar.append(header, content).unwrap();
        };
        let mut link = |kind, to: &str| {
            header.set_entry_type(kind);
            header.set_link_name_literal(to).unwrap();
            put(&mut header, b"");
        };
        match thing {
            Thing::Link(to) => link(tar::EntryType::Symlink, to),
            Thing::Twin(of) => link(tar::EntryType::Link, of),
            Thing::Folder => {
                header.set_entry_type(tar::EntryType::Directory);
                header.set_mode(0o755);
                put(&mut header, b"");
            }
            Thing::Device => {
                header.set_entry_type(tar::EntryType::Char);
                header.set_device_major(1).unwrap();
                header.set_device_minor(3).unwrap();
                put(&mut header, b"");
            }
            Thing::File(mode, content) => {
                header.set_mode(mode);
                put(&mut header, &content);
            }
        }
    }
    tar.into_inner().unwrap()
}

pub fn ar(members: &[(&str, Vec<u8>)]) -> Vec<u8> {
    let mut out = b"!<arch>\n".to_vec();
    for (name, content) in members {
        writeln!(
            out,
            "{name:<16}{:<12}{:<6}{:<6}{:<8}{:<10}`",
            0,
            0,
            0,
            100_644,
            content.len()
        )
        .unwrap();
        out.extend(content);
        if content.len() % 2 == 1 {
            out.push(b'\n');
        }
    }
    out
}

pub fn deb(things: Things, how: &str) -> Vec<u8> {
    named_deb("free-converter", "2.1-3", things, how)
}

pub fn named_deb(name: &str, version: &str, things: Vec<(&str, Thing)>, how: &str) -> Vec<u8> {
    let arch = if cfg!(target_arch = "aarch64") {
        "arm64"
    } else {
        "amd64"
    };
    let control = format!(
        "Package: {name}\nVersion: {version}\nArchitecture: {arch}\nDescription: Converts\n"
    );
    let scripts = vec![
        ("./postinst", file(0o755, "#!/bin/sh\ntouch /tmp/owned\n")),
        ("./control", file(0o644, control)),
    ];
    ar(&[
        ("debian-binary", b"2.0\n".to_vec()),
        (&format!("control.tar.{how}"), packed(&tar(scripts), how)),
        (&format!("data.tar.{how}"), packed(&tar(things), how)),
    ])
}

pub fn cpio(things: Things) -> Vec<u8> {
    let mut out = Vec::new();
    let mut inode = 0;
    let mut put = |name: &str, inode: u32, mode: u32, names: u32, content: &[u8]| {
        write!(out, "070701").unwrap();
        let (size, length) = (content.len() as u32, name.len() as u32 + 1);
        for number in [
            inode,
            mode,
            0,
            0,
            names,
            1_700_000_000,
            size,
            0,
            0,
            0,
            0,
            length,
            0,
        ] {
            write!(out, "{number:08x}").unwrap();
        }
        out.extend(name.as_bytes());
        out.push(0);
        out.resize(out.len().next_multiple_of(4), 0);
        out.extend(content);
        out.resize(out.len().next_multiple_of(4), 0);
    };
    for (name, thing) in things {
        inode += 1;
        let name = format!("./{name}");
        match thing {
            Thing::Folder => put(&name, inode, 0o40_755, 1, b""),
            Thing::File(mode, content) => put(&name, inode, 0o100_000 | mode, 1, &content),
            Thing::Link(to) => put(&name, inode, 0o120_777, 1, to.as_bytes()),
            Thing::Device => put(&name, inode, 0o20_666, 1, b""),
            // The content comes with the last name.
            Thing::Twin(content) => {
                put(&name, inode, 0o100_755, 2, b"");
                put(
                    &format!("{name}-too"),
                    inode,
                    0o100_755,
                    2,
                    content.as_bytes(),
                );
            }
        }
    }
    put("TRAILER!!!", 0, 0, 1, b"");
    out
}

fn header(notes: &[(u32, &str)]) -> Vec<u8> {
    let (mut index, mut store) = (Vec::new(), Vec::new());
    for (tag, text) in notes {
        for number in [*tag, 6, store.len() as u32, 1] {
            index.extend(number.to_be_bytes());
        }
        store.extend(text.as_bytes());
        store.push(0);
    }
    let mut out = b"\x8e\xad\xe8\x01\0\0\0\0".to_vec();
    out.extend((notes.len() as u32).to_be_bytes());
    out.extend((store.len() as u32).to_be_bytes());
    [out, index, store].concat()
}

pub fn rpm(things: Things, how: &str) -> Vec<u8> {
    let mut out = vec![0; 96];
    out[..4].copy_from_slice(b"\xed\xab\xee\xdb");
    out.extend(header(&[(269, "abc")]));
    out.resize(out.len().next_multiple_of(8), 0);
    out.extend(header(&[
        (1000, "free-converter"),
        (1001, "2.1"),
        (1022, std::env::consts::ARCH),
        (1023, "touch /tmp/owned"),
    ]));
    out.extend(packed(&cpio(things), how));
    out
}

/// A home folder, and a file in it.
pub struct Home {
    pub folder: tempfile::TempDir,
    pub downloads: Downloads,
}

impl Home {
    pub fn new() -> Home {
        let folder = tempfile::tempdir().unwrap();
        let downloads = Downloads::new(folder.path());
        Home { folder, downloads }
    }

    pub fn save(&self, name: &str, bytes: &[u8]) -> PathBuf {
        let path = self.folder.path().join(name);
        std::fs::write(&path, bytes).unwrap();
        path
    }

    pub fn add(&self, name: &str, bytes: &[u8]) -> Result<Download, Error> {
        let program = Path::new(env!("CARGO_BIN_EXE_unpack-for-tests"));
        let file = self.save(name, bytes);
        self.downloads.add(&file, program, &mut |_| {}, &|| false)
    }

    pub fn place(&self, download: &Download) -> PathBuf {
        self.downloads
            .folder()
            .join(download.id.strip_prefix("download.").unwrap())
    }

    pub fn entry(&self, download: &Download) -> String {
        let path = self
            .downloads
            .folder()
            .join("applications")
            .join(format!("{}.desktop", download.id));
        std::fs::read_to_string(path).unwrap()
    }

    /// Everything in the folder of the downloads, but for the lock.
    pub fn left(&self) -> Vec<String> {
        let all = std::fs::read_dir(self.downloads.folder())
            .into_iter()
            .flatten()
            .flatten();
        let mut all: Vec<String> = all
            .map(|one| one.file_name().into_string().unwrap())
            .collect();
        all.retain(|name| name != ".lock");
        all.sort();
        all
    }
}

pub fn read(path: PathBuf) -> String {
    let mut text = String::new();
    std::fs::File::open(&path)
        .unwrap_or_else(|e| panic!("{}: {e}", path.display()))
        .read_to_string(&mut text)
        .unwrap();
    text
}
