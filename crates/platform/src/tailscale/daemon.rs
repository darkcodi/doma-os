//! The real private network: tailscaled, on its socket.

use super::local::{Answer, Fault, Local, escaped, save};
use super::read::{self, EVERYTHING, Seen};
use super::{
    Offer, Status, Tailscale, TailscaleState, has_no_place, is_an_exit_node, no_exit_node,
    no_such_device, nobody_signed_in, not_connected, not_running, only_disconnected, ran_out,
    sendable, sent_as, server_unreachable, settle, takes_no_files, unfinished, uses_an_exit_node,
};
use crate::client::{Client, PATIENCE, shows};
use crate::files::{ARRIVALS, Change, Files, NAMES};
use crate::follow::Task;
use crate::{Error, Result};
use futures_util::FutureExt;
use rustix::fs::inotify::WatchFlags;
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::net::unix::OwnedReadHalf;
use tokio::sync::watch;
use tokio::time::Instant;
use zbus::Connection;

const SOCKET: &str = "/run/tailscale/tailscaled.sock";

/// What the stream of changes begins with, and what it has: the state (2), the settings (4), the warnings (128), other devices
/// (4096) and the whole status (16384). **Never 1:** tailscaled looks at itself every two seconds then.
const STREAM: &str = "watch-ipn-bus?mask=20614";

/// Sets what the profile and the account of the owner say (`nix/modules/setup.nix`).
const UNIT: &str = "tailscaled-set.service";

/// tailscaled, as the owner of this computer.
///
/// Everybody may read what it says. Changing something is for its operator, which NixOS makes the owner. A sign-out forgets
/// that, together with the switch for incoming connections, so the unit that sets both runs again after one.
#[derive(Debug)]
pub struct Tailscaled {
    local: Local,
    systemd: Client,
    /// The login name of whoever uses this.
    me: String,
    state: watch::Receiver<TailscaleState>,
    raw: watch::Receiver<Raw>,
    files: Mutex<Waiting>,
    _task: Task,
}

/// What the state leaves out.
#[derive(Debug, Clone, Default, PartialEq)]
struct Raw {
    /// Counts the connections, so that a short one is noticed as well.
    connection: u64,
    /// Counts what is said about received files.
    arrivals: u64,
    prefs: Value,
    /// The last error of a sign-in.
    trouble: Option<String>,
}

impl Raw {
    fn operator(&self) -> &str {
        self.prefs["OperatorUser"].as_str().unwrap_or_default()
    }
}

/// Received files that tailscaled still has.
#[derive(Debug, Default)]
struct Waiting {
    /// Had no place. The next one that comes may show that there is one again.
    stuck: BTreeSet<String>,
    /// Are where they belong, but tailscaled couldn't delete them.
    done: BTreeSet<String>,
}

impl Tailscaled {
    /// Returns once the state is known, or after a few seconds if tailscaled is slow. The state then follows later.
    pub async fn start(system_bus: &Connection) -> Tailscaled {
        let me = std::env::var("USER").unwrap_or_default();
        Tailscaled::with(system_bus, Path::new(SOCKET), &me, PATIENCE).await
    }

    /// As [`start`](Tailscaled::start), with another socket, login name and deadline for answers.
    pub async fn with(
        system_bus: &Connection,
        socket: &Path,
        me: &str,
        patience: Duration,
    ) -> Tailscaled {
        let local = Local {
            socket: socket.to_owned(),
            patience,
        };
        let (tell, state) = watch::channel(TailscaleState::default());
        let (tell_raw, raw) = watch::channel(Raw::default());
        let (tell_known, mut known) = watch::channel(false);
        let news = News {
            state: tell,
            raw: tell_raw,
            known: tell_known,
        };
        let task = Task::spawn(run(local.clone(), news));
        let _ = tokio::time::timeout(patience, known.wait_for(|known| *known)).await;
        Tailscaled {
            local,
            systemd: Client {
                connection: system_bus.clone(),
                service: "org.freedesktop.systemd1",
                name: "systemd",
                what: "Tailscale",
                patience,
            },
            me: me.to_owned(),
            state,
            raw,
            files: Mutex::default(),
            _task: task,
        }
    }
}

struct News {
    state: watch::Sender<TailscaleState>,
    raw: watch::Sender<Raw>,
    known: watch::Sender<bool>,
}

