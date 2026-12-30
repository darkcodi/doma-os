//! The SSH agent on `/run/doma-keys/ssh`, for `ssh`, `git` and `ssh-keygen`: `doma_key_programs::agent` in front of [`doma_keys::Core`]. Package 5.

use doma_keys::Core;
use std::io;
use std::os::unix::net::UnixListener;
use std::sync::Arc;

/// Answers on this socket until the service ends. **Nobody has written it yet,** so it hangs up on everybody.
pub fn serve(listener: UnixListener, _core: Arc<dyn Core>) -> io::Result<()> {
    listener.incoming().try_for_each(|stream| stream.map(drop))
}
