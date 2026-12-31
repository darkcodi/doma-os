//! `doma keys`: what programs and people at a terminal can ask of Doma Keys (docs/DOMA_KEYS.md). **It decides nothing.** The service finds out
//! who has started this command, and asks the owner in a window of its own before a value comes out.

mod lying;

use crate::error::{Error, Result};
use crate::output::Said;
use clap::Subcommand;
use doma_key_programs::moving::{self, Failed, Places, Plan, Which};
use doma_key_programs::{cargo, credential, env, prompt, run as command};
use doma_keys::one_password::Standing;
use doma_keys::{
    Client, Find, Kind, Name, NewEntry, Refusal, Secret, State, Status, Travel, Values, Wants, Why,
    field, github,
};
use serde_json::{Value, json};
use std::io::{ErrorKind, IsTerminal, Read};
use std::path::{Path, PathBuf};
use std::process::Command as Program;
use zeroize::Zeroizing;

#[derive(Debug, clap::Args)]
pub struct Args {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Say whether Doma Keys is open, and what is the matter with it
    Status,
    /// Show the names of SSH keys, tokens and projects. Never prints a value
    List,
    /// Put a token or a value of a project in. It comes from the input, or somebody types it
    Add(Add),
    /// Print a value, after a question
    Get(Get),
    /// Start a command with the values of the project in this folder, after a question
    Run(Run),
    /// Move the token of gh, those of Cargo or the keys of a .env file into Doma Keys, or put them back
    Move(Move),
    /// Say which keys lie around in your files, where every program can read them. Never prints a key
    Lying(lying::Args),
    /// Open it with your password, such as over SSH
    Unlock,
    /// Close it now. It opens again with your password
    Lock,
}

#[derive(Debug, clap::Args)]
struct Add {
    /// Its name in Doma Keys, such as "Claude API". With --project, the name of the value, such as DATABASE_URL
    name: String,
    /// The program that asks for it: gh, cargo, cargo:NAME, git:https://git.example.org, docker:ghcr.io
    #[arg(long = "for", value_name = "PROGRAM", conflicts_with = "project")]
    of: Option<String>,
    /// The server that it is for
    #[arg(long, conflicts_with = "project")]
    server: Option<String>,
    /// The name of the account there
    #[arg(long, conflicts_with = "project")]
    user: Option<String>,
    /// It is a value of the project in this folder
    #[arg(long, value_name = "FOLDER", num_args = 0..=1, default_missing_value = ".")]
    project: Option<PathBuf>,
    /// Take the place of another value that is there. That one stays among the earlier ones
    #[arg(long)]
    replace: bool,
}

#[derive(Debug, clap::Args)]
struct Get {
    /// The name of the entry, or ENTRY/VALUE for one value of a project
    name: String,
    /// One value of a project, such as DATABASE_URL, or user and website of a token
    value: Option<String>,
}

#[derive(Debug, clap::Args)]
struct Run {
    /// Take what this file names, such as .env.production, and not .env
    #[arg(long, value_name = "FILE", conflicts_with = "entry")]
    file: Option<PathBuf>,
    /// Take all values of this entry
    #[arg(long, value_name = "NAME")]
    entry: Option<String>,
    /// The command and its words, after --
    #[arg(
        required = true,
        trailing_var_arg = true,
        allow_hyphen_values = true,
        value_name = "COMMAND"
    )]
    command: Vec<std::ffi::OsString>,
}

#[derive(Debug, clap::Args)]
struct Move {
    /// gh, cargo, or a file such as .env
    what: String,
    /// Put it back where it was
    #[arg(long, conflicts_with_all = ["replace"])]
    back: bool,
    /// Of a .env file, take all values and not only what looks like a key
    #[arg(long, conflicts_with = "back")]
    all: bool,
    /// Take the place of another value in Doma Keys. That one stays among the earlier ones
    #[arg(long)]
    replace: bool,
    /// Only say what would change
    #[arg(long)]
    dry_run: bool,
}

