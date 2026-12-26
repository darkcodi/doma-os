//! Asks Nix, at a distance (docs/PERFORMANCE.md, "The expensive neighbor").
//!
//! Working out a change takes a lot of memory and building takes a lot of time, so they are two programs: the first one
//! has ended, and its memory is free again, before the second one starts. The builds themselves happen in Nix's own
//! service, whose priority and memory are set by Doma's NixOS modules.
//!
//! In the helper, the first program also runs as a user without any rights. A lock file can name a folder on this
//! computer, and Nix copies such a folder into the store, where everyone can read it. As root that could be any folder.

use crate::error::{Error, Result};
use crate::flake::{self, Flake, SYSTEM};
use crate::places::{Places, Units};
use crate::program::{Finished, Job, plain, set_slice};
use crate::programs::{Programs, RELEASE};
use serde::Deserialize;
use serde_json::Value;
use std::collections::{HashMap, VecDeque};
use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// Where the program without rights sees the flake.
const SEEN_AS: &str = "/run/doma-evaluate";
/// Its folder for downloads. Cleared at every boot, like everything outside of persistent storage.
const CACHE: &str = "doma-evaluate";

/// The slice for everything that Nix does. It stands beside the ones of the system and of the people.
///
/// A weight only counts among neighbors. A unit in `system.slice` that is as lazy as can be still gets half of a
/// processor, because `system.slice` as a whole weighs as much as `user.slice`, where the desktop is. So the slice itself
/// has to be lazy. Nix's own service, which does the building, belongs here as well: `nix/modules/nix.nix`.
pub const SLICE: &str = "builds.slice";
/// As good as nothing while anyone else wants the processor or the disk.
const LAZY: [&str; 2] = ["CPUWeight=idle", "IOWeight=1"];

/// How to run Nix.
///
/// A program in a session, such as the profile service, uses the user's own service manager:
///
/// ```
/// use doma_activation_helper::{nix::Nix, places::{Places, Units}};
/// let nix = Nix::new(Places { units: Units::User, ..Places::default() });
/// ```
#[derive(Debug, Clone)]
pub struct Nix {
    pub places: Places,
    /// The most memory that working out a change may take, as systemd writes it. Beyond the budget of 1 GiB, so that
    /// a large profile is slow and not impossible.
    pub memory: String,
}

/// What Nix will build, worked out from a flake.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan(PathBuf);

/// How far a build has got.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Progress {
    pub text: String,
    /// 0 to 100, or `None` while nobody knows.
    pub percent: Option<u8>,
}

impl Nix {
    pub fn new(places: Places) -> Nix {
        Nix {
            places,
            memory: "2G".into(),
        }
    }

    /// Works out which system a flake leads to. Builds nothing.
    pub async fn evaluate(&self, flake: &Flake) -> Result<Plan> {
        self.work_out(flake, SYSTEM).await
    }

    /// The same for something else the Doma build offers for a profile, such as an image. `what` is an attribute path
    /// written by a programmer, never anything from a profile.
    pub async fn work_out(&self, flake: &Flake, what: &'static str) -> Result<Plan> {
        if let Some(source) = flake.source() {
            self.add(source).await?;
        }
        let apart = self.places.units == Units::System;
        let address = flake::address(if apart {
            Path::new(SEEN_AS)
        } else {
            flake.folder()
        })?;
        let mut arguments = common(&["eval", "--json"]);
        arguments.extend(
            [
                "--no-eval-cache",
                "--no-update-lock-file",
                "--no-write-lock-file",
            ]
            .map(OsString::from),
        );
        arguments.push(format!("{address}#{what}.drvPath").into());
        let mut environment = self.environment();
        let mut limits = self.limits();
        if apart {
            let seen = flake.folder().to_str().filter(|path| {
                // Both have a meaning in the list of folders below.
                !path.contains([':', ' ', '"', '\\', '\'', '%'])
            });
            let seen = seen.ok_or_else(|| {
                Error::failed(format!("Nix can't be given {}.", flake.folder().display()))
            })?;
            limits.extend(without_rights(seen));
            environment.retain(|(name, _)| name != "HOME");
            for name in ["HOME", "XDG_CACHE_HOME"] {
                environment.push((name.into(), format!("/var/cache/{CACHE}").into()));
            }
        }
        let job = Job {
            what: "evaluate",
            program: self.places.nix.join("nix"),
            arguments,
            environment,
            limits,
        };
        let finished = self.run(job, |_| {}).await?;
        if finished.out_of_memory {
            return Err(Error::build(format!(
                "Working out this version took more than {} of memory, so it was stopped. The running system is \
                 unchanged.",
                self.memory
            )));
        }
        if !finished.success {
            return Err(Error::build(format!(
                "This version couldn't be worked out. The running system is unchanged.\n\n{}",
                last_error(&finished.messages)
            )));
        }
        let plan: String = serde_json::from_slice(&finished.answer)
            .map_err(|_| Error::build("Nix didn't say what this version leads to."))?;
        let plan = self.places.in_store(Path::new(&plan))?;
        if plan.extension().is_none_or(|end| end != "drv") {
            return Err(Error::build(format!(
                "Nix answered with {}, which isn't a plan for a system.",
                plan.display()
            )));
        }
        Ok(Plan(plan))
    }

