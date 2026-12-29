//! Who goes first when there isn't enough for all: the group of the desktop, those of apps, and those of what runs in Terminal.
//! See "Who goes first" in `docs/ARCHITECTURE.md`.
//!
//! The desktop is where logind has put this session, `session-2.scope`. Apps are in groups of systemd's user manager, so they
//! stay when Doma is replaced while they run. How they rank among each other is up to the watcher.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result};
use futures_util::StreamExt;
use rustix::fs::inotify;
use tokio::sync::mpsc;
use zbus::{Connection, Variant, proxy};

use crate::process::{self, Environment, Program, Rank};
use crate::surroundings::{PATIENCE, Shared, within};

/// Ten times as much as all apps together, which have the usual 100. So the desktop gets a processor as soon as it wants one, and
/// apps still have everything that it leaves.
const DESKTOP: u64 = 1000;

/// So much memory stays with the desktop, whoever else wants some. As long as it isn't needed there, others have it. The whole of
/// Doma takes 200 MB after signing in, and the rest is for the pictures of windows.
///
/// It is `MemoryMin` and not the softer `MemoryLow`. A kernel of today (`CONFIG_LRU_GEN`) passes over a group with that one only
/// once, and then takes everything from it. `tests/groups.rs` has seen it.
const PROTECTED: u64 = 300 << 20;
/// With up to 4 GB of memory, apps need it more. Then it is one part in so many of all, 160 MB at most.
const PART: u64 = 25;

/// What a tab of Terminal starts with. After that comes the number of its shell. No app: it has no name for portals and for the
/// watcher, which takes nothing that runs in there for stuck.
pub const TAB: &str = "doma-tab-";

