//! Fixtures: the prepared state a test starts from (docs/TESTING.md, "Cases and fixtures").
//!
//! `tests/fixtures/<name>/fixture.toml` says what Git can't store, such as empty folders and the time. `home/` and
//! `profile/` beside it are copied.

use crate::error::{Error, Result, did_you_mean};
use crate::files::{copy_folder, set_times};
use crate::protocol::Display;
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::process::Command;

/// A fixture that was read and checked.
#[derive(Debug, Clone, PartialEq)]
pub struct Fixture {
    pub name: String,
    pub folder: PathBuf,
    pub settings: FixtureSettings,
}

/// What `fixture.toml` says.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub struct FixtureSettings {
    pub schema: u32,
    /// One line that says what is prepared.
    pub title: String,
    /// What Doma's programs take for now, and the date of every file. RFC 3339.
    #[serde(default = "a_time")]
    pub clock: String,
    #[serde(default = "english")]
    pub language: String,
    /// For anything random that shows.
    #[serde(default = "one")]
    pub seed: u64,
    /// `1440x900`
    #[serde(default = "a_size")]
    pub size: String,
    #[serde(default = "same_size")]
    pub scale: f64,
    /// The name of this computer.
    #[serde(default = "desktop")]
    pub computer: String,
    /// Empty folders, such as `~/Sample/Projects`. Git doesn't keep them.
    #[serde(default)]
    pub folders: Vec<String>,
    /// What the owner answers when Doma asks before it changes the system: `yes`, `no`, or `ask` to leave it open.
    #[serde(default)]
    pub confirm: Confirm,
    /// Whether the programs that run as root are real. Only a VM can do that.
    #[serde(default)]
    pub helpers: Helpers,
    /// Connects the profile to an empty repository of its own.
    #[serde(default)]
    pub remote: bool,
    /// Small files, written here instead of in `home/`.
    #[serde(default, rename = "file")]
    pub files: Vec<FixtureFile>,
}

/// A `[[file]]` of a fixture.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub struct FixtureFile {
    pub path: String,
    pub text: String,
}

/// The answer to every question of Doma's confirmation prompt.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Confirm {
    #[default]
    Yes,
    No,
    Ask,
}

/// Who does the work of the programs that run as root.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Helpers {
    #[default]
    Fake,
    Real,
}

fn a_time() -> String {
    "2026-12-24T14:05:00+01:00".into()
}
fn english() -> String {
    "en_US.UTF-8".into()
}
fn one() -> u64 {
    1
}
fn a_size() -> String {
    "1440x900".into()
}
fn same_size() -> f64 {
    1.0
}
fn desktop() -> String {
    "desktop".into()
}

impl Fixture {
    /// Reads `fixture.toml` in this folder.
    pub fn load(folder: &Path) -> Result<Fixture> {
        let path = folder.join("fixture.toml");
        let text = fs::read_to_string(&path).map_err(Error::reading(&path))?;
        let settings: FixtureSettings = toml::from_str(&text)
            .map_err(|e| Error::refused(crate::case::toml_problem(&path, &text, &e)))?;
        let name = folder
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let fixture = Fixture {
            name,
            folder: folder.to_owned(),
            settings,
        };
        fixture
            .check()
            .map_err(|e| Error::refused(format!("{}: {e}", path.display())))?;
        Ok(fixture)
    }

