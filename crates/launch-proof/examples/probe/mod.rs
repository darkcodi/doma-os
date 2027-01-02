//! Both the first instructions in Electron and a tool it starts ask on
//! this socket. The peer uses a fresh kernel pidfd for every datagram.
pub const SERVICE: i32 = 196;
pub const PACKAGE: i32 = 197;

pub fn send(op: u8) -> u8 {
    let mut answer = 0u8;
    // SAFETY: both buffers hold exactly one byte.
    unsafe {
        if libc::write(SERVICE, (&raw const op).cast(), 1) != 1
            || libc::read(SERVICE, (&raw mut answer).cast(), 1) != 1
        {
            libc::_exit(111);
        }
    }
    answer
}