pub fn run(args: Args) -> Result<Said> {
    doma_key_programs::keep_out();
    match args.command {
        Command::Status => status(),
        Command::List => list(),
        Command::Add(args) => add(&args),
        Command::Get(args) => get(&args),
        Command::Run(args) => start(&args),
        Command::Move(args) => shift(&args),
        Command::Lying(args) => lying::run(&args),
        Command::Unlock => unlock(),
        Command::Lock => {
            let mut keys = connect()?;
            keys.ask(&doma_keys::Request::Lock).map_err(refused)?;
            Ok(Said::new(
                &json!({ "locked": true }),
                "Doma Keys is locked.",
            ))
        }
    }
}

fn connect() -> Result<Client> {
    Client::connect().map_err(refused)
}

/// Why Doma Keys didn't do it, with an exit code of the table.
fn refused(why: Refusal) -> Error {
    let said = why.to_string();
    match why {
        Refusal::NotThere => Error::new(
            "unavailable",
            "Doma Keys isn't there. Is it turned off in the profile, or is this another computer?",
        ),
        Refusal::Locked => Error::new(
            "locked",
            "Doma Keys is locked. It opens with the screen, or with “doma keys unlock”.",
        ),
        Refusal::NoSuchEntry => Error::not_found(said),
        Refusal::Several => Error::new("ambiguous", said),
        Refusal::NotKnown => Error::failed(said),
        Refusal::No | Refusal::Nobody => Error::new("denied", said),
        _ => Error::refused(said),
    }
}

/// A name that somebody has chosen, for the terminal.
fn plain(text: &str) -> String {
    let odd = |c: char| c.is_control() || ('\u{200b}'..='\u{206f}').contains(&c);
    text.chars()
        .map(|c| if odd(c) { '?' } else { c })
        .take(120)
        .collect()
}

fn status() -> Result<Said> {
    let status = connect()?.status().map_err(refused)?;
    let mut json = serde_json::to_value(&status).unwrap_or_default();
    json["is-open"] = status.is_open().into();
    let mut text = words(&status);
    if let Some(places) = Places::of_the_owner() {
        let (gh, cargo) = (moving::gh_is(&places), moving::cargo_is(&places));
        // The profile has turned it off, and somebody hasn't put the token back before.
        let is_off = gh == moving::Uses::DomaKeys && !places.socket.exists();
        for (name, program, uses) in [("gh", "gh", gh), ("cargo", "Cargo", cargo)] {
            json[name] = match uses {
                moving::Uses::Nothing => continue,
                moving::Uses::DomaKeys if name == "gh" && is_off => "is-turned-off",
                moving::Uses::DomaKeys => "asks-doma-keys",
                moving::Uses::AFile(_) => "has-a-token-in-a-file",
                moving::Uses::TheKeyring => "has-a-token-in-the-keyring",
            }
            .into();
            text += &match uses {
                moving::Uses::AFile(file) => format!(
                    "\n{program} has a token in {file}, where every program can read it. “doma keys move {name}” moves it here."
                ),
                moving::Uses::TheKeyring => format!(
                    "\n{program} has a token in the keyring, and sees it. “doma keys move {name}” moves it here."
                ),
                _ if name == "gh" && is_off => {
                    "\ngh asks Doma Keys for its token, and that is turned off in your profile. “doma keys move gh --back” puts the token back."
                        .into()
                }
                _ => format!("\n{program} gets its token from here."),
            };
        }
    }
    Ok(Said::new(&json, text))
}

