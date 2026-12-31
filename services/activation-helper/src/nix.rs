//! Asks Nix, at a distance (docs/PERFORMANCE.md, "The expensive neighbor").
//!
//! Working out a change takes a lot of memory and building takes a lot of time, so they are two programs: the first one
//! has ended, and its memory is free again, before the second one starts. The builds themselves happen in Nix's own
//! service, whose priority and memory are set by Doma's NixOS modules.
//!
//! In the helper, the first program also runs as a user without any rights. A lock file can name a folder on this
//! computer, and Nix copies such a folder into the store, where everyone can read it. As root that could be any folder.

use crate::error::{Error, Result};
use crate::finished::{Archives, Known, Listed, refusal};
use crate::flake::{self, Flake, SYSTEM};
use crate::places::{Places, Units};
use crate::program::{Finished, Job, plain, set_slice};
use crate::programs::{Offer, Programs, RELEASE};
use serde::Deserialize;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::ffi::OsString;
use std::path::{Path, PathBuf};

mod folder;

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
pub struct Plan {
    path: PathBuf,
    /// Doma's own programs in it. `None` if the source says nothing about them, as in an older version, or in a fork that
    /// offers none.
    listed: Option<Listed>,
    /// Complete Cargo program sets have their own fixed-output downloads.
    artifacts: Option<Archives>,
    set: Option<SetPlan>,
}

impl Plan {
    /// The set of apps for this system, if [`Nix::evaluate_with_apps`] has worked it out. `None` as well for a Doma build
    /// that has all apps in the system.
    pub fn set(&self) -> Option<&SetPlan> {
        self.set.as_ref()
    }
}

/// What Nix will put together for a set of apps: a folder of links to everything that they bring.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SetPlan {
    path: PathBuf,
    /// Who has worked it out, and from which list of apps. `None` if it came along with a system.
    origin: Option<(PathBuf, String)>,
}

/// One run of `nix build`.
#[derive(Default)]
struct Order<'a> {
    targets: Vec<OsString>,
    options: Vec<OsString>,
    /// Finished programs of a fork.
    programs: Option<&'a Programs>,
    keep_at: Option<&'a Path>,
    /// Compiles what a cache with finished programs has, if that can't be reached.
    or_compile: bool,
    /// The separate run for Doma’s own programs, before building the system.
    doma: bool,
    /// Somebody has clicked and waits for exactly this.
    awaited: bool,
}

/// How far a build has got.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Progress {
    pub text: String,
    /// 0 to 100, or `None` while nobody knows.
    pub percent: Option<u8>,
    /// What this run has downloaded up to now, in bytes.
    pub downloaded: u64,
    /// Size of the download announced for this run, if Nix gave one.
    pub download_size: Option<u64>,
    /// A fresh attempt can have a different set of missing packages than the dry run.
    pub retried: bool,
}

impl Progress {
    /// Keep downloads in bytes even if Nix also reports a percentage by number of paths.
    /// A trial may know the size of the whole update. The helper sees one run at a time.
    pub fn for_update(mut self, before: u64, total: Option<u64>) -> Self {
        if !self.text.starts_with("Downloading") {
            return self;
        }
        let done = before.saturating_add(self.downloaded);
        let size = |bytes: u64| match bytes {
            ..1000 => format!("{bytes} B"),
            1000..1_000_000 => format!("{} KB", bytes / 1000),
            1_000_000..1_000_000_000 => format!("{} MB", bytes / 1_000_000),
            _ => format!("{:.1} GB", bytes as f64 / 1e9),
        };
        let mut text = match total.filter(|all| *all > 0 && done <= *all) {
            Some(all) => {
                self.percent = Some((u128::from(done) * 100 / u128::from(all)) as u8);
                format!("Downloading, {} of {}", size(done), size(all))
            }
            None => {
                self.percent = None;
                format!("Downloading, {} downloaded", size(done))
            }
        };
        if self.text.starts_with("Downloading ") {
            text.push_str(". ");
            text.push_str(&self.text);
        }
        self.text = text;
        self
    }
}

impl Nix {
    pub fn new(places: Places) -> Nix {
        Nix {
            places,
            memory: "2G".into(),
        }
    }

    /// Works out which system a flake leads to. Builds nothing.
    ///
    /// The set of apps that belongs to it isn't looked at, unless it is a part of the system. So an app that can't be had
    /// doesn't keep anybody from having the system.
    pub async fn evaluate(&self, flake: &Flake) -> Result<Plan> {
        self.work_out(flake, SYSTEM).await
    }

    /// The same together with the set of its apps, for [`Plan::set`]. An app that isn't there is an error here.
    pub async fn evaluate_with_apps(&self, flake: &Flake) -> Result<Plan> {
        self.ask_flake(flake, SYSTEM, true).await
    }

    /// The same for something else the Doma build offers for a profile, such as an image. `what` is an attribute path
    /// written by a programmer, never anything from a profile.
    pub async fn work_out(&self, flake: &Flake, what: &'static str) -> Result<Plan> {
        self.ask_flake(flake, what, false).await
    }

