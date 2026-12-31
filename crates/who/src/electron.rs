//! Apps that run in Electron, such as Signal and VS Code. Their process is often called `electron`, whichever app it is.
//!
//! **Electron knows desktops only by a list of names, and Doma isn't on it.** Without a word on its command line it takes Doma for a computer
//! where no password can be kept: Signal then writes the key of its messages into a file that every program can read, and VS Code forgets who
//! has signed in. So whoever starts apps adds [`KEEPS_PASSWORDS`] for those that [run in Electron](runs_in).

use std::fs;
use std::io::Read;
use std::path::Path;

/// It speaks to the Secret Service, as on GNOME.
pub const KEEPS_PASSWORDS: &str = "--password-store=gnome-libsecret";

/// Larger than any script or small program that only starts another one.
const LONGEST: u64 = 1 << 20;
/// `codium` starts `.codium-wrapped`, and that one starts the program itself.
const DEEPEST: usize = 4;

/// Whether this program is an app in Electron, or something that only starts one.
pub fn runs_in(program: &Path) -> bool {
    looks(program, DEEPEST)
}

fn looks(program: &Path, deep: usize) -> bool {
    let Ok(program) = program.canonicalize() else {
        return false;
    };
    if program.parent().is_some_and(is_bundle) {
        return true;
    }
    if deep == 0 {
        return false;
    }
    let mut text = Vec::new();
    let is_short = |about: fs::Metadata| about.is_file() && about.len() <= LONGEST;
    if !program.metadata().is_ok_and(is_short) {
        return false;
    }
    let file = fs::File::open(&program).ok();
    if file
        .and_then(|mut file| file.read_to_end(&mut text).ok())
        .is_none()
    {
        return false;
    }
    // The program itself comes last, after everything that is only put into its environment.
    let mut named: Vec<&str> = paths(&text).collect();
    named.reverse();
    named.into_iter().any(|named| {
        let named = Path::new(named);
        let name = named.file_name().unwrap_or_default().to_string_lossy();
        match name.as_ref() {
            "electron" => named.is_file(),
            _ if is_bundle(named) => true,
            // Another program that is only used on the way, such as `bash`, isn't the app.
            _ => {
                let is_inside = name.starts_with('.') && name.contains("-wrapped");
                is_inside && named != program && looks(named, deep - 1)
            }
        }
    })
}

/// A folder with an Electron of its own and an app beside it. Chromium has the first half, too.
fn is_bundle(folder: &Path) -> bool {
    let has = |name: &str| folder.join(name).exists();
    has("chrome_100_percent.pak") && (has("resources/app.asar") || has("resources/app"))
}

/// Everything in a script or in the texts of a program that looks like a whole path.
fn paths(text: &[u8]) -> impl Iterator<Item = &str> {
    let ends = |byte: &u8| {
        byte.is_ascii_whitespace() || byte.is_ascii_control() || b"'\"`:;=()<>|&$".contains(byte)
    };
    let words = text
        .split(ends)
        .filter_map(|word| str::from_utf8(word).ok());
    words.filter(|word| word.len() > 1 && word.starts_with('/'))
}

