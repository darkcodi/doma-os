//! `doma profile`: shows, checks and changes a profile, as the desktop does (docs/PROFILES.md).
//!
//! The profile service does the work if there is one. Otherwise this program is one itself: see [`alone`].

mod alone;
mod keys;
pub mod service;
pub mod words;

use crate::error::{Error, Result};
use crate::output::{Said, note};
use crate::paths;
use clap::{Subcommand, ValueEnum};
use doma_bus::types::{
    Answer, Applied, Folder, Job, JobState, Pending, PendingState, ShareRequest, Status, Unchecked,
};
use doma_profile::{Change, Computers, FolderState, Profile};
use serde_json::json;
use service::{Service, Start};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[derive(Debug, clap::Args)]
pub struct Args {
    #[command(flatten)]
    place: Place,
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, clap::Args)]
pub struct Place {
    /// The folder of another profile. Works on its files, without the profile service
    #[arg(long, value_name = "FOLDER", global = true)]
    pub profile: Option<PathBuf>,
}

impl Args {
    pub fn status(place: Place) -> Args {
        Args {
            place,
            command: Command::Status,
        }
    }
}

/// Which computers a change is for. Neither: all, or this one if it has a value of its own already.
#[derive(Debug, Clone, clap::Args)]
#[group(multiple = false)]
pub struct For {
    /// Only these computers
    #[arg(long, value_name = "NAME", value_delimiter = ',')]
    only: Vec<String>,
    /// Only this computer
    #[arg(long)]
    here: bool,
}