impl News {
    /// Nobody is woken if it stays the same.
    fn tell(&self, now: TailscaleState, change: impl FnOnce(&mut Raw)) {
        // First what is behind it: whoever waits for the state may look at both.
        self.raw.send_if_modified(|raw| {
            let before = raw.clone();
            change(raw);
            *raw != before
        });
        self.state.send_if_modified(|state| {
            let changed = *state != now;
            *state = now;
            changed
        });
        self.known.send_replace(true);
    }
}

/// A connection that breaks off sooner than this counts as a failure.
const BRIEF: Duration = Duration::from_secs(5);

/// Connects whenever there is something to connect to.
async fn run(local: Local, news: News) {
    let mut failures = 0u32;
    while !news.state.is_closed() {
        // Watch first and connect then, so that nothing falls in between.
        let socket = Socket::watch(&local.socket);
        let begun = Instant::now();
        let connected = match local.open("GET", STREAM, &[]).await {
            Ok(stream) => {
                let why = follow(&local, stream, &news).await;
                tracing::info!("the connection to tailscaled has ended: {why:?}");
                true
            }
            Err(Fault::Gone(e)) => {
                tracing::debug!("tailscaled isn't at {}: {e}", local.socket.display());
                false
            }
            Err(why) => {
                tracing::warn!("tailscaled says nothing about itself: {why:?}");
                true
            }
        };
        news.tell(TailscaleState::default(), |raw| raw.prefs = Value::Null);
        if begun.elapsed() >= BRIEF {
            failures = 0;
        }
        // It is still there, so nothing would tell when to try again.
        if connected && failures < 6 {
            tokio::time::sleep(Duration::from_millis(50) * 2u32.pow(failures)).await;
            failures += 1;
            continue;
        }
        failures = 0;
        match socket {
            Ok(socket) => socket.changed().await,
            Err(e) => {
                tracing::warn!("Tailscale stays away until the next sign-in: {e}");
                news.state.closed().await;
            }
        }
    }
}

/// Waits for the socket of tailscaled, in a folder that comes and goes with it.
struct Socket {
    files: Files,
    names: [Option<std::ffi::OsString>; 2],
}

impl Socket {
    fn watch(socket: &Path) -> std::io::Result<Socket> {
        let files = Files::new()?;
        let folder = socket.parent().unwrap_or(Path::new("/"));
        // The rights are set last, when somebody listens already.
        let flags = NAMES | WatchFlags::ATTRIB;
        if let Err(e) = files.watch(folder, flags) {
            files
                .watch(folder.parent().unwrap_or(Path::new("/")), ARRIVALS)
                .map_err(|_| e)?;
            // It may have been made just now.
            let _ = files.watch(folder, flags);
        }
        let names = [socket, folder].map(|path| path.file_name().map(ToOwned::to_owned));
        Ok(Socket { files, names })
    }

    async fn changed(&self) {
        // Without a name, it is about the folder itself.
        let ours = |change: &Change| change.name.is_none() || self.names.contains(&change.name);
        while let Ok(changes) = self.files.changed().await
            && !changes.iter().any(ours)
        {}
    }
}

/// Follows the stream until it breaks off, and says why.
async fn follow(local: &Local, stream: Answer, news: &News) -> Fault {
    let mut lines = Lines {
        from: stream.rest,
        line: Vec::new(),
    };
    let mut seen = Seen::default();
    let mut arrivals = 0;
    news.raw.send_modify(|raw| raw.connection += 1);
    loop {
        let mut next = match lines.next().await {
            Ok(line) => Some(line),
            Err(e) => return e.into(),
        };
        // Everything that is there already, and one question for all of it.
        let mut ask = false;
        while let Some(line) = next {
            if let Ok(message) = serde_json::from_slice::<Value>(&line) {
                let files = ["FilesWaiting", "IncomingFiles"];
                arrivals += u64::from(files.iter().any(|part| !message[*part].is_null()));
                ask |= seen.hear(message);
            }
            next = match lines.next().now_or_never() {
                None => None,
                Some(Ok(line)) => Some(line),
                Some(Err(e)) => return e.into(),
            };
        }
        if ask {
            for (path, part) in [("status", &mut seen.status), ("prefs", &mut seen.prefs)] {
                match local.ask("GET", path, &[]).await {
                    Ok(answer) => *part = serde_json::from_slice(&answer).unwrap_or_default(),
                    Err(why) => return why,
                }
            }
        }
        for id in seen.strangers() {
            let found = local
                .ask("GET", &format!("user-profile?id={id}"), &[])
                .await;
            let found = found
                .ok()
                .and_then(|person| serde_json::from_slice(&person).ok());
            seen.know(id, found.unwrap_or_default());
        }
        news.tell(seen.state(), |raw| {
            raw.arrivals += std::mem::take(&mut arrivals);
            raw.prefs.clone_from(&seen.prefs);
            raw.trouble = seen.trouble().map(str::to_owned);
        });
    }
}