    /// Finds a fixture by name in `tests/fixtures`.
    pub fn named(fixtures: &Path, name: &str) -> Result<Fixture> {
        let folder = fixtures.join(name);
        let plain = matches!(
            (
                Path::new(name).components().next(),
                Path::new(name).components().nth(1)
            ),
            (Some(Component::Normal(_)), None)
        );
        if plain && folder.join("fixture.toml").is_file() {
            return Fixture::load(&folder);
        }
        let known: Vec<String> = fs::read_dir(fixtures)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|entry| entry.path().join("fixture.toml").is_file())
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        Err(Error::refused(format!(
            "There is no fixture \"{name}\" in {}.{}",
            fixtures.display(),
            did_you_mean(name, known.iter().map(String::as_str))
        )))
    }

    fn check(&self) -> Result<(), String> {
        let s = &self.settings;
        if s.schema != 1 {
            return Err(format!(
                "this Doma reads fixtures with schema 1, and this one has {}.",
                s.schema
            ));
        }
        self.clock()?;
        self.display()?;
        for path in s.folders.iter().chain(s.files.iter().map(|f| &f.path)) {
            below_home(path)?;
        }
        let name = &s.computer;
        let fits = !name.is_empty()
            && name.len() <= 63
            && name
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
        if !fits {
            return Err(format!("\"{name}\" can't be the name of a computer."));
        }
        if s.language.is_empty() || s.language.contains(['/', '\0', '=']) {
            return Err(format!(
                "\"{}\" isn't a language such as en_US.UTF-8.",
                s.language
            ));
        }
        Ok(())
    }

    fn clock(&self) -> Result<jiff::Timestamp, String> {
        let clock = &self.settings.clock;
        clock
            .parse()
            .map_err(|_| format!("the clock \"{clock}\" isn't a time such as {}.", a_time()))
    }

    /// The display it is made for.
    pub fn display(&self) -> Result<Display, String> {
        let (width, height) = parse_size(&self.settings.size)?;
        let display = Display {
            width,
            height,
            scale: self.settings.scale,
            ..Display::default()
        };
        crate::strict::check_displays(std::slice::from_ref(&display))?;
        Ok(display)
    }

    /// Fills an empty home folder. `state` gets what lies outside of it, such as the repository to push to.
    pub fn install(&self, home: &Path, state: &Path) -> Result<()> {
        let refuse = |e: String| Error::refused(format!("The fixture {}: {e}", self.name));
        let clock = self.clock().map_err(refuse)?;
        // Folders come first. A link in `home/` can then not lead any of this out of the home folder: it would have to
        // take the place of a folder that is already there.
        let doma = home.join(".local/state/doma");
        let profile = home.join(".config/doma");
        for folder in [&doma, &profile] {
            fs::create_dir_all(folder).map_err(Error::writing(folder))?;
        }
        for folder in &self.settings.folders {
            let path = home.join(below_home(folder).map_err(refuse)?);
            fs::create_dir_all(&path).map_err(Error::writing(&path))?;
        }
        for file in &self.settings.files {
            let path = home.join(below_home(&file.path).map_err(refuse)?);
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).map_err(Error::writing(parent))?;
            }
            write_new(&path, file.text.as_bytes())?;
        }
        let computer = toml::Value::String(self.settings.computer.clone());
        write_new(
            &doma.join("local.toml"),
            format!("computer = {computer}\n").as_bytes(),
        )?;
        let files = self.folder.join("profile");
        if files.is_dir() {
            copy_folder(&files, &profile)?;
        }
        let files = self.folder.join("home");
        if files.is_dir() {
            copy_folder(&files, home)?;
        }
        if profile.join("doma.toml").is_file() {
            self.commit(&profile, state)?;
        }
        set_times(
            home,
            clock.as_second(),
            i64::from(clock.subsec_nanosecond()),
        )
    }

    /// Makes the profile a repository with one commit, as it always is on a real computer.
    fn commit(&self, profile: &Path, state: &Path) -> Result<()> {
        git(
            profile,
            &self.settings.clock,
            &["init", "--quiet", "--template="],
        )?;
        git(profile, &self.settings.clock, &["add", "--all"])?;
        git(
            profile,
            &self.settings.clock,
            &["commit", "--quiet", "--message", "Start"],
        )?;
        if self.settings.remote {
            let remote = state.join("remote.git");
            let remote = remote.to_string_lossy();
            git(
                profile,
                &self.settings.clock,
                &["init", "--quiet", "--bare", "--template=", &remote],
            )?;
            git(
                profile,
                &self.settings.clock,
                &["remote", "add", "origin", &remote],
            )?;
            git(
                profile,
                &self.settings.clock,
                &["push", "--quiet", "--set-upstream", "origin", "main"],
            )?;
        }
        Ok(())
    }
}

fn write_new(path: &Path, bytes: &[u8]) -> Result<()> {
    fs::File::create_new(path)
        .and_then(|mut file| file.write_all(bytes))
        .map_err(Error::writing(path))
}

/// Git with nothing of the owner's in it: no settings, no hooks, no name.
fn git(folder: &Path, clock: &str, arguments: &[&str]) -> Result<()> {
    let output = Command::new("git")
        .current_dir(folder)
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("HOME", "/nonexistent")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CEILING_DIRECTORIES", folder.parent().unwrap_or(folder))
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_AUTHOR_NAME", "Doma")
        .env("GIT_AUTHOR_EMAIL", "start@doma.invalid")
        .env("GIT_AUTHOR_DATE", clock)
        .env("GIT_COMMITTER_NAME", "Doma")
        .env("GIT_COMMITTER_EMAIL", "start@doma.invalid")
        .env("GIT_COMMITTER_DATE", clock)
        .env("LC_ALL", "C")
        .args(["-c", "init.defaultBranch=main"])
        .args(["-c", "core.hooksPath=/dev/null"])
        .args(["-c", "commit.gpgSign=false"])
        .args(["-c", "gc.auto=0"])
        .args(arguments)
        .output()
        .map_err(|e| Error::io("Can't run git, which makes the profile a repository", e))?;
    if output.status.success() {
        return Ok(());
    }
    Err(Error::refused(format!(
        "Git couldn't prepare the profile: {}",
        String::from_utf8_lossy(&output.stderr).trim()
    )))
}

/// `Sample/Projects` for `~/Sample/Projects`. Nothing that leaves the home folder.
pub(crate) fn below_home(path: &str) -> Result<PathBuf, String> {
    let wrong = || format!("\"{path}\" isn't a path in the home folder, such as ~/Sample.");
    let rest = path.strip_prefix("~/").ok_or_else(wrong)?;
    let relative = Path::new(rest);
    let plain = !rest.is_empty()
        && !rest.contains('\0')
        && relative
            .components()
            .all(|part| matches!(part, Component::Normal(_)));
    if plain {
        Ok(relative.to_owned())
    } else {
        Err(wrong())
    }
}

