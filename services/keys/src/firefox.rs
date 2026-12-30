//! The socket of the add-on, `/run/doma-keys/firefox/socket`: which logins fit a page, the list, and what somebody has just typed. **The rules
//! are in `doma_keys::firefox`.** Package 3.

use doma_keys::Core;
use std::io;
use std::os::unix::net::UnixListener;
use std::sync::Arc;

/// Answers on this socket until the service ends. **Nobody has written it yet,** so it hangs up on everybody.
pub fn serve(listener: UnixListener, _core: Arc<dyn Core>) -> io::Result<()> {
    listener.incoming().try_for_each(|stream| stream.map(drop))
}