/// What a person wants to know about it, in the order in which it matters.
fn words(status: &Status) -> String {
    let mut lines = vec![match status.state {
        State::New => "There is nothing in Doma Keys yet. It begins when you sign in the next time.".into(),
        State::Opening => "Doma Keys is just opening.".to_owned(),
        State::Open => "Doma Keys is open.".into(),
        State::Locked => {
            "Doma Keys is locked. It opens with the screen, or with “doma keys unlock”.".into()
        }
        State::OtherPassword => {
            "Your password was changed while Doma Keys was locked. The window of Doma Keys takes the old one once, or your 24 words.".into()
        }
        State::Damaged => {
            "The file that opens Doma Keys is damaged. Your entries are still there, and the 24 words open them, in the window of Doma Keys."
                .into()
        }
        State::Other => "Doma Keys is newer than this command, which can't say how it is.".into(),
    }];
    if status.is_open() {
        lines.extend(match &status.travel {
            Travel::NoWords => Some(
                "Your entries are only on this computer, and one forgotten password would lose them. Tools › Computers… in the window takes your 24 words."
                    .into(),
            ),
            Travel::Found { by, .. } if by.is_empty() => Some(
                "Another computer has entries in your repository. Tools › Computers… in the window brings them here.".into(),
            ),
            Travel::Found { by, .. } => Some(format!(
                "{} has entries in your repository. Tools › Computers… in the window brings them here.",
                plain(by)
            )),
            Travel::OnlyHere { why } => Some(match why {
                Why::NoRepository => "Your entries stay on this computer, because your profile has no repository.",
                Why::NotPrivate => "Your entries stay on this computer, because everybody can read your repository.",
                Why::NobodyKnows => "Your entries stay on this computer until you say in the window that only you can read your repository.",
                Why::Removed => "Another of your computers has taken this one off the list, so your entries stay here.",
                Why::MayNotSend => "Your entries stay on this computer, because its key can't write to your repository yet.",
                Why::Other => "Your entries stay on this computer.",
            }.into()),
            Travel::Together { waits: true, .. } => {
                Some("Something here hasn't got to your other computers yet.".into())
            }
            Travel::Together { .. } => Some("Your other computers have the same entries.".into()),
            Travel::Other => None,
        });
        lines.extend(at_1password(status.one_password).map(Into::into));
    }
    if !status.problem.is_empty() {
        lines.push(plain(&status.problem));
    }
    lines.join("\n")
}

/// Whose account it is, and what is the matter with it, is in the window and nowhere else.
fn at_1password(standing: Standing) -> Option<&'static str> {
    match standing {
        Standing::Off | Standing::Other => None,
        Standing::Same => Some("It is the same as 1Password."),
        Standing::Looks => Some("It is looking in 1Password right now."),
        Standing::Waits => Some(
            "1Password can't be asked right now, such as without a network or while its app is closed. Doma goes on once it can.",
        ),
        Standing::WantsYou => {
            Some("1Password needs you. Tools › 1Password… in the window says what for.")
        }
    }
}

fn list() -> Result<Said> {
    let names = connect()?.names().map_err(refused)?;
    let one = |name: &Name| {
        json!({
            "kind": name.kind,
            "name": name.title,
            "values": name.values,
            "ends": name.ends.map(|day| day.to_string()),
            "from": name.from,
        })
    };
    let json: Vec<Value> = names.iter().map(one).collect();
    Ok(Said::new(&json, table(&names)))
}

fn table(names: &[Name]) -> String {
    if names.is_empty() {
        return "Doma Keys has no SSH key, no token and no project. Logins don't show here.".into();
    }
    let mut lines = Vec::new();
    for kind in [Kind::SshKey, Kind::Token, Kind::Project] {
        let own: Vec<&Name> = names.iter().filter(|name| name.kind == kind).collect();
        if own.is_empty() {
            continue;
        }
        if !lines.is_empty() {
            lines.push(String::new());
        }
        lines.push(kind.several().to_owned());
        let widest = own.iter().map(|name| plain(&name.title).chars().count());
        let widest = widest.max().unwrap_or_default();
        for name in own {
            let title = plain(&name.title);
            let more = match (&name.values[..], name.ends) {
                ([], None) => vec![String::new()],
                ([], Some(day)) => vec![format!("ends on {}", day.strftime("%-d %B %Y"))],
                (values, _) => wrapped(values, WIDTH.saturating_sub(widest + 4)),
            };
            for (number, more) in more.iter().enumerate() {
                let title = if number == 0 { title.as_str() } else { "" };
                lines.push(format!("  {title:widest$}  {more}").trim_end().to_owned());
            }
        }
    }
    lines.join("\n")
}

/// So wide is a terminal at least.
const WIDTH: usize = 80;

/// The names of values, with as many in each line as fit.
fn wrapped(names: &[String], width: usize) -> Vec<String> {
    let mut lines = vec![String::new()];
    for (number, name) in names.iter().enumerate() {
        let comma = if number + 1 < names.len() { "," } else { "" };
        let name = format!("{}{comma}", plain(name));
        let last = lines.last_mut().expect("there is always one");
        if last.is_empty() {
            *last = name;
        } else if last.chars().count() + 1 + name.chars().count() < width {
            last.push(' ');
            last.push_str(&name);
        } else {
            lines.push(name);
        }
    }
    lines
}

