//! What Doma keeps in `/persistent/doma/greeter` for the time before anybody has signed in.
//!
//! The profile service writes `greeter.json` there whenever something in it changes. The lock screen reads it, too, so that it
//! needs nobody to answer first.
//!
//! The folder belongs to the owner and the greeter runs as another user. So everything in it is checked again here, and
//! nothing in it can stop the greeter: it then shows less.

use crate::face::Face;
use crate::person::{Account, Person, System};
use doma_look::Picture;
use doma_profile::{PHOTO_PIXELS, PHOTO_SIDE, Portrait};
use rustix::fs::{FileType, Mode, OFlags};
use serde::Deserialize;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;

const LARGEST: u64 = 1024 * 1024;

/// `greeter.json`
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct Known {
    pub users: Vec<User>,
    /// The pixels of the photo that one of them has. Not in `greeter.json`, but in a file beside it.
    #[serde(skip)]
    pub photo: Option<Arc<Picture>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct User {
    pub name: String,
    #[serde(default)]
    pub full_name: Option<String>,
    /// The name of one of Doma's pictures, or of one that only a newer Doma has.
    #[serde(default)]
    pub picture: Option<String>,
    /// Whether they have a photo of their own, and which. A Doma that doesn't know photos shows the picture.
    #[serde(default)]
    pub photo: Option<String>,
}

/// Where it is. On a virtual screen, `DOMA_PERSISTENT` names another place than `/persistent`.
pub fn folder() -> PathBuf {
    let elsewhere = std::env::var_os("DOMA_SCREEN").and(std::env::var_os("DOMA_PERSISTENT"));
    elsewhere
        .map_or_else(|| "/persistent".into(), PathBuf::from)
        .join("doma/greeter")
}

impl Known {
    pub fn read(folder: &Path) -> Known {
        let mut known: Known = read_file(&folder.join("greeter.json"))
            .and_then(|text| {
                serde_json::from_slice(&text)
                    .inspect_err(|e| tracing::warn!("greeter.json isn't what Doma wrote: {e}"))
                    .ok()
            })
            .unwrap_or_default();
        if known.users.iter().any(|user| user.photo.is_some()) {
            known.photo = read_photo(&folder.join(PHOTO_PIXELS));
        }
        known
    }

    /// The full name that Doma has for an account.
    pub fn name_of(&self, account: &str) -> Option<&str> {
        let user = self.users.iter().find(|user| user.name == account)?;
        user.full_name
            .as_deref()
            .map(str::trim)
            .filter(|name| !name.is_empty())
    }

    /// The picture that an account has: a photo, or else the drawing. A name that nobody knows counts as none.
    pub fn picture_of(&self, account: &str) -> Option<Face> {
        let user = self.users.iter().find(|user| user.name == account)?;
        let photo = self.photo.as_ref().filter(|_| user.photo.is_some());
        photo.cloned().map(Face::Photo).or_else(|| {
            let drawing = Portrait::named(user.picture.as_deref()?);
            drawing.map(Face::Drawing)
        })
    }

    /// Everyone in the file, whether they have an account or not.
    pub fn everybody(&self) -> Vec<Person> {
        let people = self.users.iter();
        people
            .map(|user| {
                Person::new(&user.name, user.full_name.as_deref())
                    .with_picture(self.picture_of(&user.name))
            })
            .collect()
    }

    /// Everyone who can sign in here, the ones Doma knows about first. `accounts` is the text of `/etc/passwd`.
    ///
    /// Names that no longer have an account are left out. Otherwise a file from before a change could keep everybody out.
    pub fn people(&self, system: &System, accounts: &str) -> Vec<Person> {
        let mut accounts: Vec<Account> = accounts
            .lines()
            .filter_map(Account::read)
            .filter(Account::is_for_people)
            .collect();
        let known = self.users.iter().map(|user| user.name.as_str());
        let order: Vec<&str> = known.chain(system.owner.as_deref()).collect();
        // A stable sort, so that all others stay in the order of the file.
        accounts.sort_by_key(|account| {
            order
                .iter()
                .position(|name| *name == account.account)
                .unwrap_or(usize::MAX)
        });
        accounts
            .iter()
            .map(|account| {
                let person = match self.name_of(&account.account) {
                    Some(name) => Person::new(&account.account, Some(name)),
                    None => account.person(),
                };
                person.with_picture(self.picture_of(&account.account))
            })
            .collect()
    }
}

/// The photo as the profile service has written it: a square of pixels and nothing else, so nothing is decoded here. A file of
/// any other length is none.
fn read_photo(path: &Path) -> Option<Arc<Picture>> {
    let bytes = read_file(path)?;
    let (pixels, rest) = bytes.as_chunks::<4>();
    let side = pixels.len().isqrt();
    if !rest.is_empty() || side * side != pixels.len() || !(1..=PHOTO_SIDE as usize).contains(&side)
    {
        tracing::warn!("The photo for the sign-in isn't what Doma wrote.");
        return None;
    }
    // Nothing shows through a photo.
    let pixels = pixels
        .iter()
        .map(|[red, green, blue, _]| [*red, *green, *blue, 255]);
    Some(Arc::new(Picture {
        width: side as u32,
        height: side as u32,
        pixels: pixels.collect(),
    }))
}

/// A whole file, unless it is something else that would never end, such as a pipe.
fn read_file(path: &Path) -> Option<Vec<u8>> {
    let flags = OFlags::RDONLY | OFlags::NONBLOCK | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let file = rustix::fs::open(path, flags, Mode::empty()).ok()?;
    let about = rustix::fs::fstat(&file).ok()?;
    if FileType::from_raw_mode(about.st_mode) != FileType::RegularFile {
        return None;
    }
    let mut text = Vec::new();
    std::fs::File::from(file)
        .take(LARGEST)
        .read_to_end(&mut text)
        .ok()?;
    Some(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ACCOUNTS: &str = "\
root:x:0:0:System administrator:/root:/bin/sh
greeter:x:995:992::/var/empty:/bin/sh
zoe:x:1002:100::/home/zoe:/bin/sh
ana:x:1000:100:Ana Lindqvist:/home/ana:/bin/sh
";

    fn names(people: &[Person]) -> Vec<&str> {
        people.iter().map(|person| person.name.as_str()).collect()
    }

    #[test]
    fn the_page_is_read_as_the_profile_service_writes_it() {
        let folder = tempfile::tempdir().unwrap();
        std::fs::write(
            folder.path().join("greeter.json"),
            r#"{"version":1,"users":[{"name":"ana","full-name":"Ana"}],"keyboard":"us,de","language":"en_US.UTF-8"}"#,
        )
        .unwrap();
        let known = Known::read(folder.path());
        let people = known.people(&System::default(), ACCOUNTS);
        assert_eq!(names(&people), ["Ana", "zoe"]);
        assert_eq!(people[0].account, "ana");
    }

    #[test]
    fn a_picture_that_nobody_knows_is_none() {
        let folder = tempfile::tempdir().unwrap();
        let picture = |more: &str| {
            let text =
                format!(r#"{{"version":1,"users":[{{"name":"ana","full-name":"Ana"{more}}}]}}"#);
            std::fs::write(folder.path().join("greeter.json"), text).unwrap();
            let people = Known::read(folder.path()).people(&System::default(), ACCOUNTS);
            assert_eq!(people[0].name, "Ana");
            people[0].picture.clone()
        };
        assert_eq!(picture(r#","picture":"cat""#), Some(Portrait::Cat.into()));
        for more in [
            "",
            r#","picture":null"#,
            r#","picture":"dragon""#,
            r#","picture":"../cat""#,
        ] {
            assert_eq!(picture(more), None, "{more}");
        }
    }

    #[test]
    fn a_photo_is_pixels_and_nothing_else() {
        let folder = tempfile::tempdir().unwrap();
        let write =
            |name: &str, bytes: &[u8]| std::fs::write(folder.path().join(name), bytes).unwrap();
        let text =
            r#"{"version":1,"users":[{"name":"ana","picture":"cat","photo":"1f"},{"name":"zoe"}]}"#;
        write("greeter.json", text.as_bytes());
        let picture = || Known::read(folder.path()).picture_of("ana");
        // Whatever is wrong with the photo, there is still the drawing that was chosen before.
        let drawing = Some(Face::Drawing(Portrait::Cat));
        assert_eq!(picture(), drawing);
        let png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0";
        for broken in [
            &[][..],
            &[1; 5],
            &[1; 4 * 3],
            png,
            &vec![9; 4 * 300 * 300],
            &vec![9; 2 << 20],
        ] {
            write(PHOTO_PIXELS, broken);
            assert_eq!(picture(), drawing, "{} bytes", broken.len());
        }
        write(PHOTO_PIXELS, &[7, 8, 9, 0].repeat(16));
        let Some(Face::Photo(photo)) = picture() else {
            panic!("a photo");
        };
        assert_eq!(
            (photo.width, photo.height, photo.pixels[15]),
            (4, 4, [7, 8, 9, 255])
        );
        assert_eq!(Known::read(folder.path()).picture_of("zoe"), None);
        // A file from before, or a drawing that was chosen again.
        write(
            "greeter.json",
            text.replace(r#","photo":"1f""#, "").as_bytes(),
        );
        assert_eq!(picture(), drawing);
    }

    #[test]
    fn a_missing_or_broken_file_keeps_nobody_out() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("greeter.json");
        assert_eq!(Known::read(folder.path()), Known::default());
        for broken in ["", "{", r#"{"users":"ana"}"#, "[]"] {
            std::fs::write(&path, broken).unwrap();
            assert_eq!(Known::read(folder.path()), Known::default(), "{broken}");
        }
        let system = System {
            owner: Some("ana".into()),
            ..System::default()
        };
        let people = Known::default().people(&system, ACCOUNTS);
        assert_eq!(names(&people), ["Ana Lindqvist", "zoe"]);
    }

    #[test]
    fn a_name_without_an_account_isnt_offered() {
        let known = Known {
            users: vec![User {
                name: "somebody-else".into(),
                full_name: Some("Somebody Else".into()),
                picture: None,
                photo: None,
            }],
            photo: None,
        };
        let people = known.people(&System::default(), ACCOUNTS);
        assert_eq!(names(&people), ["zoe", "Ana Lindqvist"]);
        assert!(known.people(&System::default(), "").is_empty());
    }

    #[test]
    fn a_pipe_in_place_of_the_file_holds_up_nobody() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("greeter.json");
        rustix::fs::mknodat(
            rustix::fs::CWD,
            &path,
            FileType::Fifo,
            Mode::RUSR | Mode::WUSR,
            0,
        )
        .unwrap();
        assert_eq!(Known::read(folder.path()), Known::default());
    }
}
