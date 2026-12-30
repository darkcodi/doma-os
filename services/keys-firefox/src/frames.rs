//! Firefox writes the length of each message in front of it, as four bytes in the order of this processor. The same goes over the
//! socket of the service.

use std::io::{self, Read, Write};

/// Firefox itself ends a messenger that sends it more than this.
pub const LONGEST: usize = 1024 * 1024;

/// The next message, or nothing at the end.
pub fn read(from: &mut impl Read) -> io::Result<Option<Vec<u8>>> {
    let mut length = [0; 4];
    match from.read_exact(&mut length) {
        Err(end) if end.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        other => other?,
    }
    let length = u32::from_ne_bytes(length) as usize;
    if length > LONGEST {
        let why = format!("a message of {length} bytes");
        return Err(io::Error::new(io::ErrorKind::InvalidData, why));
    }
    let mut message = vec![0; length];
    from.read_exact(&mut message)?;
    Ok(Some(message))
}

pub fn write(to: &mut impl Write, message: &[u8]) -> io::Result<()> {
    let mut whole = Vec::with_capacity(message.len() + 4);
    whole.extend((message.len() as u32).to_ne_bytes());
    whole.extend(message);
    to.write_all(&whole)?;
    to.flush()
}