/// From another program, or typed by somebody.
fn secret(question: &str) -> Result<Secret> {
    let mut input = std::io::stdin();
    if input.is_terminal() {
        return prompt::hidden(question).map_err(|error| match error.kind() {
            ErrorKind::Interrupted | ErrorKind::UnexpectedEof => {
                Error::new("denied", "Nothing was done.")
            }
            _ => Error::failed(format!("Nobody can be asked for it: {error}.")),
        });
    }
    let mut text = Zeroizing::new(String::with_capacity(1 << 20));
    let read = input.by_ref().take(1 << 20).read_to_string(&mut text);
    read.map_err(|error| Error::failed(format!("The input can't be read: {error}.")))?;
    // `echo` puts a line break at the end, and no key ends with one.
    Ok(Secret::new(text.trim_end_matches(['\n', '\r'])))
}

fn add(args: &Add) -> Result<Said> {
    let mut keys = connect()?;
    let what = |secret: Secret| -> Result<NewEntry> {
        if let Some(folder) = &args.project {
            let folder = folder.canonicalize().map_err(Error::reading(folder))?;
            let of = folder.file_name().unwrap_or_default().to_string_lossy();
            let values = [(args.name.clone(), secret)];
            return Ok(NewEntry::project(&of, &folder.to_string_lossy(), values));
        }
        let new = of_a_program(args, secret)?;
        Ok(match &args.user {
            Some(user) => new.with(field::USER, user),
            None => new,
        })
    };
    // What is wrong with the words, before somebody types something secret.
    what(Secret::new("x"))?;
    let secret = secret(&format!("{} (it doesn't show): ", plain(&args.name)))?;
    if secret.is_empty() {
        return Err(Error::refused("There is nothing in it."));
    }
    let new = what(secret)?;
    let title = new.plain(field::TITLE).to_owned();
    let kept = keys.keep(new, args.replace).map_err(|why| match why {
        Refusal::OtherValue(_) => Error::refused(format!(
            "“{}” has another value already. --replace takes its place, and the old one stays among the earlier ones.",
            plain(&title)
        )),
        why => refused(why),
    })?;
    let mut said = Said::new(
        &json!({ "id": kept.id, "name": title, "is-new": kept.is_new }),
        format!("Doma Keys has it now, in “{}”.", plain(&title)),
    );
    if keys
        .status()
        .is_ok_and(|status| status.travel == Travel::NoWords)
    {
        said.add(
            "Your 24 words aren't typed yet, and until then one forgotten password would lose it: Tools › Computers… in Doma Keys.",
        );
    }
    Ok(said)
}

/// A token, with the origin under which its program looks for it.
fn of_a_program(args: &Add, secret: Secret) -> Result<NewEntry> {
    let name = args.name.as_str();
    let server = args.server.as_deref();
    let Some(of) = args.of.as_deref() else {
        // The same name again is the same entry.
        let from = format!("name:{name}");
        return Ok(NewEntry::token(
            name,
            &from,
            server.unwrap_or_default(),
            secret,
        ));
    };
    let new = match of.split_once(':') {
        None if of == "gh" => NewEntry::token(name, github::TOKEN, "api.github.com", secret),
        None if of == "cargo" => cargo::entry(cargo::CRATES_IO, "crates.io", secret),
        Some(("cargo", registry)) => {
            let server = server.ok_or_else(|| {
                Error::refused(
                    "Say with --server which server this registry has, such as crates.example.org.",
                )
            })?;
            cargo::entry(registry, server, secret)
        }
        Some(("git", address)) if address.contains("://") => credential::entry(address, "", secret),
        Some((program, rest))
            if !program.is_empty() && !rest.is_empty() && !rest.starts_with("//") =>
        {
            NewEntry::token(name, of, server.unwrap_or(rest), secret)
        }
        _ => {
            return Err(Error::refused(
                "Doma Keys knows no such program. It is gh, cargo, or a word and a server, such as git:https://git.example.org.",
            ));
        }
    };
    Ok(new.with(field::TITLE, name))
}