    async fn ask_flake(&self, flake: &Flake, what: &'static str, with_set: bool) -> Result<Plan> {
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
        if flake.folder().join(flake::SERVER).exists() {
            // Even an input that uses import-from-derivation must not start
            // a local build before the server has been asked.
            arguments.extend(["--option", "allow-import-from-derivation", "false"].map(Into::into));
        }
        arguments.extend(
            [
                "--no-eval-cache",
                "--no-update-lock-file",
                "--no-write-lock-file",
            ]
            .map(OsString::from),
        );
        // A whole system also says which of Doma's programs are in it, and what its source says about them.
        let target = match what.split_once(".config.") {
            Some((configuration, rest)) => {
                let set = match with_set {
                    true => " set = it.config.doma.apps.set.drvPath or null;",
                    false => "",
                };
                arguments.push("--apply".into());
                arguments.push(
                    format!(
                        "it: {{ plan = it.config.{rest}.drvPath; listed = it.config.doma.finished or null; \
                         artifacts = it.config.doma.artifacts or null;{set} }}"
                    )
                    .into(),
                );
                configuration.to_owned()
            }
            None => format!("{what}.drvPath"),
        };
        arguments.push(format!("{address}#{target}").into());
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
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Answer {
            Package(PathBuf),
            System {
                plan: PathBuf,
                listed: Option<Listed>,
                artifacts: Option<Archives>,
                set: Option<PathBuf>,
            },
        }
        let (plan, listed, artifacts, set) = match serde_json::from_slice(&finished.answer) {
            Ok(Answer::Package(plan)) => (plan, None, None, None),
            Ok(Answer::System {
                plan,
                listed,
                artifacts,
                set,
            }) => (plan, listed, artifacts, set),
            Err(_) => {
                return Err(Error::build("Nix didn't say what this version leads to."));
            }
        };
        let path = self.plan_at(&plan)?;
        if let Some(artifacts) = &artifacts {
            if listed.is_some() {
                return Err(Error::build(
                    "This version lists two different sets of Doma programs.",
                ));
            }
            artifacts.check(&self.places)?;
        }
        if let Some(listed) = &listed {
            listed.check(&self.places)?;
        }
        let set = set.map(|set| self.plan_at(&set)).transpose()?;
        let set = set.map(|path| SetPlan { path, origin: None });
        Ok(Plan {
            path,
            listed,
            artifacts,
            set,
        })
    }

    /// Checks the path of a plan that Nix has answered with.
    fn plan_at(&self, plan: &Path) -> Result<PathBuf> {
        let path = self.places.in_store(plan)?;
        match path.extension().is_some_and(|end| end == "drv") {
            true => Ok(path),
            false => Err(Error::build(format!(
                "Nix answered with {}, which isn't a plan.",
                path.display()
            ))),
        }
    }

    /// Works out the set of apps for one system. Builds nothing.
    ///
    /// `maker` is the file in the store that `doma/make-apps.nix` of that system leads to, and `apps` has every app of the
    /// profile, in any order: the maker leaves out those that are a part of its system. It needs no flake and no network.
    ///
    /// `known` is a set that is there, best the one in use. What it says about its apps isn't worked out again, which takes most
    /// of the time. The result is the same with any set or none, also with one that the maker can't use.
    ///
    /// The error is what Nix says and nothing around it, such as the sentence about a name that nixpkgs doesn't have.
    pub async fn work_out_set(
        &self,
        maker: &Path,
        apps: &[String],
        known: Option<&Path>,
    ) -> Result<SetPlan> {
        let maker = self.places.in_store(maker)?;
        let known = known.map(|set| self.places.in_store(set)).transpose()?;
        let apps: BTreeSet<&String> = apps.iter().collect();
        let apps =
            serde_json::to_string(&apps).map_err(|error| Error::failed(error.to_string()))?;
        self.ask_maker(maker, apps, known).await
    }

    async fn ask_maker(
        &self,
        maker: PathBuf,
        apps: String,
        known: Option<PathBuf>,
    ) -> Result<SetPlan> {
        let mut arguments = common(&["eval", "--json"]);
        arguments.push("--file".into());
        arguments.push(maker.clone().into());
        // It stays a text for Nix, whatever is in it.
        arguments.extend(["--argstr".into(), "apps".into(), apps.clone().into()]);
        if let Some(set) = known {
            // Nix leaves out what an older maker has no use for.
            arguments.extend(["--argstr".into(), "known".into(), set.into()]);
        }
        arguments.push("drvPath".into());
        let job = Job {
            what: "evaluate",
            program: self.places.nix.join("nix"),
            arguments,
            environment: self.environment(),
            limits: self.limits_for(true),
        };
        let finished = self.run(job, |_| {}).await?;
        if finished.out_of_memory {
            return Err(Error::build(format!(
                "Working out the apps took more than {} of memory, so it was stopped.",
                self.memory
            )));
        }
        if !finished.success {
            return Err(Error::build(last_error(&finished.messages)));
        }
        let plan: PathBuf = serde_json::from_slice(&finished.answer)
            .map_err(|_| Error::build("Nix didn't say what these apps lead to."))?;
        Ok(SetPlan {
            path: self.plan_at(&plan)?,
            origin: Some((maker, apps)),
        })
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
        self.build_with(plan, &Offer::Folder, keep_at, progress)
            .await
    }

    /// The same, and `offer` can bring finished programs that nobody has signed, or keep Doma from being compiled. Only for a
    /// system that is going to run on this computer, see [`crate::programs`].
    pub(crate) async fn build_with(
        &self,
        plan: &Plan,
        offer: &Offer,
        keep_at: Option<&Path>,
        mut progress: impl FnMut(Progress),
    ) -> Result<PathBuf> {
        if plan.artifacts.as_ref().is_some_and(Archives::is_empty) {
            // Folder assemblies require the separate guarded build, including the app set.
            return Err(Error::build(
                "This Doma folder needs programs from the build server.",
            ));
        }
        // Before anything is made with them.
        let mut received = 0;
        let mut retried = false;
        let programs = offer.programs();
        let compile = plan.artifacts.is_some() || offer.may_compile(plan.listed.as_ref());
        let there = self
            .get_programs(plan, programs, compile, |now| {
                received = now.downloaded;
                retried |= now.retried;
                progress(now);
            })
            .await?;
        // Some of them only make parts of a system, and those can be here without them.
        if !compile && !(there && plan.listed.is_some()) && self.would_compile(plan).await? {
            return Err(Listed::gone());
        }
        // The patch is part of the chosen source. Only its base needs Doma's unsigned
        // caches. Nothing in them can stand in for local assembly or its tools.
        let assembled =
            plan.artifacts.is_some() || plan.listed.as_ref().is_some_and(Listed::patched);
        let mut order = Order {
            targets: vec![out_of(&plan.path)],
            programs,
            keep_at,
            or_compile: !assembled,
            ..Order::default()
        };
        if assembled {
            order.programs = None;
            order.options = vec![
                "--option".into(),
                "substituters".into(),
                self.signed_caches().await?.into(),
            ];
        }
        let (finished, watch) = self
            .make(order, |mut now| {
                now.retried |= retried;
                now.downloaded = now.downloaded.saturating_add(received);
                now.download_size = now.download_size.map(|all| all.saturating_add(received));
                progress(now);
            })
            .await?;
        if !finished.success {
            return Err(couldnt_build(&watch.what_went_wrong(&finished)));
        }
        if let Some(listed) = &plan.listed
            && let Err(error) = self.compare(listed, &watch.downloads, keep_at).await
        {
            return Err(error);
        }
        self.built(&finished.answer)
    }