struct Lines {
    from: BufReader<OwnedReadHalf>,
    /// The beginning of the next one. It stays here if nobody waits any more.
    line: Vec<u8>,
}

impl Lines {
    async fn next(&mut self) -> std::io::Result<Vec<u8>> {
        self.from.read_until(b'\n', &mut self.line).await?;
        match self.line.ends_with(b"\n") {
            true => Ok(std::mem::take(&mut self.line)),
            false => Err(std::io::ErrorKind::UnexpectedEof.into()),
        }
    }
}

type Outcome<T> = std::result::Result<T, Fault>;

impl Tailscaled {
    fn now(&self) -> Result<TailscaleState> {
        let state = self.state.borrow().clone();
        state.available.then_some(state).ok_or_else(not_running)
    }

    /// Asks for something that only the operator may do.
    async fn ask(&self, method: &str, path: &str, body: &[u8]) -> Outcome<Vec<u8>> {
        match self.local.ask(method, path, body).await {
            Err(why) if why.denied() && self.becomes_operator().await => {
                self.local.ask(method, path, body).await
            }
            answer => answer,
        }
    }

    /// Whether tailscaled obeys this account. If the name isn't known, somebody's has to do.
    fn is_operator(&self, raw: &Raw) -> bool {
        let operator = raw.operator();
        !operator.is_empty() && (self.me.is_empty() || operator == self.me)
    }

    /// Has the settings of the profile and the operator set again. Returns whether it is this account now, and wasn't before.
    async fn becomes_operator(&self) -> bool {
        if self.is_operator(&self.raw.borrow()) || !self.set_again().await {
            return false;
        }
        let is = |raw: &Raw| self.is_operator(raw);
        shows(&self.raw, self.local.patience, is).await;
        self.is_operator(&self.raw.borrow())
    }

    async fn set_again(&self) -> bool {
        let asked = self
            .systemd
            .call::<_, zbus::OwnedObjectPath>(
                "/org/freedesktop/systemd1",
                "org.freedesktop.systemd1.Manager",
                "RestartUnit",
                &(UNIT, "replace"),
            )
            .await;
        if let Err(fault) = &asked {
            tracing::warn!("nobody tells tailscaled who its operator is: {fault:?}");
        }
        asked.is_ok()
    }

    /// Changes some settings. Each has a second one beside it, which says that it is meant.
    async fn change(&self, prefs: Value, doing: &str) -> Result<()> {
        let mut body = prefs;
        if let Value::Object(prefs) = &mut body {
            let names: Vec<String> = prefs.keys().map(|name| format!("{name}Set")).collect();
            prefs.extend(names.into_iter().map(|name| (name, true.into())));
        }
        let body = body.to_string();
        let answer = self.ask("PATCH", "prefs", body.as_bytes()).await;
        answer.map_err(|why| why.explain(doing))?;
        Ok(())
    }

    /// Has tailscaled begin anew with some other settings. It is the only way to change the server.
    async fn start_with(&self, changes: &[(&str, Value)], doing: &str) -> Result<()> {
        // This replaces all settings, so the others go along.
        let prefs = self.ask("GET", "prefs", &[]).await;
        let prefs = prefs.map_err(|why| why.explain(doing))?;
        let mut prefs: Value = serde_json::from_slice(&prefs).unwrap_or_default();
        if !prefs.is_object() {
            return Err(Fault::No(0, "nothing about its settings".into()).explain(doing));
        }
        for (name, value) in changes {
            prefs[*name] = value.clone();
        }
        let body = json!({ "UpdatePrefs": prefs }).to_string();
        let answer = self.ask("POST", "start", body.as_bytes()).await;
        answer.map_err(|why| why.explain(doing))?;
        Ok(())
    }

    /// After a sign-out that didn't reach the server, tailscaled still has the key and doesn't use it any more. It can neither
    /// sign out again nor stay connected until it has begun anew.
    fn half_signed_out(&self) -> bool {
        self.raw.borrow().prefs["LoggedOut"] == true
    }

