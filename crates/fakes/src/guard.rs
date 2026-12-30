//! The guard of a virtual screen (`crates/guard`), which has no root and no kernel of its own. It keeps the list of protected files and
//! answers everybody, but **it protects nothing**. `guard-wish refuse ssh-keys` lets something be refused, for the balloon.

use crate::screen;
use doma_bus::{Error, GUARD};
use doma_guard::fake::Fake;
use doma_guard::files::Refused;
use doma_guard::files::fake::FakeFiles;

const WISHES: &str = "/os/doma/FakeGuard";

struct Wishes(FakeFiles);

#[zbus::interface(name = "os.doma.FakeGuard1")]
impl Wishes {
    async fn refuse(
        &self,
        thing: &str,
        #[zbus(connection)] bus: &zbus::Connection,
    ) -> Result<(), Error> {
        self.0.refuse(refused(thing)?);
        Ok(self.0.tell_refused(bus).await?)
    }
}

/// What the owner's agent has started wants something that is protected.
fn refused(thing: &str) -> Result<Refused, Error> {
    let file = match thing {
        "ssh-keys" => "~/.ssh/id_ed25519",
        "github-token" => "~/.config/gh/hosts.yml",
        "firefox" => "~/.config/mozilla/firefox/ana/logins.json",
        folder if folder.starts_with("~/") => &format!("{folder}/plan.txt"),
        _ => return Err(Error::NotFound(format!("{thing} isn't on the list."))),
    };
    Ok(Refused {
        thing: thing.into(),
        file: file.into(),
        who: "A build script of the project shop".into(),
        starter: "Claude Code".into(),
        started: "cargo".into(),
        can_allow: true,
        ..Refused::default()
    })
}

/// Serves until the bus of the screen goes away.
pub async fn serve() -> Result<(), String> {
    let odd = |e: zbus::Error| format!("The made-up guard can't use the bus: {e}.");
    let guard = Fake::default();
    let bus = guard.serve(&screen::bus("DBUS_SYSTEM_BUS_ADDRESS")?).await;
    let bus = bus.map_err(odd)?;
    let wishes = Wishes(guard.files.clone());
    bus.object_server().at(WISHES, wishes).await.map_err(odd)?;
    bus.closed().await;
    Ok(())
}

pub async fn wish(words: &[String]) -> Result<(), String> {
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    let ["refuse", thing] = words[..] else {
        return Err("A guard can be wished: refuse ssh-keys".into());
    };
    let address = screen::bus("DBUS_SYSTEM_BUS_ADDRESS")?;
    let done = async {
        let builder = zbus::connection::Builder::address(address.as_str());
        let bus = builder.build().await?;
        let face = Some("os.doma.FakeGuard1");
        bus.call_method(Some(GUARD.bus), WISHES, face, "Refuse", &thing)
            .await
    };
    let done: zbus::Result<_> = done.await;
    done.map(drop)
        .map_err(|e| format!("The made-up guard doesn't do that: {e}."))
}