    /// Puts the source of a Doma build into the store, where the flake expects it.
    async fn add(&self, source: &Path) -> Result<()> {
        let mut arguments = common(&["store", "add", "--name", "source"]);
        arguments.push(source.into());
        let job = Job {
            what: "add",
            program: self.places.nix.join("nix"),
            arguments,
            environment: self.environment(),
            limits: self.limits(),
        };
        let finished = self.run(job, |_| {}).await?;
        match finished.success {
            true => Ok(()),
            false => Err(Error::build(format!(
                "The Doma build couldn't be put into the Nix store.\n\n{}",
                last_error(&finished.messages)
            ))),
        }
    }

    /// Builds what was worked out, or finds it on the disk. If someone is already building it, waits for that.
    ///
    /// `keep_at` becomes a link to the result. For as long as it is there, Nix doesn't clear the result away.
    pub async fn build(
        &self,
        plan: &Plan,
        keep_at: Option<&Path>,
        progress: impl FnMut(Progress),
    ) -> Result<PathBuf> {
        self.build_with(plan, None, keep_at, progress).await
    }

    /// The same, and `programs` can bring finished programs that nobody has signed. Only for a system that is going to run
    /// on this computer, see [`crate::programs`].
    pub(crate) async fn build_with(
        &self,
        plan: &Plan,
        programs: Option<&Programs>,
        keep_at: Option<&Path>,
        progress: impl FnMut(Progress),
    ) -> Result<PathBuf> {
        let mut target = OsString::from(&plan.0);
        target.push("^out");
        let answer = self.make(target, programs, keep_at, progress).await?;
        let answer = answer.map_err(|why| {
            Error::build(format!(
                "This version couldn't be built. The running system is unchanged.\n\n{why}"
            ))
        })?;

        #[derive(Deserialize)]
        struct Built {
            outputs: HashMap<String, PathBuf>,
        }
        let odd = || Error::build("Nix didn't say what it has built.");
        let built: Vec<Built> = serde_json::from_slice(&answer).map_err(|_| odd())?;
        let [built] = &built[..] else {
            return Err(odd());
        };
        // Some versions of Nix leave out the store's folder. `join` keeps a path that has it.
        let result = built.outputs.get("out").ok_or_else(odd)?;
        self.places.in_store(&self.places.store.join(result))
    }

    /// Downloads a path of the store that a package cache has, or finds it on the disk. `keep_at` is the same as for
    /// [`build`](Nix::build).
    pub async fn fetch(
        &self,
        path: &Path,
        keep_at: Option<&Path>,
        progress: impl FnMut(Progress),
    ) -> Result<PathBuf> {
        let path = self.places.in_store(path)?;
        match self
            .make(path.clone().into(), None, keep_at, progress)
            .await?
        {
            Ok(_) => Ok(path),
            Err(why) => Err(Error::build(why)),
        }
    }

