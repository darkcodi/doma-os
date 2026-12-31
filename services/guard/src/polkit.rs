//! The other way to root: polkit. `systemctl`, `pkexec`, `run0` and many services ask it whether somebody may do something.
//!
//! 1. Its rule in `nix/modules/guard.nix` starts `doma-guard-service may ACTION PID` for each question about the owner. That asks here,
//!    over a socket, and prints what polkit should do. It has to be quick, because polkit waits, and nothing here may ask polkit
//!    meanwhile.
//! 2. What isn't free needs a click. polkit asks the agent of the session for that, which is this service: it shows the window, and a
//!    yes goes back as if somebody had typed a password.
//!
//! What polkit allows everybody who sits at the computer stays free, such as mounting a USB drive.

use crate::guard::Guard;
use crate::typed::Free;
use doma_guard::{Entry, Kind, Question, clean, command};
use doma_who::Chain;
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::io::{self, BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream as Stream;
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::Notify;
use zbus::message::Header;
use zbus::{OwnedVariant, Variant};

/// Where the rule of polkit asks.
pub const SOCKET: &str = "/run/doma-guard/polkit.sock";
/// The user that polkit runs as. Nobody else gets an answer.
pub const USER: &str = "polkituser";

const NAME: &str = "org.freedesktop.PolicyKit1";
const AGENT: &str = "/os/doma/Guard/Agent";
/// `pkexec` asks about whoever has started it, and not about itself.
const PKEXEC: &str = "org.freedesktop.policykit.exec";
/// So long polkit waits for what the rule starts.
const QUICK: Duration = Duration::from_secs(2);
/// How long **Everything it starts** is.
const MINUTES: u32 = 15;

/// Who may do what, as [`Guard::may`] says it. These are words of polkit.
const YES: &str = "yes";
/// Somebody has to click, each time.
const ASK: &str = "auth_admin";
/// Whatever polkit does without Doma.
const AS_USUAL: &str = "";

#[derive(Debug, Serialize, Deserialize)]
struct May {
    action: String,
    pid: i32,
}

/// `doma-guard-service may ACTION PID`, which the rule starts. Without an answer, polkit does what it does on any other computer.
pub fn ask(socket: &Path, action: &str, pid: i32) -> io::Result<String> {
    let mut stream = Stream::connect(socket)?;
    stream.set_read_timeout(Some(QUICK))?;
    stream.set_write_timeout(Some(QUICK))?;
    let line = serde_json::to_string(&May {
        action: action.into(),
        pid,
    })?;
    writeln!(stream, "{line}")?;
    let mut answer = String::new();
    BufReader::new(stream).read_line(&mut answer)?;
    Ok(answer.trim_end().to_owned())
}

pub struct Polkit {
    guard: Arc<Guard>,
    /// What everybody who sits here may do.
    free: Mutex<HashSet<String>>,
    /// The questions that are open, by the name that polkit has for them. A ring ends one.
    open: Mutex<HashMap<String, Arc<Notify>>>,
}

fn lock<T>(place: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    place.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Polkit {
    pub fn new(guard: Arc<Guard>) -> Arc<Polkit> {
        Arc::new(Polkit {
            guard,
            free: Mutex::default(),
            open: Mutex::default(),
        })
    }

    /// Answers the rule for as long as this service runs.
    pub async fn serve(self: Arc<Polkit>, listener: UnixListener, askers: Vec<u32>) {
        loop {
            match listener.accept().await {
                Ok((stream, _)) => {
                    let peer = stream.peer_cred().map(|peer| peer.uid());
                    if peer.is_ok_and(|user| askers.contains(&user)) {
                        let own = self.clone();
                        tokio::spawn(async move {
                            let answered = tokio::time::timeout(QUICK, own.answer(stream)).await;
                            if !matches!(answered, Ok(Ok(()))) {
                                tracing::warn!("polkit didn't get an answer: {answered:?}");
                            }
                        });
                    }
                }
                Err(error) => {
                    tracing::error!("polkit can't ask: {error}");
                    tokio::time::sleep(QUICK).await;
                }
            }
        }
    }

    async fn answer(&self, stream: UnixStream) -> io::Result<()> {
        let (read, mut write) = stream.into_split();
        let mut line = String::new();
        tokio::io::BufReader::new(read.take(4096))
            .read_line(&mut line)
            .await?;
        let may: May = serde_json::from_str(&line)?;
        let answer = self.may(&may.action, may.pid).await;
        write.write_all(format!("{answer}\n").as_bytes()).await
    }

    /// Whether this process may do this without a click.
    async fn may(&self, action: &str, pid: i32) -> &'static str {
        let Some(chain) = self.whose(action, pid) else {
            return AS_USUAL;
        };
        // The owner's click in one of Doma's windows.
        if chain.part_of_doma().is_some() {
            return YES;
        }
        let is_free = lock(&self.free).contains(action);
        // The owner has typed it, or a part of Doma has started it. If they would have, but for a change, then it asks, and the window says so.
        if is_a_tool(&chain)
            && let Free::Yes(answer) = self.guard.free(&chain).await
        {
            if !is_free {
                self.guard.write(Entry {
                    answer,
                    ..self.entry(&chain)
                });
            }
            return YES;
        }
        // Networks are the owner's own, and NixOS has a rule for them.
        let network = [
            "org.freedesktop.NetworkManager.",
            "org.freedesktop.ModemManager",
        ];
        if is_free || network.iter().any(|own| action.starts_with(own)) {
            return AS_USUAL;
        }
        ASK
    }

    /// The program that asks. For `pkexec`, polkit names the one above it.
    fn whose(&self, action: &str, pid: i32) -> Option<Chain> {
        let reader = &self.guard.reader;
        if action == PKEXEC {
            let below = reader.children(pid).into_iter();
            let mut below = below.filter_map(|pid| reader.of_pid(pid));
            if let Some(chain) = below.find(|chain| chain.first().name == "pkexec") {
                return Some(chain);
            }
        }
        reader.of_pid(pid)
    }

    fn entry(&self, chain: &Chain) -> Entry {
        let program = chain.first();
        let folder = program.folder.as_deref();
        Entry {
            kind: Kind::Root,
            program: self.guard.name(program),
            what: command(program.words.get(1..).unwrap_or_default()),
            folder: folder
                .map(|folder| self.guard.short(folder))
                .unwrap_or_default(),
            by: self.guard.by(chain),
            ..Entry::default()
        }
    }

    /// Registers as the agent for every session of the owner, and again whenever polkit starts. Never ends as long as the bus is there.
    /// `is_root`: outside of tests, where the sessions are real.
    pub async fn stay(
        self: Arc<Polkit>,
        bus: zbus::Connection,
        owner: u32,
        is_root: bool,
    ) -> zbus::Result<()> {
        let sessions = SessionsProxy::new(&bus).await?;
        let mut came = sessions.receive_session_new().await?;
        let mut went = sessions.receive_session_removed().await?;
        let known = zbus::fdo::DBusProxy::new(&bus).await?;
        let mut polkits = known
            .receive_name_owner_changed_with_args(&[(0, NAME)])
            .await?;
        // An agent is there for as long as its connection.
        let mut agents: HashMap<String, zbus::Connection> = HashMap::new();
        self.look_at_actions(&bus).await;
        loop {
            for (id, user, _, _, path) in sessions.list_sessions().await? {
                if user != owner || agents.contains_key(&id) {
                    continue;
                }
                match self.register(&bus, &id, &path, owner, is_root).await {
                    Ok(agent) => drop(agents.insert(id, agent)),
                    // The one that only holds the services of the owner is no session for polkit.
                    Err(error) => tracing::debug!("No agent for session {id}: {error}"),
                }
            }
            tokio::select! {
                Some(_) = came.next() => {}
                Some(gone) = went.next() => {
                    if let Ok(gone) = gone.args() {
                        agents.remove(gone.id());
                    }
                }
                Some(change) = polkits.next() => {
                    if change.args().is_ok_and(|args| args.new_owner().is_some()) {
                        agents.clear();
                        self.look_at_actions(&bus).await;
                    }
                }
                else => return Ok(()),
            }
        }
    }

    /// Finds out what everybody may do who sits at the computer.
    async fn look_at_actions(&self, bus: &zbus::Connection) {
        let actions = async { AuthorityProxy::new(bus).await?.enumerate_actions("").await };
        match actions.await {
            Ok(actions) => {
                // 5 is a yes.
                let free = actions.into_iter().filter(|action| action.8 == 5);
                *lock(&self.free) = free.map(|action| action.0).collect();
            }
            Err(error) => tracing::warn!("polkit doesn't say what is free: {error}"),
        }
    }

    async fn register(
        self: &Arc<Polkit>,
        bus: &zbus::Connection,
        id: &str,
        path: &zbus::OwnedObjectPath,
        owner: u32,
        is_root: bool,
    ) -> Result<zbus::Connection, Box<dyn std::error::Error + Send + Sync>> {
        let agent = Agent {
            polkit: self.clone(),
            owner,
            bus: bus.clone(),
        };
        let (own, _visit) = if is_root {
            let session = SessionProxy::builder(bus)
                .path(path.clone())
                .build()
                .await?;
            let scope = session.scope().await?;
            if scope.is_empty() {
                return Err("it has no processes of its own".into());
            }
            let group = format!("/sys/fs/cgroup/user.slice/user-{owner}.slice/{scope}");
            let visit = crate::visit::send(group.as_ref()).await?;
            let stream = visit.bus.try_clone()?;
            let builder = zbus::connection::Builder::unix_stream(stream);
            (builder.serve_at(AGENT, agent).build().await?, Some(visit))
        } else {
            bus.object_server().at(AGENT, agent).await?;
            (bus.clone(), None)
        };
        let subject = (
            "unix-session",
            HashMap::from([("session-id", Variant::from(id))]),
        );
        let authority = AuthorityProxy::new(&own).await?;
        authority
            .register_authentication_agent(&subject, "C", AGENT)
            .await?;
        Ok(own)
    }
}

/// Whether this program does what its words say, and nothing by itself: one of the system, and no agent, shell or script. The owner has
/// typed `claude`, too, but not what it does.
fn is_a_tool(chain: &Chain) -> bool {
    let program = chain.first();
    let is_tool = matches!(program.kind, doma_who::Kind::Other);
    is_tool && crate::guard::is_of_the_system(program)
}

type Subject<'a> = (&'a str, HashMap<&'a str, Variant<'a>>);
type Identity = (String, HashMap<String, OwnedVariant>);
/// Its ID, five texts about it, what those may do who sit elsewhere, are locked out, or sit here, and notes.
type Action = (
    String,
    String,
    String,
    String,
    String,
    String,
    u32,
    u32,
    u32,
    HashMap<String, String>,
);