fn get(args: &Get) -> Result<Said> {
    let mut keys = connect()?;
    let mut give = |find: Find, of: &[&str]| keys.give(find, of, Wants::Print);
    let of: Vec<&str> = args.value.iter().map(String::as_str).collect();
    let (whole, value) = (args.name.clone(), args.value.as_deref());
    let mut given = give(Find::Title(whole.clone()), &of);
    // Nobody is asked about a name that isn't there.
    if let (Err(Refusal::NoSuchEntry), None, Some((entry, name))) =
        (&given, value, env::parse_reference(&whole))
    {
        given = give(Find::Title(entry.into()), &[name]);
    }
    if matches!(given, Err(Refusal::NoSuchEntry | Refusal::Several)) {
        given = match give(Find::From(whole), &of) {
            Err(Refusal::NoSuchEntry) => given,
            other => other,
        };
    }
    let given = given.map_err(refused)?;
    let json: serde_json::Map<String, Value> = given
        .iter()
        .map(|(name, value)| (name.clone(), value.reveal().into()))
        .collect();
    let text = match &given[..] {
        [(_, one)] => one.reveal().to_owned(),
        several => {
            let line = |(name, value): &(String, Secret)| {
                format!("{name}={}", *env::written(value.reveal()))
            };
            several.iter().map(line).collect::<Vec<_>>().join("\n")
        }
    };
    Ok(Said::new(&json, text))
}

fn start(args: &Run) -> Result<Said> {
    let (program, words) = args.command.split_first().expect("clap wants one word");
    let shown: Vec<String> = args
        .command
        .iter()
        .map(|word| word.to_string_lossy().into_owned())
        .collect();
    let folder = std::env::current_dir()
        .map_err(|error| Error::failed(format!("This folder can't be read: {error}.")))?;
    let from = command::From {
        folder,
        file: args.file.as_deref(),
        entry: args.entry.as_deref(),
    };
    let values: Values =
        command::gather(&mut connect()?, &from, &shown.join(" ")).map_err(|why| match why {
            command::Missing::Keys(why) => refused(why),
            command::Missing::Odd(why) => Error::not_found(why),
        })?;
    let mut command = Program::new(program);
    command.args(words);
    match command::run(command, &values) {
        // Whoever has started this wants to know how the command ended, and nothing else.
        Ok(exit) => Ok(Said::nothing().exit(u8::try_from(exit).unwrap_or(1))),
        Err(error) => {
            let why = match error.kind() {
                ErrorKind::NotFound => "There is no such program".to_owned(),
                _ => format!("It can't be started: {error}"),
            };
            Err(Error::not_found(format!(
                "{}: {why}.",
                plain(&program.to_string_lossy())
            )))
        }
    }
}

fn failed(why: Failed) -> Error {
    match why {
        Failed::Keys(why) => refused(why),
        Failed::OtherValue(_) => Error::refused(format!(
            "{why} With --replace, the one from the file counts, and the other one stays among the earlier ones."
        )),
        Failed::Odd(why) => Error::refused(why),
        Failed::Meanwhile(_) => Error::new("changed", why.to_string()),
        why => Error::new("cannot-write", why.to_string()),
    }
}

fn shift(args: &Move) -> Result<Said> {
    let places = Places::of_the_owner().ok_or_else(|| Error::failed("There is no home folder."))?;
    let file = Path::new(&args.what);
    let file = std::path::absolute(file).map_err(Error::reading(file))?;
    if args.back {
        return back(args, &places, &file);
    }
    let plan = match args.what.as_str() {
        "gh" => moving::gh(&places),
        "cargo" => moving::cargo(&places),
        _ => {
            let which = if args.all { Which::All } else { Which::Keys };
            moving::env(&places, &file, which)
        }
    };
    let plan = plan.map_err(failed)?;
    if plan.is_empty() {
        let mut said = Said::new(
            &json!({ "moved": [], "changes": [] }),
            match args.what.as_str() {
                "gh" => {
                    "gh has no token of its own. If it isn't signed in, do that first, with “gh auth login”."
                }
                "cargo" => "Cargo has no token of its own that could move.",
                _ => "Nothing in this file looks like a key. --all moves every value.",
            },
        );
        plan.notes().for_each(|note| said.add(note));
        return Ok(said);
    }
    let changes: Vec<&str> = plan.says().collect();
    if args.dry_run {
        return Ok(planned(&plan));
    }
    let moved = plan.run(&mut connect()?, args.replace).map_err(failed)?;
    let names: Vec<String> = moved.entries.iter().map(|name| plain(name)).collect();
    let json = json!({
        "moved": moved.entries,
        "changes": if moved.waits_for_words { Vec::new() } else { changes.clone() },
        "waits-for-words": moved.waits_for_words,
        "stays-in-the-keyring": moved.stays_in_the_keyring,
    });
    let mut said = match &names[..] {
        [] => Said::new(&json, "It is in Doma Keys already."),
        names => Said::new(
            &json,
            format!("Doma Keys has it now, in “{}”.", names.join("” and “")),
        ),
    };
    if moved.waits_for_words {
        said.add(
            "It stays in its file, too, until you have typed your 24 words: Tools › Computers… in Doma Keys. Then do this again.",
        );
        return Ok(said);
    }
    changes.iter().for_each(|change| said.add(change));
    if moved.stays_in_the_keyring {
        said.add("A copy of the token is still in the keyring, because gh couldn't take it out.");
    }
    plan.notes().for_each(|note| said.add(note));
    Ok(said)
}