/// `signal-desktop`, from `/nix/store/…-signal-desktop-8.39.3/share/signal-desktop/app.asar`. The version isn't a part of it, because the app
/// has to find its passwords after an update.
pub(crate) fn app(file: &str) -> Option<String> {
    const NOTHING: [&str; 16] = [
        "app.asar",
        "app",
        "resources",
        "main.js",
        "index.js",
        "cli.js",
        "main",
        "dist",
        "out",
        "build",
        "src",
        "lib",
        "libexec",
        "share",
        "opt",
        "electron",
    ];
    let mut parts = file.split('/').rev();
    let name = parts.find(|part| !part.is_empty() && !NOTHING.contains(part) && *part != ".")?;
    let name = name.strip_suffix(".asar").unwrap_or(name);
    // `<32 letters>-signal-desktop-8.39.3`
    let (hash, rest) = name.split_once('-').unwrap_or((name, ""));
    if hash.len() != 32 || !hash.bytes().all(|byte| byte.is_ascii_alphanumeric()) {
        return Some(name.into());
    }
    let is_version = |part: &str| part.starts_with(|first: char| first.is_ascii_digit());
    let words: Vec<&str> = rest
        .split('-')
        .take_while(|part| !is_version(part))
        .collect();
    Some(words.join("-")).filter(|name| !name.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    struct Store(tempfile::TempDir);

    impl Store {
        fn write(&self, at: &str, text: impl AsRef<[u8]>) -> PathBuf {
            let path = self.0.path().join(at);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, text).unwrap();
            path
        }
    }

    #[test]
    fn an_app_in_electron_is_found_behind_everything_that_starts_it() {
        let store = Store(tempfile::tempdir().unwrap());
        let at = store.0.path().canonicalize().unwrap();
        let at = at.display();
        store.write("electron-45/bin/electron", "x");
        let signal = store.write(
            "signal/bin/signal-desktop",
            format!("#! /bin/bash -e\nexec \"{at}/electron-45/bin/electron\"  {at}/signal/share/app.asar \"$@\"\n"),
        );
        assert!(runs_in(&signal));
        // A small program that starts it, with zeros between its texts.
        let small = store.write(
            "notes/bin/notes",
            format!("\u{7f}ELF\0{at}/electron-45/bin/electron\0--flag\0"),
        );
        assert!(runs_in(&small));

        // It has an Electron of its own.
        store.write("codium/lib/vscode/chrome_100_percent.pak", "");
        store.write("codium/lib/vscode/resources/app/package.json", "");
        let own = store.write("codium/lib/vscode/codium", vec![0; 2 << 20]);
        store.write(
            "codium/bin/.codium-wrapped",
            format!("CODE='{at}/codium/lib/vscode'\n\"$CODE/codium\" \"$@\"\n"),
        );
        let codium = store.write(
            "codium/bin/codium",
            format!("PATH=/bin:$PATH\nexec -a \"$0\" \"{at}/codium/bin/.codium-wrapped\" \"$@\"\n"),
        );
        assert!(runs_in(&codium) && runs_in(&own));
        // As the set of all apps has it.
        let link = at.to_string() + "/link";
        std::os::unix::fs::symlink(&codium, &link).unwrap();
        assert!(runs_in(Path::new(&link)));
    }

    #[test]
    fn chromium_and_everything_else_is_left_as_it_is() {
        let store = Store(tempfile::tempdir().unwrap());
        let at = store.0.path().canonicalize().unwrap();
        let at = at.display();
        store.write("chromium/libexec/chrome_100_percent.pak", "");
        store.write("chromium/libexec/resources/accessibility", "");
        let own = store.write("chromium/libexec/chromium", "x");
        let chromium = store.write(
            "chromium/bin/chromium",
            format!("exec \"{at}/chromium/libexec/chromium\" \"$@\"\n"),
        );
        let loops = store.write("x/bin/.x-wrapped", format!("{at}/x/bin/.x-wrapped"));
        let gimp = store.write("gimp/bin/gimp", vec![b'/'; 5000]);
        let missing = PathBuf::from("/nowhere/electron");
        for program in [chromium, own, loops, gimp, missing] {
            assert!(!runs_in(&program), "{}", program.display());
        }
    }

    #[test]
    fn the_name_of_an_app_stays_the_same_after_an_update() {
        let hash = "l9hmp8ang4mkrmh7pngq6akgr8rhj3hg";
        for (file, name) in [
            (
                "/nix/store/HASH-signal-desktop-8.39.3/share/signal-desktop/app.asar",
                "signal-desktop",
            ),
            (
                "/nix/store/HASH-signal-desktop-9.0.0/share/signal-desktop/app.asar",
                "signal-desktop",
            ),
            (
                "/nix/store/HASH-element-desktop-1.12/resources/app.asar",
                "element-desktop",
            ),
            (
                "/nix/store/HASH-teams-for-linux/share/app",
                "teams-for-linux",
            ),
            ("/opt/Obsidian/resources/obsidian.asar", "obsidian"),
            ("/home/sam/shop/dist/main.js", "shop"),
        ] {
            let file = file.replace("HASH", hash);
            assert_eq!(app(&file).as_deref(), Some(name), "{file}");
        }
        assert_eq!(app("."), None);
        assert_eq!(app("/nix/store/app"), Some("store".into()));
    }
}