#[zbus::proxy(
    interface = "org.freedesktop.PolicyKit1.Authority",
    default_service = "org.freedesktop.PolicyKit1",
    default_path = "/org/freedesktop/PolicyKit1/Authority"
)]
trait Authority {
    fn enumerate_actions(&self, locale: &str) -> zbus::Result<Vec<Action>>;
    fn register_authentication_agent(
        &self,
        subject: &Subject<'_>,
        locale: &str,
        path: &str,
    ) -> zbus::Result<()>;
    fn authentication_agent_response2(
        &self,
        user: u32,
        cookie: &str,
        identity: &Identity,
    ) -> zbus::Result<()>;
}

#[zbus::proxy(
    interface = "org.freedesktop.login1.Manager",
    default_service = "org.freedesktop.login1",
    default_path = "/org/freedesktop/login1"
)]
trait Sessions {
    fn list_sessions(
        &self,
    ) -> zbus::Result<Vec<(String, u32, String, String, zbus::OwnedObjectPath)>>;
    #[zbus(signal)]
    fn session_new(&self, id: String, path: zbus::ObjectPath<'_>) -> zbus::Result<()>;
    #[zbus(signal)]
    fn session_removed(&self, id: String, path: zbus::ObjectPath<'_>) -> zbus::Result<()>;
}

#[zbus::proxy(
    interface = "org.freedesktop.login1.Session",
    default_service = "org.freedesktop.login1",
    assume_defaults = false
)]
trait Session {
    /// Its group of the kernel: `session-3.scope`.
    #[zbus(property)]
    fn scope(&self) -> zbus::Result<String>;
}