fn planned(plan: &Plan) -> Said {
    let entries: Vec<&str> = plan
        .entries()
        .iter()
        .map(|entry| entry.plain(field::TITLE))
        .collect();
    let changes: Vec<&str> = plan.says().collect();
    let mut said = Said::new(
        &json!({ "would-move": entries, "changes": changes }),
        "Nothing has changed yet. This would happen:",
    );
    for entry in &entries {
        said.add(&format!("Doma Keys gets “{}”.", plain(entry)));
    }
    changes.iter().for_each(|change| said.add(change));
    said
}

/// The way back. Each value comes after a question, because this command could be anybody's.
fn back(args: &Move, places: &Places, file: &Path) -> Result<Said> {
    let mut keys = connect()?;
    let names = keys.names().map_err(refused)?;
    let mut give = |from: &str, of: &[&str]| {
        let given = keys.give(Find::From(from.into()), of, Wants::Print);
        given.map_err(refused)
    };
    let nothing = || Error::not_found("Doma Keys has nothing that could go back there.");
    let has = |from: &str| names.iter().find(|name| name.from == from);
    let plan = match args.what.as_str() {
        "gh" => {
            has(github::TOKEN).ok_or_else(nothing)?;
            let given = match give(github::TOKEN, &[field::TOKEN, field::USER]) {
                // An entry that somebody has made without the name of the account.
                Err(error) if error.code == "not-found" => give(github::TOKEN, &[field::TOKEN])?,
                given => given?,
            };
            let user = given.get(1).map_or("", |(_, user)| user.reveal());
            moving::gh_back(places, user, &given[0].1)
        }
        "cargo" => {
            let mut tokens = Vec::new();
            let all = moving::cargo_origins(&names);
            for from in &all {
                let registry = from.strip_prefix("cargo:").unwrap_or(from);
                let token = give(from, &[field::TOKEN])?.remove(0).1;
                tokens.push((registry, token));
            }
            if tokens.is_empty() {
                return Err(nothing());
            }
            moving::cargo_back(places, &tokens)
        }
        _ => {
            let from = moving::env_origin(file)
                .ok_or_else(|| Error::refused("It is gh, cargo, or a .env file."))?;
            let name = has(&from).ok_or_else(nothing)?;
            moving::env_back(places, file, &name.title, &give(&from, &[])?)
        }
    };
    let plan = plan.map_err(failed)?;
    if args.dry_run {
        return Ok(planned(&plan));
    }
    plan.write().map_err(failed)?;
    let changes: Vec<&str> = plan.says().collect();
    let mut said = Said::new(
        &json!({ "changes": changes }),
        match changes.is_empty() {
            true => "It is there already.",
            false => "It is back, and it stays in Doma Keys, too.",
        },
    );
    changes
        .iter()
        .copied()
        .chain(plan.notes())
        .for_each(|change| said.add(change));
    Ok(said)
}

