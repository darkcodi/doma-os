//! What a person does with Bluetooth in the tray and in Control Panel, as a command. It asks the same adapter as they do.

use doma_platform::bluetooth::{BlueZ, Bluetooth};
use std::ffi::OsString;
use std::io;

/// Prints what the radio is then, such as `Off`.
pub fn command(words: &[OsString]) -> io::Result<()> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    runtime.block_on(work(words)).map_err(io::Error::other)
}

async fn work(words: &[OsString]) -> Result<(), String> {
    let bus = zbus::Connection::system().await;
    let bluetooth = BlueZ::start(&bus.map_err(|error| error.to_string())?).await;
    let words: Vec<_> = words.iter().map(|word| word.to_string_lossy()).collect();
    let done = match words.iter().map(|word| &**word).collect::<Vec<_>>()[..] {
        ["state"] => Ok(()),
        ["on"] => bluetooth.set_on(true).await,
        ["off"] => bluetooth.set_on(false).await,
        _ => return Err(format!("Nobody knows what {words:?} means.")),
    };
    done.map_err(|error| error.to_string())?;
    println!("{:?}", bluetooth.state().borrow().radio);
    Ok(())
}