/// What polkit calls when somebody has to click.
struct Agent {
    polkit: Arc<Polkit>,
    owner: u32,
    /// The guard's own connection. The one that polkit calls belongs to a process that has ended.
    bus: zbus::Connection,
}

impl Agent {
    /// Everybody on the bus can call this. Whoever isn't polkit could show the owner one thing and get another.
    async fn is_polkit(
        bus: &zbus::Connection,
        header: &Header<'_>,
    ) -> Result<(), zbus::fdo::Error> {
        let known = zbus::fdo::DBusProxy::new(bus).await?;
        let polkit = known.get_name_owner(NAME.try_into()?).await?;
        if header.sender().is_some_and(|sender| *sender == *polkit) {
            return Ok(());
        }
        Err(zbus::fdo::Error::AccessDenied(
            "Only polkit asks here.".into(),
        ))
    }
}

#[zbus::interface(name = "org.freedesktop.PolicyKit1.AuthenticationAgent")]
impl Agent {
    /// Returns once it is answered, whatever the answer. A yes went to polkit before that.
    #[allow(clippy::too_many_arguments)]
    async fn begin_authentication(
        &self,
        #[zbus(connection)] bus: &zbus::Connection,
        #[zbus(header)] header: Header<'_>,
        action: String,
        message: String,
        _icon: String,
        details: HashMap<String, String>,
        cookie: String,
        identities: Vec<Identity>,
    ) -> Result<(), zbus::fdo::Error> {
        Self::is_polkit(bus, &header).await?;
        let refused = || zbus::fdo::Error::AccessDenied("The owner didn't agree.".into());
        let pid = details
            .get("polkit.subject-pid")
            .and_then(|pid| pid.parse().ok());
        let chain = pid
            .and_then(|pid| self.polkit.whose(&action, pid))
            .ok_or_else(refused)?;
        let who = doma_who::hold(chain.first().pid).ok_or_else(refused)?;
        let question = self.polkit.question(&chain, &action, &message, &details);
        let bell = Arc::new(Notify::new());
        lock(&self.polkit.open).insert(cookie.clone(), bell.clone());
        let verdict = tokio::select! {
            verdict = self.polkit.guard.ask(&question, &chain, who) => Some(verdict),
            () = bell.notified() => None,
        };
        lock(&self.polkit.open).remove(&cookie);
        if !verdict.is_some_and(|verdict| verdict.answer.is_yes()) {
            return Err(refused());
        }
        // As whom doesn't matter to polkit, as long as it is one of those that it has named.
        let is_owner = |identity: &&Identity| {
            let user = identity
                .1
                .get("uid")
                .and_then(|user| u32::try_from(user).ok());
            identity.0 == "unix-user" && user == Some(self.owner)
        };
        let identity = identities.iter().find(is_owner).or(identities.first());
        let answered = async {
            let authority = AuthorityProxy::new(&self.bus).await?;
            let identity = identity.ok_or(zbus::Error::MissingField)?;
            // Not who answers, but whose session it is.
            authority
                .authentication_agent_response2(self.owner, &cookie, identity)
                .await
        };
        answered.await.map_err(|error| {
            tracing::error!("polkit doesn't take the owner's yes: {error}");
            refused()
        })
    }