    /// Runs `nix build`. Returns its answer, or why it failed.
    async fn make(
        &self,
        target: OsString,
        programs: Option<&Programs>,
        keep_at: Option<&Path>,
        mut progress: impl FnMut(Progress),
    ) -> Result<std::result::Result<Vec<u8>, String>> {
        let mut arguments = common(&["build", "--json", "--log-format", "internal-json"]);
        match keep_at {
            Some(link) => arguments.extend(["--out-link".into(), link.into()]),
            None => arguments.push("--no-link".into()),
        }
        if let Some(programs) = programs {
            arguments.extend(["--extra-substituters".into(), programs.addresses().into()]);
        }
        arguments.push(target);
        let mut once = async |arguments| {
            let job = Job {
                what: "build",
                program: self.places.nix.join("nix"),
                arguments,
                environment: self.environment(),
                limits: self.limits(),
            };
            let mut watch = Watch::default();
            let finished = self.run(job, |line| {
                if let Some(now) = watch.line(line) {
                    progress(now);
                }
            });
            finished.await.map(|finished| (finished, watch))
        };
        let (mut finished, mut watch) = once(arguments.clone()).await?;
        // GitHub is in trouble, or has heard enough questions for now. Nix gives up then, although it could compile. With
        // `--fallback` it goes on. That isn't there from the start, because it counts for every cache: after a moment
        // without a network, a browser would be compiled as well.
        if !finished.success && watch.errors.iter().any(|error| error.contains(RELEASE)) {
            arguments.insert(2, "--fallback".into());
            (finished, watch) = once(arguments).await?;
        }
        Ok(match finished.success {
            true => Ok(finished.answer),
            false => Err(watch.what_went_wrong(&finished)),
        })
    }

    /// Frees the space of everything that no generation, no prepared system and no running program needs.
    pub async fn clear_away(&self) -> Result<()> {
        let job = Job {
            what: "clear-away",
            program: self.places.nix.join("nix"),
            arguments: common(&["store", "gc"]),
            environment: self.environment(),
            limits: self.limits(),
        };
        let finished = self.run(job, |_| {}).await?;
        match finished.success {
            true => Ok(()),
            false => Err(Error::failed(format!(
                "Unused files couldn't be cleared away.\n\n{}",
                last_error(&finished.messages)
            ))),
        }
    }

    async fn run(&self, job: Job, line: impl FnMut(&str)) -> Result<Finished> {
        // Doma's NixOS modules can say the same about the slice. But this library also runs where they don't, such as on
        // a computer that Doma is developed on. Without it, Nix still works, only less politely.
        if let Err(error) = set_slice(&self.places, SLICE, &LAZY).await {
            tracing::warn!("{error}");
        }
        job.run(&self.places, line).await
    }

    /// Settings of the unit that every run of Nix gets.
    fn limits(&self) -> Vec<String> {
        // Lazy among what else Nix does, too: whoever waits for a build shouldn't wait for something else.
        let mut limits: Vec<String> = LAZY.map(String::from).into();
        limits.extend([
            format!("Slice={SLICE}"),
            "Nice=19".into(),
            "MemorySwapMax=0".into(),
            format!("MemoryMax={}", self.memory),
        ]);
        limits
    }

    fn environment(&self) -> Vec<(String, OsString)> {
        // Nix's service does the building, also for root. Otherwise the builds would count as the helper's.
        let mut environment = vec![("NIX_REMOTE".to_owned(), OsString::from("daemon"))];
        let path = std::env::var_os("PATH").unwrap_or_else(|| self.places.nix.clone().into());
        environment.push(("PATH".into(), path));
        for name in [
            "HOME",
            "NIX_SSL_CERT_FILE",
            "http_proxy",
            "https_proxy",
            "ftp_proxy",
            "all_proxy",
            "no_proxy",
            "SSH_AUTH_SOCK",
        ] {
            if let Some(value) = std::env::var_os(name) {
                environment.push((name.into(), value));
            }
        }
        environment
    }
}

/// `nix` with a command, and with everything switched off that could make the result depend on this computer.
fn common(command: &[&str]) -> Vec<OsString> {
    let settings = [
        "--extra-experimental-features",
        "nix-command flakes",
        "--option",
        "flake-registry",
        "",
        "--no-accept-flake-config",
    ];
    let words = command.iter().copied().chain(settings);
    words.map(OsString::from).collect()
}