/// `1440x900`
pub fn parse_size(text: &str) -> Result<(u32, u32), String> {
    text.split_once('x')
        .and_then(|(width, height)| Some((width.parse().ok()?, height.parse().ok()?)))
        .ok_or_else(|| format!("\"{text}\" isn't a size such as 1440x900."))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    fn fixture(folder: &Path, text: &str) -> Result<Fixture> {
        fs::create_dir_all(folder).unwrap();
        fs::write(folder.join("fixture.toml"), text).unwrap();
        Fixture::load(folder)
    }

    #[test]
    fn a_home_is_filled_the_same_way_every_time() {
        let all = tempfile::tempdir().unwrap();
        let folder = all.path().join("sample");
        fs::create_dir_all(folder.join("profile")).unwrap();
        fs::write(folder.join("profile/doma.toml"), "schema = 1\n").unwrap();
        let fixture = fixture(
            &folder,
            "schema = 1\ntitle = \"T\"\nfolders = [\"~/Sample/Projects\"]\nremote = true\n[[file]]\npath = \"~/Sample/notes.txt\"\ntext = \"Notes\\n\"\n",
        )
        .unwrap();
        let mut commits = Vec::new();
        for name in ["one", "two"] {
            let home = all.path().join(name).join("home");
            fs::create_dir_all(&home).unwrap();
            fixture.install(&home, &all.path().join(name)).unwrap();
            assert!(home.join("Sample/Projects").is_dir());
            assert_eq!(
                fs::read_to_string(home.join("Sample/notes.txt")).unwrap(),
                "Notes\n"
            );
            let local = fs::read_to_string(home.join(".local/state/doma/local.toml")).unwrap();
            assert_eq!(local, "computer = \"desktop\"\n");
            let modified = fs::metadata(home.join("Sample"))
                .unwrap()
                .modified()
                .unwrap();
            let seconds = modified
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_secs();
            assert_eq!(seconds, 1_798_117_500);
            let head = home.join(".config/doma/.git/refs/heads/main");
            commits.push(fs::read_to_string(head).unwrap());
            let pushed = all.path().join(name).join("remote.git/refs/heads/main");
            assert_eq!(
                &fs::read_to_string(pushed).unwrap(),
                commits.last().unwrap()
            );
        }
        assert_eq!(commits[0], commits[1]);
    }

    #[test]
    fn links_in_a_fixture_lead_nothing_out() {
        let all = tempfile::tempdir().unwrap();
        let outside = all.path().join("outside");
        fs::create_dir(&outside).unwrap();
        let folder = all.path().join("evil");
        fs::create_dir_all(folder.join("home")).unwrap();
        fs::create_dir_all(folder.join("profile")).unwrap();
        fs::write(folder.join("profile/doma.toml"), "schema = 1\n").unwrap();
        symlink(&outside, folder.join("home/.config")).unwrap();
        let fixture = fixture(&folder, "schema = 1\ntitle = \"T\"\n").unwrap();
        let home = all.path().join("home");
        fs::create_dir(&home).unwrap();
        assert!(fixture.install(&home, all.path()).is_err());
        assert_eq!(fs::read_dir(&outside).unwrap().count(), 0);
    }

    #[test]
    fn mistakes_name_the_place() {
        let all = tempfile::tempdir().unwrap();
        let folder = all.path().join("f");
        for (text, says) in [
            ("schema = 1\ntitel = \"T\"\n", "fixture.toml:2: "),
            ("schema = 2\ntitle = \"T\"\n", "schema 1"),
            (
                "schema = 1\ntitle = \"T\"\nclock = \"noon\"\n",
                "isn't a time",
            ),
            (
                "schema = 1\ntitle = \"T\"\nsize = \"big\"\n",
                "isn't a size",
            ),
            ("schema = 1\ntitle = \"T\"\nscale = 0.0\n", "scale of 0"),
            (
                "schema = 1\ntitle = \"T\"\nfolders = [\"~/../x\"]\n",
                "isn't a path in the home folder",
            ),
            (
                "schema = 1\ntitle = \"T\"\nfolders = [\"/etc\"]\n",
                "isn't a path in the home folder",
            ),
            (
                "schema = 1\ntitle = \"T\"\ncomputer = \"My PC\"\n",
                "name of a computer",
            ),
        ] {
            let error = fixture(&folder, text).unwrap_err().to_string();
            assert!(error.contains(says), "{text}: {error}");
        }
    }

    #[test]
    fn an_unknown_name_gets_a_suggestion() {
        let all = tempfile::tempdir().unwrap();
        fixture(
            &all.path().join("temporary-home"),
            "schema = 1\ntitle = \"T\"\n",
        )
        .unwrap();
        let error = Fixture::named(all.path(), "temporary-hom")
            .unwrap_err()
            .to_string();
        assert!(
            error.contains("Did you mean \"temporary-home\"?"),
            "{error}"
        );
        assert!(Fixture::named(all.path(), "../temporary-home").is_err());
    }
}