    /// Whoever wanted it doesn't any more.
    async fn cancel_authentication(
        &self,
        #[zbus(connection)] bus: &zbus::Connection,
        #[zbus(header)] header: Header<'_>,
        cookie: String,
    ) -> Result<(), zbus::fdo::Error> {
        Self::is_polkit(bus, &header).await?;
        if let Some(bell) = lock(&self.polkit.open).remove(&cookie) {
            bell.notify_one();
        }
        Ok(())
    }
}

impl Polkit {
    /// The words of a process can lie, and what polkit says about it can't. So both stand in the window.
    fn question(
        &self,
        chain: &Chain,
        action: &str,
        message: &str,
        details: &HashMap<String, String>,
    ) -> Question {
        let entry = self.entry(chain);
        let line = match details.get("command_line").filter(|_| action == PKEXEC) {
            Some(line) => line.clone(),
            None => format!("{} {}", entry.program, entry.what)
                .trim_end()
                .to_owned(),
        };
        // Most say `Authentication is required to restart …`, and nobody authenticates here.
        let message = message
            .strip_prefix("Authentication is required to ")
            .unwrap_or(message);
        let mut letters = message.chars();
        let first = letters.next().map(|c| c.to_uppercase().to_string());
        let mut wants = clean(&(first.unwrap_or_default() + letters.as_str()), 300);
        for (name, words) in [("unit", "unit"), ("verb", "what to do")] {
            if let Some(value) = details.get(name) {
                wants = format!("{wants} ({words}: {})", clean(value, 100));
            }
        }
        if wants.is_empty() {
            wants = clean(action, 200);
        }
        Question {
            kind: Kind::Root,
            title: "Root".into(),
            icon: "terminal".into(),
            wants: "run this as root".into(),
            command: line,
            facts: vec![("What for".into(), wants)],
            minutes: MINUTES,
            program: entry.program,
            what: entry.what,
            ..Question::default()
        }
    }
}

/// The socket for the rule. Everybody can call, and only polkit gets an answer.
pub fn open(place: &Path) -> io::Result<UnixListener> {
    let _ = std::fs::remove_file(place);
    let listener = UnixListener::bind(place)?;
    std::fs::set_permissions(place, std::fs::Permissions::from_mode(0o666))?;
    Ok(listener)
}
