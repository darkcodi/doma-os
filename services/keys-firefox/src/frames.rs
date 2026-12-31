//! Firefox writes the length of each message in front of it, as four bytes in the order of this processor. The same goes over the
//! socket of the service.

use std::io::{self, Read, Write};

use doma_keys::firefox::LONGEST;
use zeroize::Zeroizing;

/// The next message, or nothing at the end. [`io::ErrorKind::InvalidData`] is one that is too long, and the next one can follow.
pub fn read(from: &mut impl Read) -> io::Result<Option<Zeroizing<Vec<u8>>>> {
    let mut length = [0; 4];
    match from.read_exact(&mut length) {
        Err(end) if end.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        other => other?,
    }
    let length = u32::from_ne_bytes(length) as usize;
    if length > LONGEST {
        // The next one begins behind it.
        io::copy(&mut from.take(length as u64), &mut io::sink())?;
        let why = format!("a message of {length} bytes");
        return Err(io::Error::new(io::ErrorKind::InvalidData, why));
    }
    // Wiped afterwards: a password can be in it.
    let mut message = Zeroizing::new(vec![0; length]);
    from.read_exact(&mut message)?;
    Ok(Some(message))
}

pub fn write(to: &mut impl Write, message: &[u8]) -> io::Result<()> {
    let mut whole = Zeroizing::new(Vec::with_capacity(message.len() + 4));
    whole.extend((message.len() as u32).to_ne_bytes());
    whole.extend(message);
    to.write_all(&whole)?;
    to.flush()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A page can make one, and other pages wait for theirs.
    #[test]
    fn after_a_message_that_is_too_long_comes_the_next_one() {
        let mut from = Vec::new();
        for message in [&vec![b' '; LONGEST + 1][..], b"{}"] {
            from.extend((message.len() as u32).to_ne_bytes());
            from.extend(message);
        }
        let mut from = &from[..];
        let error = read(&mut from).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
        assert_eq!(read(&mut from).unwrap().unwrap()[..], b"{}"[..]);
        assert!(read(&mut from).unwrap().is_none());
    }
}