/// systemd itself, and not the manager for one person.
#[proxy(
    interface = "org.freedesktop.systemd1.Manager",
    default_service = "org.freedesktop.systemd1",
    default_path = "/org/freedesktop/systemd1"
)]
trait System {
    fn set_unit_properties(
        &self,
        name: &str,
        runtime: bool,
        properties: &[(&str, Variant<'_>)],
    ) -> zbus::Result<()>;
}

/// The group of this process, such as `/user.slice/user-1000.slice/session-2.scope`.
fn own_group() -> Option<String> {
    doma_processes::group(Path::new("/proc"), std::process::id() as i32)
}

/// Lets the group of this session go before everybody else's, and keeps memory for it. It lasts until the session is gone, and stays with a session manager
/// that takes over.
pub async fn desktop_goes_first(system_bus: &Connection) -> Result<()> {
    let group = own_group().context("The kernel doesn't say in which group this is.")?;
    let scope = group.rsplit('/').next().unwrap_or_default();
    // Started in another way, for example by hand in a terminal of another desktop.
    anyhow::ensure!(
        scope.starts_with("session-") && scope.ends_with(".scope"),
        "{group} isn't the group of a session."
    );
    let systemd = SystemProxy::new(system_bus).await?;
    let all = rustix::system::sysinfo();
    let memory = protected(all.totalram as u64 * u64::from(all.mem_unit));
    let memory = ("MemoryMin", Variant::from(memory));
    let own = [("CPUWeight", Variant::from(DESKTOP)), memory.clone()];
    within(PATIENCE, systemd.set_unit_properties(scope, true, &own)).await?;
    // A group has no more than what those around it have: `user.slice`, and that of this person in it.
    for around in group.split('/').filter(|name| name.ends_with(".slice")) {
        let set = systemd.set_unit_properties(around, true, std::slice::from_ref(&memory));
        within(PATIENCE, set).await?;
    }
    Ok(())
}

/// How much of `all` memory is kept for the desktop.
pub fn protected(all: u64) -> u64 {
    match all > 4 << 30 {
        true => PROTECTED,
        false => all / PART,
    }
}

/// Gives each of these programs a group of its own. They are shells in tabs of Terminal.
pub async fn separate_tabs(shared: Shared, mut tabs: mpsc::UnboundedReceiver<u32>) {
    while let Some(pid) = tabs.recv().await {
        let shared = shared.clone();
        tokio::spawn(async move { shared.separate_tab(pid).await });
    }
}

impl Shared {
    /// Puts an app into a scope of its own, so that running out of memory ends that app and not the session, and so that Doma can
    /// see and lower all of an app at once.
    pub async fn separate(&self, app: &str, pid: u32) {
        let name: String = app
            .chars()
            .map(|c| match c {
                'a'..='z' | 'A'..='Z' | '0'..='9' | '_' | '.' => c,
                _ => '_',
            })
            .take(100)
            .collect();
        let unit = format!("app-doma-{name}-{pid}.scope");
        self.put_into(&unit, app, pid, own_group().into_iter().collect())
            .await;
    }

    /// The same for what runs in a tab of Terminal. It isn't Terminal that has to be quick there, but everything beside it.
    ///
    /// Nothing ends with the group. It is gone once nobody is in it any more: `tmux`, and what was started with `nohup`, stay
    /// when the tab is closed.
    pub async fn separate_tab(&self, pid: u32) {
        let mut reader = doma_processes::Reader::default();
        let terminal = reader.process(pid as i32).map(|shell| shell.parent);
        let terminal = terminal.and_then(|pid| doma_processes::group(reader.proc(), pid));
        // Terminal may have its own group already, or be about to get it.
        let from = own_group().into_iter().chain(terminal).collect();
        let unit = format!("{TAB}{pid}.scope");
        self.put_into(&unit, "A tab of Terminal", pid, from).await;
    }

    /// The program runs already. What it has started before the scope was there stays where it was, so those are fetched afterwards,
    /// `from` these groups. What has gone into a group of its own meanwhile keeps it.
    async fn put_into(&self, unit: &str, what: &str, pid: u32, from: Vec<String>) {
        let Some(systemd) = &self.systemd else { return };
        let properties = [
            ("Description", Variant::from(what)),
            ("PIDs", Variant::from(vec![pid])),
            ("Slice", Variant::from("app.slice")),
            ("CollectMode", Variant::from("inactive-or-failed")),
            // Or systemd takes nobody in later.
            ("Delegate", Variant::from(true)),
            // If memory runs out, one page of a browser or one program of a build ends, and not all of them.
            ("OOMPolicy", Variant::from("continue")),
        ];
        let started = async {
            let mut done = systemd.receive_job_removed().await?;
            let job = systemd
                .start_transient_unit(unit, "fail", &properties, &[])
                .await?;
            while let Some(removed) = done.next().await {
                if removed.args()?.job == job {
                    break;
                }
            }
            Ok(())
        };
        if let Err(e) = within(PATIENCE, started).await {
            return tracing::debug!("{unit} doesn't start: {e}");
        }
        // Those may have started others meanwhile. What starts from now on is in the scope by itself.
        for _ in 0..5 {
            let from = from.clone();
            let looking = tokio::task::spawn_blocking(move || process::started_by(pid, &from));
            let left = looking.await.unwrap_or_default();
            if left.is_empty() {
                break;
            }
            let attached = systemd.attach_processes_to_unit(unit, "", &left);
            if let Err(e) = within(PATIENCE, attached).await {
                // If one of them has just ended, systemd takes none. The next look doesn't find that one any more.
                tracing::debug!("{left:?} don't get into {unit}: {e}");
            }
        }
    }
}

// ---- What stays after signing out ----

/// How long programs may take to end once their tab is closed.
const TABS_END_WITHIN: Duration = Duration::from_secs(1);

/// Where systemd's user manager has the groups of apps, next to the one of this session.
fn place() -> Option<PathBuf> {
    let group = own_group()?;
    let (person, _) = group.strip_prefix('/')?.rsplit_once('/')?;
    let user = rustix::process::getuid().as_raw();
    let place = format!("{person}/user@{user}.service/app.slice");
    Some(Path::new("/sys/fs/cgroup").join(place))
}

fn tabs(place: &Path) -> Vec<PathBuf> {
    let groups = std::fs::read_dir(place).into_iter().flatten().flatten();
    let tabs = groups.filter(|group| group.file_name().to_string_lossy().starts_with(TAB));
    tabs.map(|tab| tab.path())
        .filter(|tab| is_in_use(tab))
        .collect()
}

fn is_in_use(group: &Path) -> bool {
    let events = std::fs::read_to_string(group.join("cgroup.events"));
    events.is_ok_and(|events| events.lines().any(|line| line == "populated 1"))
}

/// When somebody signs out, systemd's user manager ends with the last session, and every group of its own with it. Programs that
/// were put into the background on purpose stay, as on any other computer. So if something from Terminal still runs after all
/// tabs are closed, a small program remains in this session until that has ended, too. It sleeps meanwhile.
///
/// `program` is this one, the session manager.
pub async fn stay_for_tabs(program: &Path, environment: &Environment) -> Result<()> {
    let Some(place) = place() else { return Ok(()) };
    let until = tokio::time::Instant::now() + TABS_END_WITHIN;
    let left = loop {
        let left = tabs(&place);
        if left.is_empty() {
            return Ok(());
        }
        if tokio::time::Instant::now() > until {
            break left;
        }
        tokio::time::sleep(TABS_END_WITHIN / 20).await;
    };
    tracing::info!(
        "{} tabs of Terminal have programs that go on after this session",
        left.len()
    );
    let mut arguments: Vec<OsString> = vec![STAYS.into()];
    arguments.extend(left.into_iter().map(OsString::from));
    process::start(&Program {
        path: program,
        arguments: &arguments,
        environment,
        folder: Path::new("/"),
        descriptors: &[],
        belongs_to_us: false,
        rank: Rank::Part,
    })?;
    Ok(())
}

/// What the program that [`stay_for_tabs`] leaves behind is started with.
pub const STAYS: &str = "--stay-for";

/// Waits until nobody is in these groups any more.
pub fn stay_for(groups: &[PathBuf]) -> Result<()> {
    // The one who started this ends, and its terminal with it.
    // SAFETY: nothing of this program runs when the signal comes.
    unsafe { libc::signal(libc::SIGHUP, libc::SIG_IGN) };
    let changes = inotify::init(inotify::CreateFlags::CLOEXEC)?;
    for group in groups {
        // It may just have gone.
        let events = group.join("cgroup.events");
        let _ = inotify::add_watch(&changes, events, inotify::WatchFlags::MODIFY);
    }
    let mut buffer = [std::mem::MaybeUninit::uninit(); 1024];
    let mut news = inotify::Reader::new(&changes, &mut buffer);
    while groups.iter().any(|group| is_in_use(group)) {
        news.next()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_small_computer_keeps_less_for_the_desktop() {
        let mb = |bytes: u64| bytes >> 20;
        // What the kernel says of 20 GB, 8 GB, 4 GB and 2 GB, of which it keeps some for itself.
        let of = [19_800, 7_700, 3_800, 1_900].map(|all| mb(protected(all << 20)));
        assert_eq!(of, [300, 300, 152, 76]);
    }
}