/// A user that exists only while the unit runs, sees no home folder, and can write nothing but its cache.
fn without_rights(flake: &str) -> Vec<String> {
    let mut settings: Vec<String> = [
        "DynamicUser=yes",
        "User=doma-evaluate",
        "ProtectHome=yes",
        "InaccessiblePaths=-/persistent",
        "PrivateDevices=yes",
        "ProtectKernelTunables=yes",
        "ProtectKernelModules=yes",
        "ProtectKernelLogs=yes",
        "ProtectControlGroups=yes",
        "ProtectClock=yes",
        "ProtectHostname=yes",
        "ProtectProc=invisible",
        "RestrictNamespaces=yes",
        "RestrictRealtime=yes",
        "RestrictAddressFamilies=AF_UNIX AF_INET AF_INET6 AF_NETLINK",
        "LockPersonality=yes",
        "SystemCallArchitectures=native",
        "CapabilityBoundingSet=",
        "UMask=0077",
        "TasksMax=256",
        // Downloads can take long. Longer than this, something hangs.
        "RuntimeMaxSec=2h",
    ]
    .map(String::from)
    .into();
    settings.push(format!("CacheDirectory={CACHE}"));
    settings.push(format!("BindReadOnlyPaths={flake}:{SEEN_AS}"));
    settings
}

/// The last error among Nix's messages, without the trace that leads to it.
fn last_error(messages: &[String]) -> String {
    let start = messages
        .iter()
        .rposition(|line| plain(line).trim_start().starts_with("error:"));
    let lines: Vec<String> = messages[start.unwrap_or(0)..]
        .iter()
        .take(12)
        .map(|line| plain(line).trim().to_owned())
        .filter(|line| !line.is_empty())
        .collect();
    let text = lines.join("\n");
    text.strip_prefix("error:")
        .unwrap_or(&text)
        .trim()
        .to_owned()
}

/// Follows Nix's messages during a build. They are lines of JSON, one for each thing that starts, moves on or ends.
/// Their numbers are the ones of Nix's `logging.hh`.
#[derive(Default)]
struct Watch {
    /// Builds and downloads together: what is done and what is expected, by the number of the counter.
    counters: HashMap<u64, (u64, u64)>,
    text: String,
    percent: Option<u8>,
    errors: Vec<String>,
    /// The last lines that the builds wrote.
    log: VecDeque<String>,
}

const START_DOWNLOAD: u64 = 100;
const START_BUILD: u64 = 105;
const LOG_LINE: u64 = 101;
const COUNTER: u64 = 105;
const ALL_DOWNLOADS: u64 = 103;
const ALL_BUILDS: u64 = 104;

impl Watch {
    /// Takes one line, and returns what to show if that has changed.
    fn line(&mut self, line: &str) -> Option<Progress> {
        let message: Value = serde_json::from_str(line.strip_prefix("@nix ")?).ok()?;
        let number = |value: &Value| value.as_u64();
        let kind = number(&message["type"]);
        let fields = &message["fields"];
        let before = (self.text.clone(), self.percent);
        match message["action"].as_str()? {
            "start" => match kind? {
                START_BUILD => self.text = format!("Building {}", name_of(fields[0].as_str()?)?),
                START_DOWNLOAD => {
                    self.text = format!("Downloading {}", name_of(fields[0].as_str()?)?);
                }
                ALL_BUILDS | ALL_DOWNLOADS => {
                    self.counters.insert(number(&message["id"])?, (0, 0));
                }
                _ => {}
            },
            "result" => match kind? {
                COUNTER => {
                    let counter = self.counters.get_mut(&number(&message["id"])?)?;
                    *counter = (number(&fields[0])?, number(&fields[1])?);
                    let (done, all) =
                        self.counters
                            .values()
                            .fold((0u64, 0u64), |(done, all), counter| {
                                (
                                    done.saturating_add(counter.0),
                                    all.saturating_add(counter.1),
                                )
                            });
                    // Nix finds more to do while it works. What is shown never goes back because of that.
                    let share =
                        (all > 0).then(|| (done.min(all) as u128 * 100 / all as u128) as u8);
                    self.percent = self.percent.max(share);
                }
                LOG_LINE => {
                    if self.log.len() == 10 {
                        self.log.pop_front();
                    }
                    self.log.push_back(plain(fields[0].as_str()?));
                }
                _ => {}
            },
            // What Nix's service says comes with the same level, whether it is an error or only a warning.
            "msg" if plain(message["msg"].as_str()?).starts_with("error:") => {
                let text = message["raw_msg"].as_str().or(message["msg"].as_str())?;
                let text = plain(text);
                let text = text.trim().strip_prefix("error:").unwrap_or(&text).trim();
                if self.errors.len() < 20 {
                    self.errors.push(text.to_owned());
                }
            }
            _ => {}
        }
        let changed = before != (self.text.clone(), self.percent) && !self.text.is_empty();
        changed.then(|| Progress {
            text: self.text.clone(),
            percent: self.percent,
        })
    }