fn unlock() -> Result<Said> {
    let mut keys = connect()?;
    let before = keys.status().map_err(refused)?;
    if before.is_open() {
        return Ok(Said::new(
            &json!({ "is-open": true }),
            "Doma Keys is open already.",
        ));
    }
    let password = secret("Your password: ")?;
    let status = keys.unlock(password).map_err(|why| match why {
        Refusal::NotForYou => Error::refused(
            "Doma Keys takes the password only from somebody who types this command, or in its window.",
        ),
        why => refused(why),
    })?;
    match status.is_open() {
        true => Ok(Said::new(&json!({ "is-open": true }), "Doma Keys is open.")),
        false if status.is_stuck() => Err(Error::new("locked", words(&status))),
        false => Err(Error::refused(
            "That isn't the password. After a few wrong ones, each try takes longer.",
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_state_has_a_sentence() {
        for state in [
            State::New,
            State::Opening,
            State::Open,
            State::Locked,
            State::OtherPassword,
            State::Damaged,
            State::Other,
        ] {
            let status = Status {
                state,
                problem: "The disk is full.\u{202e}\n".into(),
                ..Status::default()
            };
            let said = words(&status);
            assert!(said.ends_with("The disk is full.??"), "{said}");
            assert_eq!(
                said.contains("24 words"),
                !matches!(
                    state,
                    State::New | State::Opening | State::Locked | State::Other
                )
            );
        }
    }

    #[test]
    fn it_says_how_things_are_with_1password_and_not_whose_it_is() {
        let with = |state, one_password| {
            words(&Status {
                state,
                one_password,
                ..Status::default()
            })
        };
        let last = |standing| {
            let said = with(State::Open, standing);
            said.lines().last().unwrap().to_owned()
        };
        assert_eq!(last(Standing::Same), "It is the same as 1Password.");
        assert!(last(Standing::WantsYou).contains("1Password needs you"));
        assert!(last(Standing::Waits).ends_with("once it can."));
        assert!(!with(State::Open, Standing::Off).contains("1Password"));
        assert!(!with(State::Locked, Standing::Same).contains("1Password"));
    }

    #[test]
    fn a_long_list_of_values_stays_in_its_column() {
        let names = ["DATABASE_URL", "S3_KEY", "S3_SECRET"].map(String::from);
        assert_eq!(wrapped(&names, 23), ["DATABASE_URL, S3_KEY,", "S3_SECRET"]);
        assert_eq!(wrapped(&names, 1).len(), 3);
        let shop = Name {
            kind: Kind::Project,
            title: "shop".into(),
            values: names.into_iter().cycle().take(9).collect(),
            ends: None,
            from: String::new(),
        };
        let shown = table(&[shop]);
        let lines: Vec<&str> = shown.lines().collect();
        assert!(lines.iter().all(|line| line.len() < WIDTH), "{shown}");
        assert!(lines[2].starts_with("        D"), "{shown}");
    }

    #[test]
    fn a_program_is_known_by_its_word() {
        let add = |of: Option<&str>, server: Option<&str>| {
            let args = Add {
                name: "My token".into(),
                of: of.map(Into::into),
                server: server.map(Into::into),
                user: None,
                project: None,
                replace: false,
            };
            let entry = of_a_program(&args, Secret::new("x")).map_err(|error| error.code)?;
            assert_eq!(entry.plain(field::TITLE), "My token");
            Ok::<_, String>((
                entry.plain(field::FROM).to_owned(),
                entry.plain(field::WEBSITE).to_owned(),
            ))
        };
        let is = |from: &str, server: &str| Ok((from.to_owned(), server.to_owned()));
        assert_eq!(add(None, None), is("name:My token", ""));
        assert_eq!(
            add(None, Some("a.example")),
            is("name:My token", "a.example")
        );
        assert_eq!(add(Some("gh"), None), is("gh:github.com", "api.github.com"));
        assert_eq!(add(Some("cargo"), None), is("cargo:crates-io", "crates.io"));
        assert_eq!(add(Some("cargo:work"), None), Err("refused".into()));
        assert_eq!(
            add(Some("cargo:work"), Some("crates.work.example")),
            is("cargo:work", "crates.work.example")
        );
        assert_eq!(
            add(Some("git:https://git.example.org"), None),
            is("git:https://git.example.org", "https://git.example.org")
        );
        assert_eq!(
            add(Some("docker:ghcr.io"), None),
            is("docker:ghcr.io", "ghcr.io")
        );
        for odd in ["curl", "", ":", "https://x"] {
            assert_eq!(add(Some(odd), None), Err("refused".into()), "{odd}");
        }
    }
}