    async fn shows(&self, what: impl FnMut(&TailscaleState) -> bool) {
        shows(&self.state, self.local.patience, what).await;
    }

    /// Why a sign-in or a connection doesn't come about, after some patience.
    fn no_success(&self, doing: &str) -> Error {
        let trouble = self.raw.borrow().trouble.clone();
        match trouble {
            Some(why) if !read::no_connection(&why) => Fault::No(0, why).explain(doing),
            Some(_) => server_unreachable(),
            None if self.state.borrow().unreachable => server_unreachable(),
            None => Fault::Late.explain(doing),
        }
    }

    fn waiting(&self) -> MutexGuard<'_, Waiting> {
        self.files.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The next received file to put somewhere. Waits for one.
    async fn next_file(&self) -> String {
        let mut state = self.state.clone();
        let mut raw = self.raw.clone();
        loop {
            // Whatever changes from here on is another reason to look.
            raw.borrow_and_update();
            let person = state.borrow_and_update().person.clone();
            if person.is_some() {
                match self.list().await {
                    Ok(Some(name)) => return name,
                    Ok(None) => {}
                    Err(why) if why.denied() => {
                        // Somebody has signed out elsewhere, such as in a terminal.
                        if self.becomes_operator().await {
                            continue;
                        }
                    }
                    Err(why) => tracing::debug!("no list of received files: {why:?}"),
                }
            }
            // The state is told after the rest, so it may still be the one from before.
            let other =
                async { while state.changed().await.is_ok() && state.borrow().person == person {} };
            tokio::select! {
                () = other => {}
                gone = raw.changed() => if gone.is_err() { std::future::pending::<()>().await },
            }
        }
    }

    /// Asks for the received files. If there are none at all, this waits for the first one.
    async fn list(&self) -> Outcome<Option<String>> {
        let list = |answer: Vec<u8>| -> Vec<String> {
            let all: Value = serde_json::from_slice(&answer).unwrap_or_default();
            let all = all.as_array().into_iter().flatten();
            all.filter_map(|file| Some(file["Name"].as_str()?.to_owned()))
                .collect()
        };
        let mut all = list(self.local.ask("GET", "files/", &[]).await?);
        if all.is_empty() {
            all = self.first_file().await?.map(list).unwrap_or_default();
        }
        let mut waiting = self.waiting();
        waiting.stuck.retain(|name| all.contains(name));
        waiting.done.retain(|name| all.contains(name));
        let new = |name: &String| !waiting.stuck.contains(name) && !waiting.done.contains(name);
        let found = all.into_iter().find(new);
        Ok(found)
    }

    /// Waits until there is a file, as long as it takes. `None` if there is another reason to look again.
    async fn first_file(&self) -> Outcome<Option<Vec<u8>>> {
        let mut state = self.state.clone();
        let person = state.borrow_and_update().person.clone();
        let wait = async {
            // 68 years. tailscaled only answers if there is something to say.
            let path = "files/?waitsec=2147483647";
            let answer = self.local.open("GET", path, &[]).await?;
            super::local::whole(answer).await
        };
        tokio::select! {
            answer = wait => answer.map(Some),
            // The files of each person are in a place of their own.
            _ = state.wait_for(|state| state.person != person) => Ok(None),
        }
    }

    /// Puts a received file into a folder, and takes it away from tailscaled then.
    async fn take(&self, name: &str, folder: &Path) -> std::io::Result<PathBuf> {
        let whole = Unfinished(unfinished(folder));
        let path = format!("files/{}", escaped(name));
        let answer = self.local.open("GET", &path, &[]).await;
        let answer = answer.map_err(|why| match why {
            Fault::Gone(e) => e,
            other => std::io::Error::other(other.explain("get it from Tailscale").to_string()),
        })?;
        save(answer, &whole.0).await?;
        let file = settle(&whole.0, folder, name)?;
        // Its new name has to be on the drive as well before the other copy goes.
        std::fs::File::open(folder)?.sync_all()?;
        if let Err(why) = self.ask("DELETE", &path, &[]).await {
            tracing::warn!("tailscaled keeps a file that has been saved: {why:?}");
            self.waiting().done.insert(name.to_owned());
        }
        Ok(file)
    }
}

/// Half a file, which goes away unless it gets its name.
struct Unfinished(PathBuf);