    /// Gets everything that a set of apps needs, puts the set together, and returns it. `keep_at` is the same as for
    /// [`build`](Nix::build).
    ///
    /// Nobody compares the apps with a list, as Doma's own programs are. So nothing comes from a cache that doesn't sign what
    /// it has.
    pub async fn build_set(
        &self,
        plan: &SetPlan,
        keep_at: Option<&Path>,
        mut progress: impl FnMut(Progress),
    ) -> Result<PathBuf> {
        let caches = self.other_caches(true).await?;
        let done = self.put_together(plan, &caches, keep_at, &mut progress);
        let done = done.await;
        match (&done, &plan.origin) {
            // Nothing keeps a plan, so it can have been cleared away since it was worked out.
            (Err(_), Some((maker, apps))) if !plan.path.exists() => {
                let plan = self.ask_maker(maker.clone(), apps.clone(), None).await?;
                self.put_together(&plan, &caches, keep_at, progress).await
            }
            _ => done,
        }
    }

    async fn put_together(
        &self,
        plan: &SetPlan,
        caches: &str,
        keep_at: Option<&Path>,
        progress: impl FnMut(Progress),
    ) -> Result<PathBuf> {
        let order = Order {
            targets: vec![out_of(&plan.path)],
            options: vec!["--option".into(), "substituters".into(), caches.into()],
            keep_at,
            awaited: true,
            ..Order::default()
        };
        let (finished, watch) = self.make(order, progress).await?;
        match finished.success {
            true => self.built(&finished.answer),
            false => Err(Error::build(watch.what_went_wrong(&finished))),
        }
    }

    /// Reads which path has come out of a build.
    fn built(&self, answer: &[u8]) -> Result<PathBuf> {
        #[derive(Deserialize)]
        struct Built {
            outputs: HashMap<String, PathBuf>,
        }
        let odd = || Error::build("Nix didn't say what it has built.");
        let built: Vec<Built> = serde_json::from_slice(answer).map_err(|_| odd())?;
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
        let order = Order {
            targets: vec![path.clone().into()],
            keep_at,
            or_compile: true,
            ..Order::default()
        };
        let (finished, watch) = self.make(order, progress).await?;
        match finished.success {
            true => Ok(path),
            false => Err(Error::build(watch.what_went_wrong(&finished))),
        }
    }

    /// How much has to be downloaded for a plan and the set of apps that belongs to it, in bytes. Asks the package caches,
    /// and downloads nothing. What Nix has asked once, it remembers for the download. `None` if nobody can say.
    pub async fn download_size(&self, plan: &Plan) -> Option<u64> {
        let set = plan.set.iter().map(|set| &set.path);
        let mut options = vec!["--dry-run".into()];
        if plan.artifacts.is_some() {
            options.extend([
                "--option".into(),
                "substituters".into(),
                self.signed_caches().await.ok()?.into(),
            ]);
        }
        let order = Order {
            targets: [&plan.path]
                .into_iter()
                .chain(set)
                .map(|path| out_of(path))
                .collect(),
            options,
            ..Order::default()
        };
        let (finished, watch) = self.make(order, |_| {}).await.ok()?;
        finished.success.then(|| {
            let archives = match &plan.artifacts {
                Some(archives) => archives.bytes(),
                None => plan.listed.as_ref().map_or(0, Listed::archive_bytes),
            };
            watch.expected().saturating_add(archives)
        })
    }

    /// Downloads Doma's own programs for a system, and never compiles them. Returns whether they are there now. If not,
    /// [`build`](Nix::build) would compile Doma, and that is for the owner to decide.
    ///
    /// Without a word about them in the source, nobody can tell, and the answer is that they are there.
    pub async fn download_programs(
        &self,
        plan: &Plan,
        progress: impl FnMut(Progress),
    ) -> Result<bool> {
        self.get_programs(plan, None, false, progress).await
    }

    /// Gets Doma's own programs for a system, and compares them with what the source says.
    async fn get_programs(
        &self,
        plan: &Plan,
        programs: Option<&Programs>,
        compile: bool,
        progress: impl FnMut(Progress),
    ) -> Result<bool> {
        let Some(listed) = &plan.listed else {
            return Ok(true);
        };
        // A patch can only be applied to its checked base. A missing base cannot
        // be repaired by compiling a replacement, even on a second attempt.
        let compile = compile && !listed.patched();
        let missing = || {
            if listed.patched() {
                Err(Listed::missing_base())
            } else {
                Ok(false)
            }
        };
        let order = |options: Vec<OsString>| Order {
            targets: listed.targets().collect(),
            options,
            programs: programs.filter(|_| listed.names_all()),
            or_compile: compile,
            doma: true,
            ..Order::default()
        };
        let mut options = Vec::new();
        if !listed.names_all() {
            // Nobody could tell a wrong one, so they don't come from there at all.
            options = ["--option".into(), "substituters".into()].into();
            options.push(self.other_caches(false).await?.into());
        }
        if !compile {
            // Otherwise the tools for compiling would be downloaded before anybody notices.
            let look = [&options[..], &["--dry-run".into()]].concat();
            let (finished, watch) = self.make(order(look), |_| {}).await?;
            if !finished.success {
                return Err(couldnt_build(&watch.what_went_wrong(&finished)));
            }
            if watch.would_build {
                return missing();
            }
            options.extend(["--max-jobs".into(), "0".into()]);
        }
        let (finished, watch) = self.make(order(options), progress).await?;
        if !finished.success {
            if !compile && watch.errors.iter().any(|error| error.contains("max-jobs")) {
                return missing();
            }
            return Err(couldnt_build(&watch.what_went_wrong(&finished)));
        }
        self.compare(listed, &watch.downloads, None).await?;
        Ok(true)
    }