    fn what_went_wrong(&self, finished: &Finished) -> String {
        let mut parts = Vec::new();
        // The first one is the cause. The others say that something else couldn't go on without it.
        match self.errors.first() {
            Some(error) => parts.push(error.clone()),
            None => {
                let other: Vec<String> = finished
                    .messages
                    .iter()
                    .filter(|line| !line.starts_with("@nix "))
                    .cloned()
                    .collect();
                if !other.is_empty() {
                    parts.push(last_error(&other));
                }
            }
        }
        if !self.log.is_empty() {
            parts.push(Vec::from(self.log.clone()).join("\n"));
        }
        parts.join("\n\n")
    }
}

/// `/nix/store/<hash>-blender-4.3.2.drv` is about `blender`.
fn name_of(path: &str) -> Option<&str> {
    let name = path.rsplit('/').next()?.get(33..)?;
    let name = name.strip_suffix(".drv").unwrap_or(name);
    // A version starts after the first dash that no letter follows, as Nix sees it.
    let bytes = name.as_bytes();
    let version = (1..bytes.len())
        .find(|&at| bytes[at - 1] == b'-' && !bytes[at].is_ascii_alphabetic())
        .map_or(name, |at| &name[..at - 1]);
    (!version.is_empty()).then_some(version)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What Nix 2.36 writes for a build of one thing, recorded in a container and shortened.
    const BUILD: &str = r#"@nix {"action":"start","id":1,"level":6,"parent":0,"text":"querying info about missing paths","type":0}
@nix {"action":"stop","id":1}
@nix {"action":"msg","level":3,"msg":"this derivation will be built:"}
@nix {"action":"start","id":2,"level":0,"parent":0,"text":"","type":102}
@nix {"action":"start","id":3,"level":0,"parent":0,"text":"","type":104}
@nix {"action":"start","id":4,"level":0,"parent":0,"text":"","type":103}
@nix {"action":"result","fields":[0,0,0,0],"id":3,"type":105}
@nix {"action":"result","fields":[101,0],"id":2,"type":106}
@nix {"action":"result","fields":[0,2,0,0],"id":3,"type":105}
@nix {"action":"result","fields":[0,2,0,0],"id":4,"type":105}
@nix {"action":"start","fields":["/nix/store/22frcg7gw20ixnxq1aa8mp41swhn8vyb-blender-4.3.2","https://cache.nixos.org","local"],"id":5,"level":3,"parent":0,"text":"","type":100}
@nix {"action":"result","fields":[2,2,0,0],"id":4,"type":105}
@nix {"action":"start","fields":["/nix/store/22frcg7gw20ixnxq1aa8mp41swhn8vyb-nixos-system-desktop-26.11.drv","",1,1],"id":6,"level":3,"parent":0,"text":"building","type":105}
@nix {"action":"result","fields":["step one"],"id":6,"type":101}
@nix {"action":"result","fields":[1,2,0,0],"id":3,"type":105}
@nix {"action":"result","fields":[1,4,0,0],"id":3,"type":105}"#;

    #[test]
    fn progress_in_plain_words() {
        let mut watch = Watch::default();
        let shown: Vec<_> = BUILD
            .lines()
            .filter_map(|line| watch.line(line))
            .map(|now| (now.text, now.percent))
            .collect();
        let line = |text: &str, percent| (text.to_owned(), Some(percent));
        assert_eq!(
            shown,
            [
                line("Downloading blender", 0),
                line("Downloading blender", 50),
                line("Building nixos-system-desktop", 50),
                line("Building nixos-system-desktop", 75),
            ]
        );
    }

    #[test]
    fn a_failed_build_says_why_and_shows_its_last_lines() {
        let mut watch = Watch::default();
        for line in [
            r#"@nix {"action":"msg","level":0,"msg":"\u001b[35;1mwarning:\u001b[0m unable to download 'https://cache.nixos.org/nix-cache-info'"}"#,
            r#"@nix {"action":"msg","level":0,"msg":"disabling binary cache 'https://cache.nixos.org' for 60 seconds"}"#,
            r#"@nix {"action":"result","fields":["cc: \u001b[31mnot found\u001b[0m"],"id":6,"type":101}"#,
            r#"@nix {"action":"msg","column":null,"level":0,"msg":"\u001b[31;1merror:\u001b[0m Cannot build","raw_msg":"Cannot build 'x.drv'.\nReason: \u001b[31;1mbuilder failed with exit code 3\u001b[0m."}"#,
            r#"@nix {"action":"msg","level":0,"msg":"error: Cannot build 'y.drv'. Reason: 1 dependency failed."}"#,
        ] {
            watch.line(line);
        }
        let finished = Finished {
            success: false,
            answer: vec![],
            messages: vec![],
            out_of_memory: false,
        };
        assert_eq!(
            watch.what_went_wrong(&finished),
            "Cannot build 'x.drv'.\nReason: builder failed with exit code 3.\n\ncc: not found"
        );
    }

    #[test]
    fn strange_messages_are_ignored() {
        let mut watch = Watch::default();
        for line in [
            "",
            "@nix ",
            "@nix []",
            "@nix {}",
            "@nix {\"action\":\"start\",\"type\":105}",
            "@nix {\"action\":\"start\",\"type\":105,\"fields\":[\"é\"]}",
            "@nix {\"action\":\"result\",\"type\":105,\"id\":9,\"fields\":[1,2]}",
            "@nix {\"action\":\"result\",\"type\":101,\"fields\":[1]}",
            "a line of text",
        ] {
            assert_eq!(watch.line(line), None, "{line}");
        }
    }

    #[test]
    fn huge_counts_dont_overflow() {
        let mut watch = Watch {
            text: "Building x".into(),
            ..Watch::default()
        };
        watch.line(r#"@nix {"action":"start","id":3,"type":104}"#);
        watch.line(r#"@nix {"action":"start","id":4,"type":103}"#);
        let huge = u64::MAX;
        for id in [3, 4] {
            watch.line(&format!(
                r#"@nix {{"action":"result","fields":[{huge},{huge}],"id":{id},"type":105}}"#
            ));
        }
        assert_eq!(watch.percent, Some(100));
    }

    #[test]
    fn names_without_hash_and_version() {
        let hash = "22frcg7gw20ixnxq1aa8mp41swhn8vyb";
        for (path, name) in [
            ("blender-4.3.2.drv", Some("blender")),
            ("gtk+3-3.24", Some("gtk+3")),
            (
                "unit-doma-folder-helper.service.drv",
                Some("unit-doma-folder-helper.service"),
            ),
            ("x", Some("x")),
        ] {
            assert_eq!(name_of(&format!("/nix/store/{hash}-{path}")), name);
        }
        assert_eq!(name_of("short"), None);
        assert_eq!(name_of(""), None);
    }

    #[test]
    fn the_last_error_without_its_trace() {
        let messages: Vec<String> = [
            "warning: something",
            "error:",
            "       … while calling the 'throw' builtin",
            "       error: attribute 'blendr' missing",
            "       at /nix/store/x:1:1:",
        ]
        .map(String::from)
        .into();
        assert_eq!(
            last_error(&messages),
            "attribute 'blendr' missing\nat /nix/store/x:1:1:"
        );
        assert_eq!(last_error(&[]), "");
        assert_eq!(last_error(&["just text".into()]), "just text");
    }

    #[test]
    fn working_out_a_change_has_no_rights_and_a_limit() {
        let nix = Nix::new(Places::default());
        let limits = [
            nix.limits(),
            without_rights("/var/lib/doma/activation/work/1"),
        ]
        .concat();
        for needed in [
            "Slice=builds.slice",
            "MemoryMax=2G",
            "CPUWeight=idle",
            "IOWeight=1",
            "Nice=19",
            "DynamicUser=yes",
            "ProtectHome=yes",
            "CapabilityBoundingSet=",
            "BindReadOnlyPaths=/var/lib/doma/activation/work/1:/run/doma-evaluate",
        ] {
            assert!(limits.iter().any(|limit| limit == needed), "{needed}");
        }
    }
}