#[derive(Debug, Clone, Copy, clap::Args)]
struct Wait {
    /// Print the job's number and don't wait for its end
    #[arg(long)]
    no_wait: bool,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Show the whole setup of a computer, everything put together
    Show {
        /// This one, unless given
        #[arg(long, value_name = "NAME")]
        computer: Option<String>,
    },
    /// Show the value of one setting, such as system.time-zone
    Get {
        key: String,
        #[arg(long, value_name = "NAME")]
        computer: Option<String>,
    },
    /// Set a value: doma profile set appearance.wallpaper.fit center
    Set {
        key: String,
        /// TOML, or plain text
        #[arg(allow_hyphen_values = true)]
        value: String,
        #[command(flatten)]
        computers: For,
    },
    /// Go back to what the other computers have, or to the default
    Unset {
        key: String,
        #[command(flatten)]
        computers: For,
    },
    /// Add to a list: doma profile add shortcut Super+B --open blender
    Add {
        /// Such as software.apps, keep.folders or shortcut
        key: String,
        item: Option<String>,
        #[command(flatten)]
        does: keys::Does,
        #[command(flatten)]
        computers: For,
    },
    /// Take something out of a list: doma profile remove software.apps blender
    Remove {
        key: String,
        item: String,
        #[command(flatten)]
        computers: For,
    },
    /// Make several changes together, or none of them
    Apply {
        /// A JSON list of changes. A hyphen reads it from the input
        file: PathBuf,
    },
    /// Look for mistakes in a profile. Changes nothing
    Check {
        /// A profile folder, or the file to begin with
        path: Option<PathBuf>,
        /// Another file than doma.toml to begin with
        #[arg(long, value_name = "FILE")]
        entry: Option<String>,
    },
    /// Say whether a folder survives a restart
    Folder { path: String },
    /// Keep a folder after every restart
    Keep {
        folder: String,
        #[command(flatten)]
        wait: Wait,
    },
    /// Stop keeping a folder. It stays until the next restart
    StopKeeping { folder: String },
    /// Start a new profile
    Create {
        name: String,
        /// This computer's name
        #[arg(long, value_name = "NAME")]
        computer: Option<String>,
    },
    /// What is new, not active yet, not committed and not pushed
    Status,
    /// Show uncommitted changes as a diff
    Diff {
        /// Changes from the status. All, unless given
        id: Vec<String>,
    },
    /// Make a version of the changes. It stays on this computer until a push
    Commit {
        /// What changed. Made of the changes themselves, unless given
        #[arg(short, long, value_name = "TEXT")]
        message: Option<String>,
        /// Changes from the status. All, unless given
        id: Vec<String>,
    },
    /// Send your versions to your repository
    Push(Wait),
    /// Look for versions from your other computers
    Look(Wait),
    /// Show what getting changes would do here, and its questions
    Incoming,
    /// Get the versions of your other computers
    GetChanges {
        /// A JSON list of answers: [{"question":"…","keep":"here"}]
        #[arg(long, value_name = "FILE")]
        answers: Option<PathBuf>,
        /// The answer to one question, such as 1a2b=there
        #[arg(long, value_name = "QUESTION=SIDE")]
        answer: Vec<String>,
        #[command(flatten)]
        wait: Wait,
    },
    /// Build what isn't active yet, and get the apps that are missing
    Build(Wait),
    /// Activate what was built. Most apps need neither
    Activate {
        /// The newest build of your profile, unless given
        snapshot: Option<String>,
        #[command(flatten)]
        wait: Wait,
    },
    /// List the versions, the newest first
    #[command(visible_alias = "history")]
    Versions {
        #[arg(
            long,
            value_name = "NUMBER",
            default_value_t = 0,
            hide_default_value = true
        )]
        limit: u32,
    },
    /// Show what going to a version would change
    Compare { version: String },
    /// Go to an earlier version
    Visit {
        version: String,
        #[command(flatten)]
        wait: Wait,
    },
    /// Return from a visit
    EndVisit(Wait),
    /// Make the visited version the current one
    KeepVersion,
    /// Look at somebody else's profile, or at a folder. Runs nothing
    Open {
        /// A file, folder, bundle, repository or link
        source: String,
        #[arg(long, value_name = "NAME")]
        computer: Option<String>,
        /// Another Doma build than the one the profile names
        #[arg(long, value_name = "BUILD")]
        build: Option<String>,
    },
    /// Try an opened desktop in a virtual machine
    Try {
        snapshot: String,
        #[command(flatten)]
        wait: Wait,
    },
    /// Use an opened desktop on this machine
    Use {
        snapshot: String,
        /// The computers it is for. This one, unless given
        #[arg(long = "for", value_name = "COMPUTER", value_delimiter = ',')]
        computers: Vec<String>,
        #[command(flatten)]
        wait: Wait,
    },
    /// Save an opened profile as a folder of your own
    SaveAs { snapshot: String, folder: PathBuf },
    /// Share this setup. Shows what would go along, and shares it with --yes
    Share {
        #[arg(long)]
        form: Form,
        /// A file, a folder or the address of a repository
        #[arg(long, value_name = "TARGET")]
        to: Option<String>,
        /// Another file, just this once
        #[arg(long, value_name = "PATH")]
        extra: Vec<String>,
        /// A file with the passphrase for extra files. A hyphen reads it from the input
        #[arg(long, value_name = "FILE")]
        passphrase: Option<PathBuf>,
        /// Leave extra files unencrypted
        #[arg(long, conflicts_with = "passphrase")]
        unencrypted: bool,
        /// A file that stays behind this time
        #[arg(long, value_name = "PATH")]
        leave_out: Vec<String>,
        /// For an image: everything in it, or download the rest later
        #[arg(long)]
        mode: Option<ImageMode>,
        /// Share exactly what the review lists
        #[arg(long)]
        yes: bool,
        #[command(flatten)]
        wait: Wait,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum Form {
    Git,
    Folder,
    Bundle,
    SingleFile,
    Image,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum ImageMode {
    Offline,
    Lightweight,
}

/// Whose profile it is about, and who does the work.
pub struct Way {
    folder: PathBuf,
    service: Service,
    /// This program is the service.
    own: Option<Arc<doma_profile_service::Service>>,
}

impl Way {
    pub async fn find(place: &Place) -> Result<Way> {
        Way::to(place, false).await
    }

    /// `new`: there may be no profile yet.
    async fn to(place: &Place, new: bool) -> Result<Way> {
        let own = paths::profile()?;
        // Outside of a virtual screen, the service knows nothing of a folder in this program's environment. It must
        // never get a change that was meant for another profile.
        let usual =
            own == paths::home()?.join(".config/doma") || std::env::var_os("DOMA_SCREEN").is_some();
        let folder = place.profile.clone().filter(|named| !same(named, &own));
        if folder.is_none()
            && usual
            && let Some(service) = Service::find().await?
        {
            return Ok(Way {
                folder: own,
                service,
                own: None,
            });
        }
        let is_own = folder.is_none();
        let folder = folder.unwrap_or(own);
        if !new && !alone::has_profile(&folder) {
            return Err(Error::not_found(format!(
                "There is no profile in {}. Name its folder with --profile, or start one with \"doma profile create\".",
                folder.display()
            )));
        }
        let (own, line) = alone::serve(folder.clone(), is_own).await?;
        Ok(Way {
            service: Service::at(&line, false).await?,
            own: Some(own),
            folder,
        })
    }

    /// A profile inside another repository, such as an example, belongs to that. It must not become one of its own just
    /// because somebody looks.
    fn versions(&self) -> Result<&Service> {
        if self.own.is_some() && !self.folder.join(".git").exists() {
            return Err(Error::new("no-repository", self.no_versions()));
        }
        Ok(&self.service)
    }

    fn no_versions(&self) -> String {
        let folder = self.folder.display();
        format!("{folder} isn't a repository of its own, so it has no versions.")
    }

    async fn status(&self) -> Result<Status> {
        if let Some(own) = &self.own
            && self.versions().is_err()
        {
            let loaded = own.loaded()?;
            return Ok(Status {
                computer: loaded.known().map(String::from),
                computers: loaded.profile.computers(),
                notice: Some(self.no_versions()),
                ..Status::default()
            });
        }
        self.service.status().await
    }

    pub async fn apply(&self, changes: &[Change]) -> Result<Applied> {
        let done = self.service.apply(changes).await;
        done.map_err(|error| self.finer(error, changes))
    }

    /// The bus has only a few codes, and a mistake in a profile arrives as `refused`. Making the change once more, in memory
    /// only, tells which mistake it is. The sentence has to be the same, so that this never says something else.
    fn finer(&self, error: Error, changes: &[Change]) -> Error {
        if error.code != "refused" {
            return error;
        }
        let Ok(mut profile) = Profile::load(&self.folder, None) else {
            return error;
        };
        let problem = changes
            .iter()
            .find_map(|change| profile.apply(change).err());
        match problem.filter(|problem| problem.to_string() == error.message) {
            Some(problem) => problem.into(),
            None => error,
        }
    }

    /// Without the folder helper, a folder to keep gets its rule and nothing else. Nobody should think that it is safe.
    async fn say_that_nothing_moved(&self) -> Result<()> {
        if let Some(own) = &self.own
            && own.helper(doma_bus::FOLDERS).await?.is_none()
        {
            note(
                "Only the profile has changed. No files were moved, because Doma's folder helper isn't running here.",
            );
        }
        Ok(())
    }

    pub async fn folder(&self, path: &str) -> Result<Folder> {
        self.service.folder(path).await
    }

    /// The name of this computer in the profile.
    async fn this_computer(&self) -> Result<String> {
        self.status().await?.computer.ok_or_else(|| {
            Error::new(
                "choose-computer",
                "This computer has no name in this profile. Name the computers with --only.",
            )
        })
    }

    async fn run(&self, start: Start<'_>, wait: Wait) -> Result<Said> {
        let service = match start {
            Start::Push | Start::Look | Start::GetChanges(_) => self.versions()?,
            Start::Visit(_) | Start::EndVisit => self.versions()?,
            _ => &self.service,
        };
        let job = service.run(start, !wait.no_wait).await?;
        if wait.no_wait || job.state != JobState::Done {
            return Ok(Said::new(&json!({"job": job.id}), job.id));
        }
        let text = said(&job);
        Ok(Said::new(&job, text))
    }
}

fn same(a: &Path, b: &Path) -> bool {
    a == b || matches!((a.canonicalize(), b.canonicalize()), (Ok(a), Ok(b)) if a == b)
}

/// What a job has to say for itself at the end.
fn said(job: &Job) -> String {
    let link = job.result.as_ref().and_then(|result| {
        let result = result.get("link").or_else(|| result.get("path"))?;
        result.as_str().map(String::from)
    });
    // There is nothing to activate if only apps were missing that are links in the set of apps.
    let built = job
        .result
        .as_ref()
        .and_then(|result| result.get("snapshot"));
    let built = built.is_some_and(|snapshot| snapshot.is_string());
    let mut text = if job.text.is_empty() || (job.kind == "build" && !built) {
        "Done.".into()
    } else {
        job.text.clone()
    };
    if job.kind == "build" && built {
        text += "\nActivate it with \"doma profile activate\".";
    }
    if let Some(link) = link.filter(|link| !text.contains(link.as_str())) {
        text += &format!("\n{link}");
    }
    text
}

impl For {
    pub async fn computers(&self, way: &Way) -> Result<Computers> {
        Ok(match (self.here, self.only.is_empty()) {
            (true, _) => Computers::Only(vec![way.this_computer().await?]),
            (false, false) => Computers::Only(self.only.clone()),
            (false, true) => Computers::All,
        })
    }
}

pub fn run(args: Args) -> Result<Said> {
    crate::runtime()?.block_on(work(args))
}

async fn work(args: Args) -> Result<Said> {
    let place = args.place;
    // Reads files and nothing else, whoever else is there.
    if let Command::Check { path, entry } = args.command {
        return check(path.or(place.profile), entry);
    }
    let is_new = matches!(args.command, Command::Create { .. });
    let way = Way::to(&place, is_new).await?;
    let service = &way.service;
    let change = |applied: Applied| {
        let text = words::applied(&applied);
        Said::new(&applied, text)
    };
    Ok(match args.command {
        Command::Check { .. } => return Err(Error::failed("Nothing was checked.")),
        Command::Show { computer } => {
            let setup = setup(&way, computer.as_deref()).await?;
            let text = toml::to_string_pretty(&setup).map_err(|e| Error::failed(e.to_string()))?;
            Said::new(&setup, text)
        }
        Command::Get { key, computer } => {
            let setup = setup(&way, computer.as_deref()).await?;
            let value = keys::value(&setup, &key)?;
            let text = words::value(&value);
            Said::new(&value, text)
        }
        Command::Set {
            key,
            value,
            computers,
        } => {
            let computers = computers.computers(&way).await?;
            change(way.apply(&[keys::set(&key, &value, computers)]).await?)
        }
        Command::Unset { key, computers } => {
            let computers = computers.computers(&way).await?;
            change(way.apply(&[Change::Unset { key, computers }]).await?)
        }
        Command::Add {
            key,
            item,
            does,
            computers,
        } => {
            let computers = computers.computers(&way).await?;
            let new = keys::add(&key, item.as_deref(), &does, computers)?;
            change(way.apply(&[new]).await?)
        }
        Command::Remove {
            key,
            item,
            computers,
        } => {
            let computers = computers.computers(&way).await?;
            change(way.apply(&[keys::remove(&key, &item, computers)?]).await?)
        }
        Command::Apply { file } => {
            let changes: Vec<Change> = read_json(&file, "a list of changes")?;
            change(way.apply(&changes).await?)
        }
        Command::Folder { path } => {
            let folder = way.folder(&paths::in_home(&path)?).await?;
            let text = match &folder.state {
                FolderState::Inherited { from } => format!("inherited from {from}"),
                state => state.value().into(),
            };
            Said::new(&folder, text)
        }
        Command::Keep { folder, wait } => {
            let folder = paths::in_home(&folder)?;
            let kept = way.run(Start::Keep(&folder), wait).await?;
            way.say_that_nothing_moved().await?;
            kept
        }
        Command::StopKeeping { folder } => {
            let path = paths::in_home(&folder)?;
            service.stop_keeping(&path).await?;
            let folder = way.folder(&path).await?;
            let text = match folder.until_reboot {
                true => format!("{path} stays until the next restart."),
                false => format!("{path} isn't kept any more."),
            };
            Said::new(&folder, text)
        }
        Command::Create { name, computer } => {
            let computer = match computer {
                Some(computer) => computer,
                None => own_name()?,
            };
            doma_profile::check_computer_name(&computer)?;
            service.create(&name, &computer).await?;
            let path = paths::absolute(&way.folder)?;
            let text = format!("{name} is in {}.", path.display());
            Said::new(&json!({"path": path, "computer": computer}), text)
        }
        Command::Status => {
            let status = way.status().await?;
            let text = words::status(&status);
            Said::new(&status, text)
        }
        Command::Diff { id } => {
            let diff = way.versions()?.diff(&id).await?;
            Said::new(&json!({"diff": diff}), diff)
        }
        Command::Commit { message, id } => {
            let version = way
                .versions()?
                .commit(message.as_deref().unwrap_or_default(), &id)
                .await?;
            Said::new(&json!({"version": version}), version)
        }
        Command::Push(wait) => way.run(Start::Push, wait).await?,
        Command::Look(wait) => way.run(Start::Look, wait).await?,
        Command::Incoming => {
            let incoming = way.versions()?.incoming().await?;
            let text = words::incoming(&incoming);
            Said::new(&incoming, text)
        }
        Command::GetChanges {
            answers,
            answer,
            wait,
        } => {
            let mut all: Vec<Answer> = match answers {
                Some(file) => read_json(&file, "a list of answers")?,
                None => Vec::new(),
            };
            for answer in answer {
                all.push(one_answer(&answer)?);
            }
            way.run(Start::GetChanges(&all), wait).await?
        }
        Command::Build(wait) => {
            let said = way.run(Start::Build, wait).await?;
            if !wait.no_wait {
                // A build of the system can end before them.
                let status = service.when_apps_are_there().await?;
                if let Some(error) = service::not_there(&status) {
                    return Err(error);
                }
            }
            said
        }
        Command::Activate { snapshot, wait } => {
            let snapshot = match snapshot {
                Some(snapshot) => whole_id(&snapshot)?,
                None => {
                    let status = way.status().await?;
                    let Some(snapshot) = ready(&status)? else {
                        let text = words::nothing_to_activate(&status);
                        return Ok(Said::new(&json!({"job": null}), text));
                    };
                    snapshot
                }
            };
            way.run(Start::Activate(&snapshot), wait).await?
        }
        Command::Versions { limit } => {
            let versions = way.versions()?.versions(limit).await?;
            let text = words::versions(&versions);
            Said::new(&versions, text)
        }
        Command::Compare { version } => {
            let visit = way.versions()?.compare(&version).await?;
            let text = words::visit(&visit);
            Said::new(&visit, text)
        }
        Command::Visit { version, wait } => way.run(Start::Visit(&version), wait).await?,
        Command::EndVisit(wait) => way.run(Start::EndVisit, wait).await?,
        Command::KeepVersion => {
            let version = way.versions()?.keep_version().await?;
            Said::new(&json!({"version": version}), version)
        }
        Command::Open {
            source,
            computer,
            build,
        } => {
            let source = paths::source(&source)?;
            let build = build.map(|build| paths::build(&build)).transpose()?;
            let computer = computer.unwrap_or_default();
            let opened = service.open(&source, &computer, build.as_deref());
            let mut opened = opened.await?;
            if opened.unchecked == Some(Unchecked::NotYet) && !opened.snapshot.is_empty() {
                note("Checking whether its Doma build is an official release");
                // Without an answer, the review says that nobody has checked it.
                if let Ok(checked) = service.check_build(&opened.snapshot).await {
                    opened = checked;
                }
            }
            let text = words::opened(&opened);
            Said::new(&opened, text)
        }
        Command::Try { snapshot, wait } => {
            let snapshot = whole_name(&snapshot)?;
            way.run(Start::Try(&snapshot), wait).await?
        }
        Command::Use {
            snapshot,
            mut computers,
            wait,
        } => {
            let snapshot = whole_name(&snapshot)?;
            if computers.is_empty() {
                computers.extend(way.status().await?.computer);
            }
            way.run(Start::Use(&snapshot, &computers), wait).await?
        }
        Command::SaveAs { snapshot, folder } => {
            let path = paths::absolute(&folder)?;
            let snapshot = whole_name(&snapshot)?;
            let target = path.to_string_lossy();
            service.save_as(&snapshot, &target).await?;
            let text = format!("Saved in {target}.");
            Said::new(&json!({"path": path}), text)
        }
        Command::Share {
            form,
            to,
            extra,
            passphrase,
            unencrypted,
            leave_out,
            mode,
            yes,
            wait,
        } => {
            let target = match to {
                // The address of a repository can be a path as well, and Git knows what to do with that.
                Some(to) if form == Form::Git => Some(paths::source(&to)?),
                Some(to) => Some(
                    paths::absolute(Path::new(&to))?
                        .to_string_lossy()
                        .into_owned(),
                ),
                None => None,
            };
            let request = ShareRequest {
                form: name_of(form),
                target,
                extra: extra
                    .iter()
                    .map(|p| paths::in_home(p))
                    .collect::<Result<_>>()?,
                unencrypted,
                leave_out,
                mode: mode.map(name_of),
                drive: None,
            };
            let words = passphrase.map(|file| read_text(&file)).transpose()?;
            let words = words
                .as_deref()
                .map(|text| text.trim_end_matches(['\r', '\n']));
            let review = service.review_share(&request, words).await?;
            if !yes {
                let text = words::review(&review);
                return Ok(Said::new(&review, text));
            }
            for warning in &review.warnings {
                note(&warning.text);
            }
            way.run(Start::Share(&review.id), wait).await?
        }
    })
}

/// The build of the profile as it is now. `None` if nothing has to be activated.
fn ready(status: &Status) -> Result<Option<String>> {
    let built = status.pending.iter().find_map(|p| p.snapshot.clone());
    if built.is_some() {
        return Ok(built);
    }
    // What only shows at the next start is active already, and most apps are there as soon as they can be.
    let counts = |p: &&Pending| !p.shows_at_next_start() && p.app_of_the_set().is_none();
    let waits: Vec<&Pending> = status.pending.iter().filter(counts).collect();
    if waits.is_empty() {
        return Ok(None);
    }
    Err(
        match waits.iter().any(|p| p.state == PendingState::Building) {
            true => Error::new(
                "busy",
                "It is still being built. \"doma profile build\" waits for its end.",
            ),
            false => Error::not_found(
                "Your profile isn't built yet as it is now. Run \"doma profile build\" first.",
            ),
        },
    )
}

fn name_of(value: impl ValueEnum) -> String {
    let name = value.to_possible_value();
    name.map(|name| name.get_name().to_owned())
        .unwrap_or_default()
}

async fn setup(way: &Way, computer: Option<&str>) -> Result<doma_profile::Setup> {
    match computer {
        None => way.service.setup().await,
        // The service knows only the setup of its own computer. The files have all of them.
        computer => Ok(Profile::load(&way.folder, None)?.setup(computer)?),
    }
}

fn check(path: Option<PathBuf>, entry: Option<String>) -> Result<Said> {
    let path = path.map_or_else(paths::profile, Ok)?;
    let path = paths::on_disk(&path.to_string_lossy())?;
    let (root, entry) = match (path.is_file(), entry) {
        (true, None) => {
            let root = path
                .parent()
                .filter(|folder| !folder.as_os_str().is_empty());
            let name = path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned());
            (root.unwrap_or(Path::new(".")).to_owned(), name)
        }
        (_, entry) => (path, entry),
    };
    if !root.is_dir() {
        return Err(Error::not_found(format!(
            "There is no folder {}.",
            root.display()
        )));
    }
    let (problems, notices) = match Profile::load(&root, entry.as_deref()) {
        Ok(profile) => {
            // Every computer is checked by loading. What is worth a word can differ between them.
            let mut computers: Vec<Option<String>> =
                profile.computers().into_iter().map(Some).collect();
            if computers.is_empty() {
                computers.push(None);
            }
            let mut notices = Vec::new();
            for computer in &computers {
                for notice in profile.notices(computer.as_deref()) {
                    if !notices.contains(&notice) {
                        notices.push(notice);
                    }
                }
            }
            (Vec::new(), notices)
        }
        Err(problems) => (problems.0, Vec::new()),
    };
    let ok = problems.is_empty();
    let whole = json!({"ok": ok, "problems": problems, "notices": notices});
    for line in problems.iter().chain(&notices) {
        note(&line.to_string());
    }
    let text = if ok { "The profile is fine." } else { "" };
    Ok(Said::new(&whole, text).exit(if ok { 0 } else { 7 }))
}

fn own_name() -> Result<String> {
    let name = std::fs::read_to_string("/proc/sys/kernel/hostname").unwrap_or_default();
    let name = name
        .trim()
        .split('.')
        .next()
        .unwrap_or_default()
        .to_lowercase();
    match doma_profile::check_computer_name(&name) {
        Ok(()) => Ok(name),
        Err(_) => Err(Error::new(
            "choose-computer",
            "This computer has no name that a profile can use. Give it one with --computer.",
        )),
    }
}

fn one_answer(text: &str) -> Result<Answer> {
    let answer = text.rsplit_once('=').map(|(question, keep)| Answer {
        question: question.into(),
        keep: keep.into(),
    });
    answer
        .filter(|a| ["here", "there", "both"].contains(&a.keep.as_str()))
        .ok_or_else(|| {
            Error::new(
                "unsupported",
                format!("\"{text}\" isn't an answer. Write the question's ID and here, there or both, such as 1a2b=here."),
            )
        })
}

/// A file, or the input for a hyphen.
pub fn read_text(file: &Path) -> Result<String> {
    if file == Path::new("-") {
        let mut text = String::new();
        let read = std::io::stdin().read_to_string(&mut text);
        read.map_err(Error::reading(Path::new("The input")))?;
        return Ok(text);
    }
    std::fs::read_to_string(file).map_err(Error::reading(file))
}

pub fn read_json<T: serde::de::DeserializeOwned>(file: &Path, what: &str) -> Result<T> {
    let text = read_text(file)?;
    serde_json::from_str(&text)
        .map_err(|e| Error::refused(format!("{} isn't {what} in JSON: {e}.", file.display())))
}

/// The ID of a snapshot from its first digits, 8 or more.
fn whole_id(given: &str) -> Result<String> {
    id_in(&paths::state()?.join("snapshots"), given)
}

fn id_in(store: &Path, given: &str) -> Result<String> {
    let digits = given.strip_prefix("sha256-").unwrap_or(given);
    if !(8..=64).contains(&digits.len()) || !is_hex(digits) {
        return Err(Error::not_found(format!(
            "\"{given}\" isn't the ID of a snapshot. Give at least 8 of its digits."
        )));
    }
    let start = format!("sha256-{digits}");
    if digits.len() == 64 {
        return Ok(start);
    }
    match names_in(store, &start).as_slice() {
        [one] => Ok(one.clone()),
        [] => Err(Error::not_found(format!("There is no snapshot {given}."))),
        several => Err(Error::new(
            "ambiguous",
            format!(
                "{given} is the beginning of {} snapshots. Give more digits.",
                several.len()
            ),
        )),
    }
}

/// The name of an opened profile: its ID, a plus, and what stands for the files that came along. Of both, the first
/// digits are enough. Without the second part, it has to be clear which files are meant, because the ID doesn't say.
fn whole_name(given: &str) -> Result<String> {
    name_in(&paths::state()?.join("snapshots"), given)
}

fn name_in(store: &Path, given: &str) -> Result<String> {
    let (id, beside) = match given.split_once('+') {
        Some((id, beside)) => (id, Some(beside)),
        None => (given, None),
    };
    let id = id_in(store, id)?;
    let digits = beside.unwrap_or_default();
    if !is_hex(digits) || digits.len() > 64 || (beside.is_some() && digits.len() < 8) {
        return Err(Error::not_found(format!(
            "\"{given}\" isn't the name of an opened profile. Give at least 8 digits behind the plus."
        )));
    }
    if digits.len() == 64 {
        return Ok(format!("{id}+{digits}"));
    }
    let mut found = names_in(&store.join(".along").join(&id), digits);
    // Next to them is a note about which one came last.
    found.retain(|name| name.len() == 64 && is_hex(name));
    match (found.as_slice(), beside) {
        ([one], _) => Ok(format!("{id}+{one}")),
        // The service knows whether there is such a snapshot at all.
        ([], None) => Ok(id),
        ([], Some(_)) => Err(Error::not_found(format!(
            "There is no opened profile {given}. Open its source again."
        ))),
        (_, _) => Err(Error::new(
            "ambiguous",
            format!(
                "{given} was opened more than once, from other places or with other files. Use the whole name that \
                 \"doma profile open\" gave you."
            ),
        )),
    }
}

fn is_hex(digits: &str) -> bool {
    digits.bytes().all(|b| b.is_ascii_hexdigit())
}

fn names_in(folder: &Path, start: &str) -> Vec<String> {
    let names = std::fs::read_dir(folder).into_iter().flatten().flatten();
    let names = names.filter_map(|entry| entry.file_name().into_string().ok());
    names.filter(|name| name.starts_with(start)).collect()
}

#[cfg(test)]
mod tests {
    use super::{id_in, name_in};
    use std::path::Path;

    #[test]
    fn the_name_of_an_opened_profile_has_two_parts() {
        let (id, beside) = ("a1".repeat(32), "0c".repeat(32));
        let nowhere = Path::new("/nowhere");
        for name in [id.clone(), format!("{id}+{beside}")] {
            let whole = format!("sha256-{name}");
            assert_eq!(name_in(nowhere, &whole).unwrap(), whole);
            assert_eq!(name_in(nowhere, &name).unwrap(), whole);
        }
        for wrong in ["a1", "sha256-", "../a1a1a1a1", "a1a1a1a1+b2+c3"] {
            assert_eq!(id_in(nowhere, wrong).unwrap_err().code, "not-found");
            assert_eq!(name_in(nowhere, wrong).unwrap_err().code, "not-found");
        }
    }

    #[test]
    fn a_short_name_never_leads_to_files_that_nobody_chose() {
        let store = tempfile::tempdir().unwrap();
        let id = format!("sha256-{}", "a1".repeat(32));
        let (first, second) = ("0c".repeat(32), "0d".repeat(32));
        let open = |beside: &str| {
            std::fs::create_dir_all(store.path().join(".along").join(&id).join(beside)).unwrap();
        };
        std::fs::create_dir(store.path().join(&id)).unwrap();
        open(&first);
        std::fs::write(store.path().join(".along").join(&id).join("latest"), "").unwrap();
        let name = |given: &str| name_in(store.path(), given);
        assert_eq!(name("a1a1a1a1").unwrap(), format!("{id}+{first}"));

        open(&second);
        assert_eq!(name("a1a1a1a1").unwrap_err().code, "ambiguous");
        assert_eq!(name(&id).unwrap_err().code, "ambiguous");
        let short = "sha256-a1a1a1a1a1a1+0c0c0c0c0c0c";
        assert_eq!(name(short).unwrap(), format!("{id}+{first}"));
        assert_eq!(name("a1a1a1a1+0e0e0e0e").unwrap_err().code, "not-found");
    }
}