    /// Whether Nix has to make one of Doma's programs for this system. If the source names none, anything counts.
    async fn would_compile(&self, plan: &Plan) -> Result<bool> {
        let order = Order {
            targets: vec![out_of(&plan.path)],
            options: vec!["--dry-run".into()],
            ..Order::default()
        };
        let (finished, watch) = self.make(order, |_| {}).await?;
        if !finished.success {
            return Err(couldnt_build(&watch.what_went_wrong(&finished)));
        }
        Ok(match &plan.listed {
            Some(listed) => listed.needs().any(|(plan, _)| watch.builds.contains(plan)),
            None => watch.would_build,
        })
    }

    async fn signed_caches(&self) -> Result<String> {
        Ok(self
            .other_caches(false)
            .await?
            .split_whitespace()
            .filter(|cache| !cache.contains("trusted="))
            .collect::<Vec<_>>()
            .join(" "))
    }

    /// The package caches of this computer without those with finished programs of Doma. `awaited` as in [`Order`].
    async fn other_caches(&self, awaited: bool) -> Result<String> {
        let arguments = common(&["config", "show", "substituters"]);
        let finished = self.ask_soon("nix", arguments, awaited).await?;
        if !finished.success {
            return Err(Error::failed(format!(
                "Nix didn't say which package caches it uses.\n\n{}",
                last_error(&finished.messages)
            )));
        }
        let all = String::from_utf8_lossy(&finished.answer);
        let others = all
            .split_whitespace()
            .filter(|cache| !cache.contains(RELEASE));
        Ok(others.collect::<Vec<_>>().join(" "))
    }

    /// Refuses downloaded programs that aren't what the source says, and takes them out of the store. `downloads` came from
    /// a cache with finished programs just now. What the source names can also be there from an earlier attempt. `link` is
    /// what keeps the result.
    async fn compare(
        &self,
        listed: &Listed,
        downloads: &BTreeSet<PathBuf>,
        link: Option<&Path>,
    ) -> Result<()> {
        let mut paths: BTreeSet<&Path> = listed.paths().collect();
        for path in downloads {
            self.places.in_store(path)?;
            paths.insert(path);
        }
        if paths.is_empty() {
            return Ok(());
        }
        let mut arguments = common(&["path-info", "--json", "--json-format", "1"]);
        arguments.extend(paths.into_iter().map(OsString::from));
        let finished = self.ask("nix", arguments).await?;
        let known = match finished.success {
            true => serde_json::from_slice(&finished.answer).ok(),
            false => None,
        };
        let known: BTreeMap<PathBuf, Option<Known>> = known.ok_or_else(|| {
            Error::build(format!(
                "Doma's programs couldn't be compared with what its source says, so nothing of them was started.\n\n{}",
                last_error(&finished.messages)
            ))
        })?;
        let mut wrong = listed.wrong(&known)?;
        if wrong.is_empty() {
            return Ok(());
        }
        // An installer doesn't say where its programs were built. Older builds
        // accept the running copy. A patch must refuse it and leave it in place.
        let mut arguments = common(&["path-info", "--recursive"]);
        arguments.push(self.places.running.clone().into());
        let running = self.ask("nix", arguments).await?;
        if listed.patched() && !running.success {
            return Err(Error::build(
                "Doma couldn't check which programs are in use. Nothing was deleted.",
            ));
        }
        let running = String::from_utf8_lossy(&running.answer).into_owned();
        let running: BTreeSet<&Path> = running.lines().map(Path::new).collect();
        if listed.patched() && wrong.iter().any(|path| running.contains(path)) {
            return Err(Listed::different_base());
        }
        wrong.retain(|path| !running.contains(path));
        if wrong.is_empty() {
            return Ok(());
        }
        if let Some(link) = link {
            let _ = std::fs::remove_file(link);
        }
        let wrong: Vec<PathBuf> = wrong.into_iter().map(Path::to_owned).collect();
        let left = self.delete(&wrong).await.err().map(|error| error.text);
        Err(refusal(&wrong, left.as_deref()))
    }

    /// Takes paths out of the store, with everything that was made with them. Nix refuses that for whatever is in use.
    async fn delete(&self, paths: &[PathBuf]) -> Result<()> {
        let failed = |finished: &Finished| Error::failed(last_error(&finished.messages));
        let mut arguments: Vec<OsString> = vec!["--query".into(), "--referrers-closure".into()];
        arguments.extend(paths.iter().map(OsString::from));
        let all = self.ask("nix-store", arguments).await?;
        if !all.success {
            return Err(failed(&all));
        }
        let mut arguments = common(&["store", "delete"]);
        for path in String::from_utf8_lossy(&all.answer).lines() {
            arguments.push(self.places.in_store(Path::new(path))?.into());
        }
        let deleted = self.ask("nix", arguments).await?;
        match deleted.success {
            true => Ok(()),
            false => Err(failed(&deleted)),
        }
    }

    /// Runs one of Nix's programs for a short answer.
    async fn ask(&self, program: &str, arguments: Vec<OsString>) -> Result<Finished> {
        self.ask_soon(program, arguments, false).await
    }

