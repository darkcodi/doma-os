//! What a person does with Tailscale in the windows of Doma, as a command. It asks the same adapter as they do.

use doma_platform::tailscale::{Tailscale, TailscaleState, Tailscaled};
use serde_json::{Value, json};
use std::ffi::OsString;
use std::io;
use std::path::Path;
use std::time::Duration;
use tokio::sync::watch;

/// The state after something was done, in one line. What `sign-in` prints first is the address of the page.
pub fn command(words: &[OsString]) -> io::Result<()> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    runtime.block_on(work(words)).map_err(io::Error::other)
}

async fn work(words: &[OsString]) -> Result<(), String> {
    let bus = zbus::Connection::system().await;
    let bus = bus.map_err(|error| error.to_string())?;
    let tailscale = Tailscaled::start(&bus).await;
    let words: Vec<_> = words.iter().map(|word| word.to_string_lossy()).collect();
    let words: Vec<&str> = words.iter().map(|word| &**word).collect();
    let id = |name: &str| {
        let state = tailscale.state();
        let state = state.borrow();
        let found = state.devices.iter().find(|device| device.name == name);
        found.map_or_else(|| name.to_owned(), |device| device.id.clone())
    };
    let done = match words[..] {
        ["state"] => Ok(()),
        ["sign-in", server] => match tailscale.sign_in(Some(server)).await {
            Ok(page) => {
                println!("{}", page.unwrap_or_default());
                return Ok(());
            }
            Err(error) => Err(error),
        },
        ["sign-out"] => tailscale.sign_out().await,
        ["connect"] => tailscale.set_connected(true).await,
        ["disconnect"] => tailscale.set_connected(false).await,
        ["exit", "none"] => tailscale.set_exit(None).await,
        ["exit", name] => tailscale.set_exit(Some(&id(name))).await,
        ["offer", on] => tailscale.set_offer(on == "yes").await,
        ["send", name, file] => {
            let (sent, _) = watch::channel(0);
            tailscale.send(&id(name), Path::new(file), &sent).await
        }
        // Until the state has this, such as `"/devices/desktop/online" true`.
        ["until", place, value] => {
            let value: Value = serde_json::from_str(value).map_err(|error| error.to_string())?;
            let mut state = tailscale.state();
            let shows = state.wait_for(|state| said(state).pointer(place) == Some(&value));
            let shows = tokio::time::timeout(Duration::from_secs(60), shows).await;
            let shows = shows.is_ok_and(|shows| shows.is_ok());
            if !shows {
                let state = tailscale.state();
                let now = said(&state.borrow());
                return Err(format!("{place} never was {value}: {now}"));
            }
            Ok(())
        }
        _ => return Err(format!("Nobody knows what {words:?} means.")),
    };
    done.map_err(|error| error.to_string())?;
    println!("{}", said(&tailscale.state().borrow()));
    Ok(())
}

fn said(state: &TailscaleState) -> Value {
    let devices = state.devices.iter().map(|device| {
        let about = json!({
            "address": device.address, "online": device.online, "mine": device.mine, "owner": device.owner,
            "exit": device.exit, "files": device.files, "system": device.system, "reach": state.reach(device),
        });
        (device.name.clone(), about)
    });
    json!({
        "available": state.available,
        "status": format!("{:?}", state.status).split(' ').next(),
        "unreachable": state.unreachable,
        "server": state.server,
        "person": state.person.as_ref().map(|person| &person.name),
        "computer": state.computer.as_ref().map(|computer| &computer.full_name),
        "address": state.computer.as_ref().map(|computer| computer.address),
        "names": state.names,
        "devices": devices.collect::<serde_json::Map<_, _>>(),
        "exit": state.exit.as_ref().map(|exit| json!({"name": exit.name, "works": exit.works})),
        "offer": format!("{:?}", state.offer),
        "incoming": state.incoming,
        "problems": state.problems,
    })
}