impl Drop for Unfinished {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn has_signed_in(state: &TailscaleState) -> Result<()> {
    match state.status {
        Status::SignedOut | Status::SigningIn { .. } => Err(nobody_signed_in()),
        Status::Expired => Err(ran_out()),
        _ => Ok(()),
    }
}

/// What a person types as the address of a server.
fn server_address(typed: &str) -> Result<String> {
    let typed = typed.trim().trim_end_matches('/');
    let address = match typed.contains("://") {
        true => typed.to_owned(),
        false => format!("https://{typed}"),
    };
    let host = address
        .strip_prefix("https://")
        .or_else(|| address.strip_prefix("http://"));
    match host {
        Some(host) if !host.is_empty() && !host.contains(char::is_whitespace) => Ok(address),
        _ => Err(Error::Refused(format!(
            "{typed} isn't the address of a server."
        ))),
    }
}

#[async_trait::async_trait]
impl Tailscale for Tailscaled {
    fn state(&self) -> watch::Receiver<TailscaleState> {
        self.state.clone()
    }

    async fn sign_in(&self, server: Option<&str>) -> Result<Option<String>> {
        let doing = "sign in to Tailscale";
        let before = self.now()?;
        let other = match server {
            Some(typed) => {
                let address = server_address(typed)?;
                (read::server(&address) != before.server).then_some(address)
            }
            None => None,
        };
        if has_signed_in(&before).is_ok() {
            return match other {
                None => Ok(None),
                Some(_) => Err(Error::Refused(
                    "Sign out first to use another server.".into(),
                )),
            };
        }
        let trouble = self.raw.borrow().trouble.clone();
        // The page of the server before is of no use.
        let mut old = None;
        if let Some(address) = other {
            self.start_with(&[("ControlURL", address.into())], doing)
                .await?;
            old = Some(before.status);
        }
        let answer = self.ask("POST", "login-interactive", &[]).await;
        answer.map_err(|why| why.explain(doing))?;

        // It answers at once and goes on by itself. An error from an earlier time says nothing about this one.
        let mut state = self.state.clone();
        let mut raw = self.raw.clone();
        let page = state.wait_for(|state| match &state.status {
            Status::SigningIn { .. } => old.as_ref() != Some(&state.status),
            Status::SignedOut | Status::Expired | Status::Connecting => !state.available,
            _ => true,
        });
        let error = raw.wait_for(|raw| raw.trouble.is_some() && raw.trouble != trouble);
        let found = tokio::time::timeout(self.local.patience, async {
            tokio::select! {
                state = page => state.ok().map(|state| state.clone()),
                _ = error => None,
            }
        });
        match found.await.ok().flatten() {
            Some(state) if !state.available => Err(not_running()),
            Some(state) => Ok(match state.status {
                Status::SigningIn { page } => Some(page),
                _ => None,
            }),
            None => Err(self.no_success(doing)),
        }
    }

    async fn sign_out(&self) -> Result<()> {
        if self.now()?.status == Status::SignedOut {
            return Ok(());
        }
        let doing = "sign out of Tailscale";
        if self.half_signed_out() {
            let answer = self.ask("POST", "start", b"{}").await;
            answer.map_err(|why| why.explain(doing))?;
        }
        if let Err(why) = self.ask("POST", "logout", &[]).await {
            // It disconnects first, and tells the server then.
            let lost = match &why {
                Fault::No(_, text) => read::no_connection(text),
                Fault::Late => true,
                Fault::Gone(_) => false,
            };
            if lost {
                self.shows(|state| state.status == Status::Off).await;
            }
            return Err(match lost && self.state.borrow().status == Status::Off {
                true => only_disconnected(),
                false => why.explain(doing),
            });
        }
        self.shows(|state| state.status == Status::SignedOut).await;
        // Before anybody can sign in again: others could connect to this computer until then, whatever the profile says.
        self.becomes_operator().await;
        Ok(())
    }

    async fn set_connected(&self, on: bool) -> Result<()> {
        has_signed_in(&self.now()?)?;
        let doing = match on {
            true => "connect to Tailscale",
            false => "disconnect from Tailscale",
        };
        if on && self.half_signed_out() {
            let prefs = [("WantRunning", true.into()), ("LoggedOut", false.into())];
            self.start_with(&prefs, doing).await?;
        } else {
            self.change(json!({ "WantRunning": on }), doing).await?;
        }
        if !on {
            self.shows(|state| state.status == Status::Off).await;
            return Ok(());
        }
        let done = |state: &TailscaleState| {
            !state.available || !matches!(state.status, Status::Off | Status::Connecting)
        };
        self.shows(done).await;
        let now = self.now()?;
        match done(&now) {
            true => has_signed_in(&now),
            false => Err(self.no_success(doing)),
        }
    }

