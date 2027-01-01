//! One ordered, encrypted stream. Numbered Noise records protect both control
//! messages and file bytes. The record length is bounded before allocation.

use anyhow::{Result, ensure};
use flate2::{Compression, read::ZlibDecoder, write::ZlibEncoder};
use serde::{Serialize, de::DeserializeOwned};
use snow::TransportState;
use std::io::{self, BufRead, Read, Write};
use std::net::TcpStream;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::os::unix::net::UnixStream;

const PACKET: usize = u16::MAX as usize;
const PAYLOAD: usize = PACKET - 16;
const CONTROL: usize = 64 * 1024 * 1024;

pub(crate) struct Wire {
    pub(crate) socket: TcpStream,
    /// `None` between two processes of the same user on this computer.
    cipher: Option<TransportState>,
    block: Vec<u8>,
    plain: Vec<u8>,
    start: usize,
    end: usize,
    pub(crate) received: u64,
    pub(crate) sent: u64,
}

pub(crate) fn put_frame(socket: &mut impl Write, bytes: &[u8]) -> io::Result<()> {
    let length = u16::try_from(bytes.len()).map_err(io::Error::other)?;
    socket.write_all(&length.to_be_bytes())?;
    socket.write_all(bytes)
}

pub(crate) fn frame(socket: &mut impl Read, buf: &mut [u8]) -> io::Result<usize> {
    let mut header = [0; 2];
    socket.read_exact(&mut header)?;
    let length = u16::from_be_bytes(header) as usize;
    if length == 0 || length > buf.len() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Invalid build message length",
        ));
    }
    socket.read_exact(&mut buf[..length])?;
    Ok(length)
}

impl Wire {
    pub(crate) fn new(socket: TcpStream, cipher: TransportState) -> Self {
        Self::with(socket, Some(cipher))
    }

    /// The same messages over a private Unix socket. Everything that is asked of the socket here works for both kinds.
    pub(crate) fn plain(socket: UnixStream) -> Self {
        Self::with(OwnedFd::from(socket).into(), None)
    }

    fn with(socket: TcpStream, cipher: Option<TransportState>) -> Self {
        Self {
            socket,
            cipher,
            block: vec![0; PACKET + 2],
            plain: vec![0; PACKET],
            start: 0,
            end: 0,
            received: 0,
            sent: 0,
        }
    }

    pub(crate) fn send(&mut self, message: &impl Serialize) -> Result<()> {
        send(self, message)
    }

    pub(crate) fn receive<T: DeserializeOwned>(&mut self) -> Result<T> {
        receive(self)
    }
}

pub(crate) fn send(output: &mut impl Write, message: &impl Serialize) -> Result<()> {
    let mut bytes = Vec::from([0; 4]);
    serde_json::to_writer(&mut bytes, message)?;
    let n = bytes.len() - 4;
    ensure!(n <= CONTROL, "The build description is too large.");
    let mut length = n as u32;
    if n > 4096 {
        let mut encoder = ZlibEncoder::new(Vec::from([0; 4]), Compression::fast());
        encoder.write_all(&bytes[4..])?;
        let compressed = encoder.finish()?;
        if compressed.len() < bytes.len() {
            bytes = compressed;
            length = (bytes.len() - 4) as u32 | (1 << 31);
        }
    }
    bytes[..4].copy_from_slice(&length.to_be_bytes());
    output.write_all(&bytes)?;
    Ok(())
}

pub(crate) fn receive<T: DeserializeOwned>(input: &mut impl Read) -> Result<T> {
    let mut header = [0; 4];
    input.read_exact(&mut header)?;
    let size = u32::from_be_bytes(header);
    let compressed = size & (1 << 31) != 0;
    let size = (size & 0x7fff_ffff) as usize;
    ensure!(size <= CONTROL, "The other computer sent too much data.");
    let mut bytes = vec![0; size];
    input.read_exact(&mut bytes)?;
    if compressed {
        let mut decoded = Vec::new();
        ZlibDecoder::new(bytes.as_slice())
            .take(CONTROL as u64 + 1)
            .read_to_end(&mut decoded)?;
        ensure!(
            decoded.len() <= CONTROL,
            "The build description is too large."
        );
        bytes = decoded;
    }
    Ok(serde_json::from_slice(&bytes)?)
}

impl AsFd for Wire {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.socket.as_fd()
    }
}

impl Read for Wire {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        let available = self.fill_buf()?;
        let n = available.len().min(buf.len());
        buf[..n].copy_from_slice(&available[..n]);
        self.consume(n);
        Ok(n)
    }
}

impl BufRead for Wire {
    fn fill_buf(&mut self) -> io::Result<&[u8]> {
        if self.start == self.end {
            let n = frame(&mut self.socket, &mut self.block)?;
            self.received += (n + 2) as u64;
            self.end = match &mut self.cipher {
                Some(cipher) => cipher
                    .read_message(&self.block[..n], &mut self.plain)
                    .map_err(io::Error::other)?,
                None => {
                    self.plain[..n].copy_from_slice(&self.block[..n]);
                    n
                }
            };
            self.start = 0;
            if self.end == 0 {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "Empty build message",
                ));
            }
        }
        Ok(&self.plain[self.start..self.end])
    }

    fn consume(&mut self, amt: usize) {
        self.start += amt;
    }
}

impl Write for Wire {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let n = buf.len().min(PAYLOAD);
        if n != 0 {
            let written = match &mut self.cipher {
                Some(cipher) => cipher
                    .write_message(&buf[..n], &mut self.block[2..])
                    .map_err(io::Error::other)?,
                None => {
                    self.block[2..n + 2].copy_from_slice(&buf[..n]);
                    n
                }
            };
            self.block[..2].copy_from_slice(&(written as u16).to_be_bytes());
            self.socket.write_all(&self.block[..written + 2])?;
            self.sent += (written + 2) as u64;
        }
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.socket.flush()
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum First<T> {
    Cargo(T),
    Folder,
    /// From the room of an app, see [`crate::channel`]. Only the private socket takes it.
    Room,
}

/// The first frame of a Cargo job is unchanged, including for older launchers.
/// A reserved length switches to the separate Folder protocol before decoding
/// anything as a Cargo request. No task channel or refresh can select this.
pub(crate) fn first<T: DeserializeOwned>(input: &mut impl Read) -> Result<First<T>> {
    let mut bytes = [0; 4];
    input.read_exact(&mut bytes)?;
    match bytes {
        crate::folder::V3 => Ok(First::Folder),
        crate::channel::ROOM => Ok(First::Room),
        _ => receive(&mut bytes.as_slice().chain(input)).map(First::Cargo),
    }
}