    async fn ask_soon(
        &self,
        program: &str,
        arguments: Vec<OsString>,
        awaited: bool,
    ) -> Result<Finished> {
        let job = Job {
            what: "ask",
            program: self.places.nix.join(program),
            arguments,
            environment: self.environment(),
            limits: self.limits_for(awaited),
        };
        self.run(job, |_| {}).await
    }

    /// Runs `nix build`. Returns how it ended, and what happened meanwhile.
    async fn make(
        &self,
        order: Order<'_>,
        mut progress: impl FnMut(Progress),
    ) -> Result<(Finished, Watch)> {
        let mut arguments = common(&["build", "--json", "--log-format", "internal-json"]);
        match order.keep_at {
            Some(link) => arguments.extend(["--out-link".into(), link.into()]),
            None => arguments.push("--no-link".into()),
        }
        if let Some(programs) = order.programs {
            arguments.extend(["--extra-substituters".into(), programs.addresses().into()]);
        }
        arguments.extend(order.options);
        arguments.extend(order.targets);
        let mut once = async |arguments, retried: bool| {
            let job = Job {
                what: "build",
                program: self.places.nix.join("nix"),
                arguments,
                environment: self.environment(),
                limits: self.limits_for(order.awaited),
            };
            let mut watch = Watch {
                compilation: order.doma.then(Compilation::default),
                ..Watch::default()
            };
            let finished = self.run(job, |line| {
                if let Some(mut now) = watch.line(line) {
                    // The retry starts its own byte count. A partial file may have been discarded.
                    now.retried = retried;
                    progress(now);
                }
            });
            finished.await.map(|finished| (finished, watch))
        };
        let (mut finished, mut watch) = once(arguments.clone(), false).await?;
        // GitHub is in trouble, or has heard enough questions for now. Nix gives up then, although it could compile. With
        // `--fallback` it goes on. That isn't there from the start, because it counts for every cache: after a moment
        // without a network, a browser would be compiled as well.
        if order.or_compile
            && !finished.success
            && watch.errors.iter().any(|error| error.contains(RELEASE))
        {
            arguments.insert(2, "--fallback".into());
            let before = std::mem::take(&mut watch.downloads);
            (finished, watch) = once(arguments, true).await?;
            watch.downloads.extend(before);
        }
        Ok((finished, watch))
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
        self.prepare_job(&job).await;
        job.run(&self.places, line).await
    }

    async fn prepare_job(&self, job: &Job) {
        // Doma's NixOS modules can say the same about the slice. But this library also runs where they don't, such as on
        // a computer that Doma is developed on. Without it, Nix still works, only less politely.
        if job.limits.contains(&in_the_slice())
            && let Err(error) = set_slice(&self.places, SLICE, &LAZY).await
        {
            tracing::warn!("{error}");
        }
    }

    /// Settings of the unit that nearly every run of Nix gets.
    fn limits(&self) -> Vec<String> {
        self.limits_for(false)
    }