    async fn set_exit(&self, id: Option<&str>) -> Result<()> {
        let state = self.now()?;
        has_signed_in(&state)?;
        if let Some(id) = id {
            if state.status != Status::On {
                return Err(not_connected());
            }
            // tailscaled takes any ID, and nothing reaches the internet then.
            let device = state.device(id).ok_or_else(no_such_device)?;
            if !device.exit {
                return Err(no_exit_node(&device.name));
            }
            if state.offer != Offer::No {
                return Err(is_an_exit_node());
            }
        }
        let prefs = json!({ "ExitNodeID": id.unwrap_or_default(), "ExitNodeIP": "" });
        self.change(prefs, "change the exit node").await?;
        self.shows(|state| state.exit.as_ref().map(|exit| exit.id.as_str()) == id)
            .await;
        Ok(())
    }

    async fn set_local_network(&self, on: bool) -> Result<()> {
        has_signed_in(&self.now()?)?;
        let prefs = json!({ "ExitNodeAllowLANAccess": on });
        self.change(prefs, "change what the exit node is used for")
            .await?;
        self.shows(|state| state.local_network == on).await;
        Ok(())
    }

    async fn set_offer(&self, on: bool) -> Result<()> {
        let state = self.now()?;
        has_signed_in(&state)?;
        if on && state.exit.is_some() {
            return Err(uses_an_exit_node());
        }
        // There may be others, which somebody has set in a terminal.
        let mut routes: Vec<String> = read::routes(&self.raw.borrow().prefs)
            .filter(|route| !EVERYTHING.contains(route))
            .map(str::to_owned)
            .collect();
        if on {
            routes.extend(EVERYTHING.map(str::to_owned));
        }
        let prefs = json!({ "AdvertiseRoutes": routes });
        self.change(prefs, "change whether this computer is an exit node")
            .await?;
        self.shows(|state| (state.offer != Offer::No) == on).await;
        Ok(())
    }

    async fn send(&self, id: &str, file: &Path, sent: &watch::Sender<u64>) -> Result<()> {
        let state = self.now()?;
        if state.status != Status::On {
            return Err(not_connected());
        }
        let device = state.device(id).ok_or_else(no_such_device)?;
        if !device.files {
            return Err(takes_no_files(device));
        }
        let size = sendable(file)?;
        let name = file.file_name().unwrap_or_default().to_string_lossy();
        let unreadable = |e| Error::Failed(format!("{name} can't be read: {e}"));
        let content = tokio::fs::File::open(file).await.map_err(unreadable)?;
        let path = format!("file-put/{}/{}", escaped(id), escaped(&sent_as(&name)));
        let mut answer = self.local.put(&path, content, size, sent).await;
        if answer.as_ref().is_err_and(Fault::denied) && self.becomes_operator().await {
            let content = tokio::fs::File::open(file).await.map_err(unreadable)?;
            answer = self.local.put(&path, content, size, sent).await;
        }
        answer.map_err(|why| match why {
            Fault::No(404, _) => no_such_device(),
            // The way there is broken, and tailscaled has nothing to say about that.
            Fault::No(502, _) => Error::Unavailable(format!("{} can't be reached.", device.name)),
            why => why.explain(&format!("send {name} to {}", device.name)),
        })
    }

    async fn receive(&self, folder: &Path) -> Result<PathBuf> {
        let name = self.next_file().await;
        let taken = self.take(&name, folder).await;
        let mut waiting = self.waiting();
        match &taken {
            // There is a place again, also for those that had none.
            Ok(_) => waiting.stuck.clear(),
            Err(_) => _ = waiting.stuck.insert(name.clone()),
        }
        let shown = crate::text::shown(name.as_bytes());
        taken.map_err(|e| has_no_place(&shown, folder, &e))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_server_can_be_typed_in_several_ways() {
        for typed in ["hs.example.org", " https://hs.example.org/ "] {
            assert_eq!(server_address(typed).unwrap(), "https://hs.example.org");
        }
        assert_eq!(
            server_address("http://10.0.0.1:8080").unwrap(),
            "http://10.0.0.1:8080"
        );
        for typed in ["", "file:///etc/passwd", "my server"] {
            assert!(server_address(typed).is_err(), "{typed}");
        }
    }
}
