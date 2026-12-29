//! One ordered, encrypted stream. Numbered Noise records protect both control
//! messages and file bytes. The record length is bounded before allocation.

use anyhow::{Result, ensure};
use serde::{Serialize, de::DeserializeOwned};
use snow::TransportState;
use std::io::{self, BufRead, Read, Write};
use std::net::TcpStream;

const PACKET: usize = u16::MAX as usize;
const PAYLOAD: usize = PACKET - 16;
const CONTROL: usize = 64 * 1024 * 1024;

pub(crate) struct Wire {
    pub(crate) socket: TcpStream,
    cipher: TransportState,
    block: Vec<u8>,
    plain: Vec<u8>,
    start: usize,
    end: usize,
    pub(crate) received: u64,
    pub(crate) sent: u64,
}

pub(crate) fn put_frame(socket: &mut TcpStream, bytes: &[u8]) -> io::Result<()> {
    let length = u16::try_from(bytes.len()).map_err(io::Error::other)?;
    socket.write_all(&length.to_be_bytes())?;
    socket.write_all(bytes)
}

pub(crate) fn frame(socket: &mut TcpStream, buf: &mut [u8]) -> io::Result<usize> {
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
        Self {
            socket,
            cipher,
            block: vec![0; PACKET],
            plain: vec![0; PACKET],
            start: 0,
            end: 0,
            received: 0,
            sent: 0,
        }
    }

    pub(crate) fn send(&mut self, message: &impl Serialize) -> Result<()> {
        let mut bytes = Vec::from([0; 4]);
        serde_json::to_writer(&mut bytes, message)?;
        let n = bytes.len() - 4;
        ensure!(n <= CONTROL, "The build description is too large.");
        bytes[..4].copy_from_slice(&(n as u32).to_be_bytes());
        self.write_all(&bytes)?;
        Ok(())
    }

    pub(crate) fn receive<T: DeserializeOwned>(&mut self) -> Result<T> {
        let mut header = [0; 4];
        self.read_exact(&mut header)?;
        let size = u32::from_be_bytes(header) as usize;
        ensure!(size <= CONTROL, "The other computer sent too much data.");
        let mut bytes = vec![0; size];
        self.read_exact(&mut bytes)?;
        Ok(serde_json::from_slice(&bytes)?)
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
            self.end = self
                .cipher
                .read_message(&self.block[..n], &mut self.plain)
                .map_err(io::Error::other)?;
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
            let written = self
                .cipher
                .write_message(&buf[..n], &mut self.block)
                .map_err(io::Error::other)?;
            put_frame(&mut self.socket, &self.block[..written])?;
            self.sent += (written + 2) as u64;
        }
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.socket.flush()
    }
}
