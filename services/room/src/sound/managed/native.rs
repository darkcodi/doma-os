//! PipeWire transmits shared buffers and event descriptors over its native
//! socket. Keep both ends in this process so its death also cuts active
//! streams. There is never a queue of outstanding buffers or descriptors.

use rustix::net::{
    RecvAncillaryBuffer, RecvAncillaryMessage, RecvFlags, ReturnFlags, SendAncillaryBuffer,
    SendAncillaryMessage, SendFlags, recvmsg, sendmsg,
};
use std::io::{self, IoSlice, IoSliceMut};
use std::mem::MaybeUninit;
use std::os::fd::AsFd;
use tokio::io::Interest;
use tokio::net::UnixStream;

const SPACE: usize = rustix::cmsg_space!(ScmRights(32));

pub(super) async fn copy(from: &UnixStream, to: &UnixStream) -> io::Result<()> {
    let mut bytes = vec![0; 16384];
    loop {
        let mut space = [MaybeUninit::uninit(); SPACE];
        let mut control = RecvAncillaryBuffer::new(&mut space);
        let got = from
            .async_io(Interest::READABLE, || {
                Ok(recvmsg(
                    from,
                    &mut [IoSliceMut::new(&mut bytes)],
                    &mut control,
                    RecvFlags::CMSG_CLOEXEC,
                )?)
            })
            .await?;
        if got.bytes == 0
            || got
                .flags
                .intersects(ReturnFlags::CTRUNC | ReturnFlags::TRUNC)
        {
            return Ok(());
        }
        let mut files = Vec::new();
        for message in control.drain() {
            let RecvAncillaryMessage::ScmRights(fds) = message else {
                return Ok(());
            };
            files.extend(fds);
        }
        let mut left = &bytes[..got.bytes];
        while !left.is_empty() {
            let sent = to
                .async_io(Interest::WRITABLE, || {
                    let mut space = [MaybeUninit::uninit(); SPACE];
                    let mut control = SendAncillaryBuffer::new(&mut space);
                    let fds: Vec<_> = files.iter().map(AsFd::as_fd).collect();
                    if !fds.is_empty() && !control.push(SendAncillaryMessage::ScmRights(&fds)) {
                        return Err(io::Error::other("Too many PipeWire descriptors."));
                    }
                    Ok(sendmsg(
                        to,
                        &[IoSlice::new(left)],
                        &mut control,
                        SendFlags::NOSIGNAL,
                    )?)
                })
                .await?;
            if sent == 0 {
                return Ok(());
            }
            // A short write already transferred all the descriptors.
            files.clear();
            left = &left[sent..];
        }
    }
}