    /// The same for a run that somebody may have clicked for and waits for. That one isn't lazy, and stands among the
    /// programs of the session: the slice for builds only gets what nobody else wants. What it is allowed to hold in memory is
    /// the same.
    fn limits_for(&self, awaited: bool) -> Vec<String> {
        let mut limits: Vec<String> = Vec::new();
        if !awaited {
            // Lazy among what else Nix does, too: whoever waits for a build shouldn't wait for something else.
            limits.extend(LAZY.map(String::from));
            limits.extend([in_the_slice(), "Nice=19".into()]);
        }
        limits.extend([
            // When memory runs out, this ends before any app does.
            "OOMScoreAdjust=500".into(),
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

fn in_the_slice() -> String {
    format!("Slice={SLICE}")
}

/// What Nix is asked for when a plan is to be built.
fn out_of(plan: &Path) -> OsString {
    let mut target = OsString::from(plan);
    target.push("^out");
    target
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

fn couldnt_build(why: &str) -> Error {
    Error::build(format!(
        "This version couldn't be built. The running system is unchanged.\n\n{why}"
    ))
}

/// Follows Nix's messages during a build. They are lines of JSON, one for each thing that starts, moves on or ends.
/// Their numbers are the ones of Nix's `logging.hh`.
#[derive(Default)]
struct Watch {
    compilation: Option<Compilation>,
    /// Starts and stops of packages, independent of the byte counters.
    active: Activities,
    /// Builds and downloads together: what is done and what is expected, by the number of the counter.
    counters: HashMap<u64, (u64, u64)>,
    text: String,
    percent: Option<u8>,
    errors: Vec<String>,
    /// The last lines that the builds wrote.
    log: VecDeque<String>,
    /// What came from a cache with finished programs of Doma, where nothing is signed.
    downloads: BTreeSet<PathBuf>,
    /// Nix has listed something that no cache has.
    would_build: bool,
    builds: BTreeSet<PathBuf>,
    transfers: Transfers,
    /// What Nix says it is going to download, in bytes.
    to_download: u64,
    /// Exact expected transfer bytes, before rounding for the human-readable announcement.
    expected_bytes: Option<u64>,
}

/// The bytes that come over the network while Nix works, by its messages.
#[derive(Debug, Default)]
pub struct Transfers(HashMap<u64, u64>);

impl Transfers {
    /// Takes one line of Nix's messages.
    pub fn line(&mut self, line: &str) {
        let message = line.strip_prefix("@nix ").map(serde_json::from_str);
        if let Some(Ok(message)) = message {
            self.message(&message);
        }
    }

    fn message(&mut self, message: &Value) {
        let Some(id) = message["id"].as_u64() else {
            return;
        };
        let kind = message["type"].as_u64();
        match message["action"].as_str() {
            Some("start") if kind == Some(TRANSFER) => drop(self.0.insert(id, 0)),
            Some("result") if kind == Some(COUNTER) => {
                if let (Some(known), Some(done)) =
                    (self.0.get_mut(&id), message["fields"][0].as_u64())
                {
                    *known = done.max(*known);
                }
            }
            _ => {}
        }
    }

    pub fn done(&self) -> u64 {
        self.0.values().copied().fold(0, u64::saturating_add)
    }
}

/// How far a `nix build --log-format internal-json` is, for a program that starts it by itself.
#[derive(Default)]
pub struct Download {
    watch: Watch,
    size: u64,
}

impl Download {
    /// Takes one line of Nix's messages.
    pub fn line(&mut self, line: &str) {
        self.watch.line(line);
        // Nix announces the whole amount once and then counts it again, package by package.
        let known = self.watch.to_download.max(self.watch.expected());
        self.size = self.size.max(known);
    }

    /// The bytes that have arrived.
    pub fn arrived(&self) -> u64 {
        self.watch.transfers.done()
    }

    /// How many there are, once Nix has said so.
    pub fn size(&self) -> Option<u64> {
        (self.size > 0).then_some(self.size)
    }

    /// How many packages Nix is going to put together here, because no cache has them.
    pub fn builds(&self) -> usize {
        self.watch.builds.len()
    }

    /// What went wrong, one error after another.
    pub fn errors(&self) -> &[String] {
        &self.watch.errors
    }
}

/// `these 35 paths will be fetched (23.4 MiB download, 130.2 MiB unpacked):`
fn announced(text: &str) -> Option<u64> {
    let (_, size) = text.split_once(" will be fetched (")?;
    let mut size = size.split(" download").next()?.split(' ');
    let number: f64 = size.next()?.parse().ok()?;
    let unit = match size.next()? {
        "B" => 0,
        "KiB" => 1,
        "MiB" => 2,
        "GiB" => 3,
        "TiB" => 4,
        _ => return None,
    };
    Some((number * 1024f64.powi(unit)) as u64)
}

/// How the text about a build begins.
const BUILDING: &str = "Building ";

const START_DOWNLOAD: u64 = 100;
const START_BUILD: u64 = 105;
/// One file from the network.
const TRANSFER: u64 = 101;
const LOG_LINE: u64 = 101;
const COUNTER: u64 = 105;
const EXPECTED: u64 = 106;
const ALL_DOWNLOADS: u64 = 103;
const ALL_BUILDS: u64 = 104;

/// Only for the run that gets Doma's programs. A cache retry starts a fresh run.
/// Nix counts completed builds separately from downloads. A stop alone can also mean a failure.
#[derive(Default)]
struct Compilation {
    counter: Option<u64>,
    counts: Option<(u64, u64)>,
    started: bool,
}

#[derive(Default)]
struct Activities(Vec<(u64, u64, String)>);

impl Activities {
    fn start(&mut self, id: u64, kind: u64, name: &str) {
        self.stop(id);
        self.0.push((id, kind, name.to_owned()));
    }

    fn stop(&mut self, id: u64) {
        self.0.retain(|entry| entry.0 != id);
    }

    fn names(&self, kind: u64) -> Option<String> {
        let mut names = self.0.iter().filter(|entry| entry.1 == kind);
        let first = &names.next()?.2;
        Some(match names.count() {
            0 => first.clone(),
            others => format!("{first} and {others} more"),
        })
    }
}

impl Compilation {
    fn show(&self, active: &Activities) -> (String, Option<u8>) {
        let mut text = String::from("Compiling Doma");
        let percent = self.counts.map(|(done, all)| {
            let unit = if all == 1 { "package" } else { "packages" };
            text.push_str(&format!(". {done} of {all} {unit} built"));
            (u128::from(done) * 100 / u128::from(all)) as u8
        });
        if let Some(names) = active.names(START_BUILD) {
            text.push_str(&format!(". Building {names}"));
        }
        (text, percent)
    }
}

impl Watch {
    fn expected(&self) -> u64 {
        self.expected_bytes.unwrap_or(self.to_download)
    }

    /// Takes one line, and returns what to show if that has changed.
    fn line(&mut self, line: &str) -> Option<Progress> {
        let message: Value = serde_json::from_str(line.strip_prefix("@nix ")?).ok()?;
        let number = |value: &Value| value.as_u64();
        let kind = number(&message["type"]);
        let fields = &message["fields"];
        let before = (
            self.text.clone(),
            self.percent,
            self.megabytes(),
            self.expected(),
        );
        let action = message["action"].as_str()?;
        // The expected size covers packages, not the requests asking which caches have them.
        if action == "start" && kind == Some(TRANSFER) {
            let url = fields[0]
                .as_str()
                .unwrap_or_default()
                .split('?')
                .next()
                .unwrap_or_default();
            if url.ends_with(".narinfo")
                || url.ends_with("/nix-cache-info")
                || !self.active.0.iter().any(|entry| entry.1 == START_DOWNLOAD)
            {
                return None;
            }
        }
        self.transfers.message(&message);
        match action {
            "start" => match kind? {
                START_BUILD => {
                    let name = name_of(fields[0].as_str()?)?;
                    self.active
                        .start(number(&message["id"])?, START_BUILD, name);
                    if let Some(build) = &mut self.compilation {
                        build.started = true;
                    }
                }
                START_DOWNLOAD => {
                    let path = fields[0].as_str()?;
                    if fields[1]
                        .as_str()
                        .is_some_and(|from| from.contains(RELEASE))
                    {
                        self.downloads.insert(path.into());
                    }
                    let name = name_of(path)?;
                    self.active
                        .start(number(&message["id"])?, START_DOWNLOAD, name);
                }
                ALL_BUILDS | ALL_DOWNLOADS => {
                    let id = number(&message["id"])?;
                    if let Some(build) = &mut self.compilation {
                        if kind == Some(ALL_BUILDS) {
                            build.counter = Some(id);
                            build.counts = None;
                        }
                    } else {
                        self.counters.insert(id, (0, 0));
                    }
                }
                _ => {}
            },
            "stop" => {
                let id = number(&message["id"])?;
                self.active.stop(id);
            }
            "result" => match kind? {
                EXPECTED if number(&fields[0]) == Some(TRANSFER) => {
                    self.expected_bytes = number(&fields[1]).filter(|bytes| *bytes > 0);
                }
                COUNTER if self.compilation.is_some() => {
                    let build = self.compilation.as_mut()?;
                    if build.counter == Some(number(&message["id"])?) {
                        let (done, all) = (number(&fields[0])?, number(&fields[1])?);
                        build.counts = (all > 0 && done <= all).then_some((done, all));
                    }
                }
                // One of `transfers`.
                COUNTER if !self.counters.contains_key(&number(&message["id"])?) => {}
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
            // The list below "these 3 derivations will be built:". Of what it downloads, Nix lists the results.
            "msg" => {
                let text = plain(message["msg"].as_str()?);
                if text.starts_with("  /") && text.trim_end().ends_with(".drv") {
                    self.would_build = true;
                    self.builds.insert(text.trim().into());
                }
                self.to_download = announced(&text).unwrap_or(self.to_download);
            }
            _ => {}
        }
        match (
            self.active.0.last(),
            self.compilation.as_ref().filter(|build| build.started),
        ) {
            (Some((_, START_DOWNLOAD, _)), _) => {
                self.text = format!("Downloading {}", self.active.names(START_DOWNLOAD)?);
                if self.compilation.is_some() {
                    self.percent = None;
                }
            }
            (_, Some(build)) => {
                (self.text, self.percent) = build.show(&self.active);
            }
            (Some((_, _, name)), _) => self.text = format!("{BUILDING}{name}"),
            (None, _) if self.text.starts_with("Downloading ") => self.text = "Downloading".into(),
            (None, _) => {}
        }
        let now = (
            self.text.clone(),
            self.percent,
            self.megabytes(),
            self.expected(),
        );
        let changed = before != now && !self.text.is_empty();
        changed.then(|| Progress {
            text: self.text.clone(),
            percent: self.percent,
            downloaded: self.transfers.done(),
            download_size: (self.expected() > 0).then_some(self.expected()),
            retried: false,
        })
    }

    /// Nobody sees less than that.
    fn megabytes(&self) -> u64 {
        self.transfers.done() / 1_000_000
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
    (!version.is_empty()
        && version.len() <= 80
        && version
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"+-._?=".contains(&byte)))
    .then_some(version)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn downloads_keep_the_bytes_and_only_the_names_still_active() {
        for compilation in [None, Some(Compilation::default())] {
            let mut watch = Watch {
                compilation,
                ..Watch::default()
            };
            let start = |id: u64, name: &str| {
                format!(
                    r#"@nix {{"action":"start","fields":["/nix/store/22frcg7gw20ixnxq1aa8mp41swhn8vyb-{name}-1.0"],"id":{id},"type":100}}"#
                )
            };
            watch.line(&start(1, "doma-explorer"));
            watch.line(&start(2, "doma-taskbar"));
            watch.line(&start(3, "doma-settings"));
            watch.line(r#"@nix {"action":"start","id":4,"type":101}"#);
            let now = watch.line(r#"@nix {"action":"result","fields":[52000000,100000000,0,0],"id":4,"type":105}"#).unwrap();
            let unknown = now.clone().for_update(0, None);
            assert_eq!(
                unknown.text,
                "Downloading, 52 MB downloaded. Downloading doma-explorer and 2 more"
            );
            assert_eq!(unknown.percent, None);
            let known = now.for_update(0, Some(130_000_000));
            assert_eq!(
                known.text,
                "Downloading, 52 MB of 130 MB. Downloading doma-explorer and 2 more"
            );
            assert_eq!(known.percent, Some(40));
            let next = watch.line(r#"@nix {"action":"stop","id":1}"#).unwrap();
            assert_eq!(next.text, "Downloading doma-taskbar and 1 more");
            watch.line(r#"@nix {"action":"stop","id":2}"#);
            let last = watch.line(r#"@nix {"action":"stop","id":3}"#).unwrap();
            assert_eq!(
                last.for_update(0, Some(10)).text,
                "Downloading, 52 MB downloaded"
            );
        }
    }

    #[test]
    fn compiling_doma_counts_only_builds_and_tracks_active_packages() {
        let mut watch = Watch {
            compilation: Some(Compilation::default()),
            ..Watch::default()
        };
        let start = |id: u64, name: &str| {
            format!(
                r#"@nix {{"action":"start","fields":["/nix/store/22frcg7gw20ixnxq1aa8mp41swhn8vyb-{name}-1.0.drv"],"id":{id},"type":105}}"#
            )
        };
        watch.line(r#"@nix {"action":"start","id":3,"type":104}"#);
        watch.line(r#"@nix {"action":"start","id":4,"type":103}"#);
        let first = watch.line(&start(7, "doma-explorer")).unwrap();
        assert_eq!(first.text, "Compiling Doma. Building doma-explorer");
        assert_eq!(first.percent, None);
        assert!(watch.line(&start(8, "bad\\nname")).is_none());
        watch.line(&start(8, "doma-settings"));
        watch.line(&start(9, "doma-taskbar"));
        assert!(
            watch
                .line(r#"@nix {"action":"result","id":4,"fields":[50,50],"type":105}"#)
                .is_none()
        );
        let progress = watch
            .line(r#"@nix {"action":"result","id":3,"fields":[18,30,3,0],"type":105}"#)
            .unwrap();
        assert_eq!(
            progress.text,
            "Compiling Doma. 18 of 30 packages built. Building doma-explorer and 2 more"
        );
        assert_eq!(progress.percent, Some(60));
        let download = watch.line(r#"@nix {"action":"start","fields":["/nix/store/22frcg7gw20ixnxq1aa8mp41swhn8vyb-blender-4.3.2"],"id":10,"type":100}"#).unwrap();
        assert_eq!(download.text, "Downloading blender");
        assert_eq!(download.percent, None);
        watch.line(r#"@nix {"action":"stop","id":7}"#);
        watch.line(r#"@nix {"action":"result","id":3,"fields":[18,36,2,0],"type":105}"#);
        let resumed = watch.line(r#"@nix {"action":"stop","id":10}"#).unwrap();
        assert_eq!(
            resumed.text,
            "Compiling Doma. 18 of 36 packages built. Building doma-settings and 1 more"
        );
        assert_eq!(resumed.percent, Some(50));
        watch.line(r#"@nix {"action":"stop","id":8}"#);
        watch.line(r#"@nix {"action":"stop","id":9}"#);
        assert_eq!(watch.text, "Compiling Doma. 18 of 36 packages built");
        let retry = watch.line(&start(11, "doma-explorer")).unwrap();
        assert_eq!(
            retry.text,
            "Compiling Doma. 18 of 36 packages built. Building doma-explorer"
        );
    }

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

    /// As Nix 2.36 says it.
    #[test]
    fn it_is_known_how_much_is_downloaded() {
        let mut watch = Watch::default();
        let mut last = 0;
        for line in [
            r#"@nix {"action":"start","fields":["https://cache.nixos.org/wg49.narinfo"],"id":22,"level":4,"parent":21,"text":"downloading","type":101}"#,
            r#"@nix {"action":"result","fields":[0,651,0,0],"id":22,"type":105}"#,
            r#"@nix {"action":"result","fields":[651,651,0,0],"id":22,"type":105}"#,
            r#"@nix {"action":"stop","id":22}"#,
            r#"@nix {"action":"msg","level":3,"msg":"these 2 paths will be fetched (1.2 MiB download, 5.9 MiB unpacked):"}"#,
            r#"@nix {"action":"msg","level":3,"msg":"  /nix/store/wg49k82n3yfznxgfmqaknpndcahmqdhh-figlet-2.2.5"}"#,
            r#"@nix {"action":"start","fields":["/nix/store/wg49k82n3yfznxgfmqaknpndcahmqdhh-figlet-2.2.5","https://cache.nixos.org","daemon"],"id":30,"level":3,"parent":0,"text":"copying","type":100}"#,
            r#"@nix {"action":"start","fields":["https://cache.nixos.org/nar/0a.nar.xz"],"id":31,"level":4,"parent":30,"text":"downloading","type":101}"#,
            r#"@nix {"action":"result","fields":[700000,1200000,0,0],"id":31,"type":105}"#,
            r#"@nix {"action":"result","fields":[1200000,1200000,0,0],"id":31,"type":105}"#,
        ] {
            last = watch.line(line).map_or(last, |now| now.downloaded);
        }
        assert_eq!(watch.to_download, 1_258_291);
        assert!(!watch.would_build);
        assert_eq!(last, 1_200_000);
        let exact = watch
            .line(r#"@nix {"action":"result","fields":[101,1258000],"id":2,"type":106}"#)
            .unwrap();
        assert_eq!(exact.download_size, Some(1_258_000));
        assert_eq!(exact.downloaded, 1_200_000);
        assert_eq!(
            announced("this path will be fetched (3 GiB download, 9 GiB unpacked):"),
            Some(3 << 30)
        );
        assert_eq!(announced("these 3 derivations will be built:"), None);
    }

    #[test]
    fn a_download_is_measured_against_all_that_was_announced() {
        let mut download = Download::default();
        assert_eq!((download.arrived(), download.size()), (0, None));
        for line in [
            r#"@nix {"action":"msg","level":3,"msg":"this derivation will be built:"}"#,
            r#"@nix {"action":"msg","level":3,"msg":"  /nix/store/wg49k82n3yfznxgfmqaknpndcahmqdhh-doma-build-tools.drv"}"#,
            r#"@nix {"action":"msg","level":3,"msg":"these 2 paths will be fetched (1.2 MiB download, 5.9 MiB unpacked):"}"#,
            // Nix counts it package by package from here on.
            r#"@nix {"action":"result","fields":[101,400000],"id":2,"type":106}"#,
            r#"@nix {"action":"start","fields":["/nix/store/wg49k82n3yfznxgfmqaknpndcahmqdhh-figlet-2.2.5","https://cache.nixos.org","daemon"],"id":30,"type":100}"#,
            r#"@nix {"action":"start","fields":["https://cache.nixos.org/nar/0a.nar.xz"],"id":31,"type":101}"#,
            r#"@nix {"action":"result","fields":[300000,400000,0,0],"id":31,"type":105}"#,
            r#"@nix {"action":"msg","level":0,"msg":"error: unable to download"}"#,
        ] {
            download.line(line);
        }
        assert_eq!(download.arrived(), 300_000);
        assert_eq!(download.size(), Some(1_258_291));
        assert_eq!(download.builds(), 1);
        assert_eq!(download.errors(), ["unable to download"]);
    }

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
            "OOMScoreAdjust=500",
            "DynamicUser=yes",
            "ProtectHome=yes",
            "CapabilityBoundingSet=",
            "BindReadOnlyPaths=/var/lib/doma/activation/work/1:/run/doma-evaluate",
        ] {
            assert!(limits.iter().any(|limit| limit == needed), "{needed}");
        }
    }

    /// Everything in `builds.slice` waits for everybody else, whatever the unit itself says.
    #[test]
    fn a_set_that_somebody_waits_for_isnt_lazy_but_has_the_limit() {
        let nix = Nix::new(Places::default());
        let limits = nix.limits_for(true);
        assert_eq!(
            limits,
            ["OOMScoreAdjust=500", "MemorySwapMax=0", "MemoryMax=2G"]
        );
    }
}
