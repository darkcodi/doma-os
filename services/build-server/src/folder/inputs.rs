//! The frozen Rust workspace only. A non-Git checkout can also contain
//! profiles, keys, private Cargo configuration and old build products.

use super::*;
use crate::files::Index;
use walkdir::WalkDir;

const ROOT_FILES: [&str; 4] = [
    "Cargo.toml",
    "Cargo.lock",
    "rust-toolchain.toml",
    "flake.lock",
];
const ROOTS: [&str; 5] = ["apps", "cli", "compositor", "crates", "services"];

fn visible(path: &Path) -> bool {
    files::valid_path(path)
        && crate::source::visible(path)
        && path.iter().all(|p| !p.as_encoded_bytes().starts_with(b"."))
}

fn allowed(path: &Path) -> bool {
    let Some(name) = path.to_str().filter(|_| visible(path)) else {
        return false;
    };
    if ROOT_FILES.contains(&name) || include_str!("data.txt").lines().any(|s| s == name) {
        return true;
    }
    let Some((root, tail)) = name.split_once('/') else {
        return false;
    };
    let rel = match root {
        "cli" | "compositor" => tail,
        "apps" | "crates" | "services" => {
            let Some((package, rest)) = tail.split_once('/') else {
                return false;
            };
            if !package
                .bytes()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
            {
                return false;
            }
            rest
        }
        _ => return false,
    };
    if matches!(rel, "Cargo.toml" | "build.rs") {
        return true;
    }
    let ext = path.extension().and_then(|p| p.to_str());
    if ext == Some("rs") {
        return matches!(
            rel.split('/').next(),
            Some("src" | "tests" | "examples" | "benches")
        );
    }
    matches!(ext, Some("png" | "svg" | "ttf"))
        && [
            "crates/look/assets/",
            "apps/settings/assets/",
            "apps/software/pictures/",
            "apps/solitaire/assets/",
        ]
        .iter()
        .any(|base| name.starts_with(base))
}

pub(super) fn validate(files: &Manifest) -> Result<u64> {
    let bytes = files::validate(files, false)?;
    ensure!(
        files.len() <= 32_768
            && bytes <= 512 * 1024 * 1024
            && files.keys().all(|p| allowed(p))
            && ROOT_FILES.iter().all(|p| files.contains_key(Path::new(p))),
        "The Folder update has missing or unsupported program inputs."
    );
    Ok(bytes)
}

pub(crate) fn snapshot(source: &Path) -> Result<Manifest> {
    let mut files = Manifest::new();
    let mut index = Index::default();
    let dir = File::open(source)?;
    for name in ROOT_FILES {
        files.insert(name.into(), index.file(&dir, Path::new(name))?);
    }
    for root in ROOTS {
        for entry in WalkDir::new(source.join(root))
            .follow_root_links(false)
            .into_iter()
            .filter_entry(|e| e.path().strip_prefix(source).is_ok_and(visible))
        {
            let entry = entry?;
            let name = entry.path().strip_prefix(source)?;
            if entry.file_type().is_dir() || !allowed(name) {
                continue;
            }
            ensure!(
                entry.file_type().is_file(),
                "A program input isn't a regular file."
            );
            files.insert(name.into(), index.file(&dir, name)?);
        }
    }
    validate(&files)?;
    Ok(files)
}

#[test]
fn the_folder_recipe_can_see_each_program_input_in_this_checkout() -> Result<()> {
    // nix/package.nix removes the top-level tests, benches and examples of
    // each member, but also installs the schema from the profile tests. No
    // program is made with a trial or with the add-on for Firefox and what
    // brings it. Nix takes those from the snapshot, which has every file.
    const ADD_ON: [&str; 3] = ["addon", "loader", "signed"];
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    for top in ROOTS {
        for file in WalkDir::new(root.join(top))
            .into_iter()
            .filter_entry(|e| e.path().strip_prefix(&root).is_ok_and(visible))
        {
            let file = file?;
            if file.file_type().is_dir() {
                continue;
            }
            let path = file.path().strip_prefix(&root)?;
            let member = if matches!(top, "cli" | "compositor") {
                1
            } else {
                2
            };
            if path.iter().nth(member).is_some_and(|name| {
                matches!(
                    name.to_str(),
                    Some("tests" | "examples" | "benches" | "trial")
                )
            }) && path != Path::new("crates/profile/tests/data/schema.json")
                || path
                    .strip_prefix("services/keys-firefox")
                    .is_ok_and(|rest| ADD_ON.iter().any(|folder| rest.starts_with(folder)))
            {
                continue;
            }
            assert!(
                allowed(path),
                "Review this new program input for Folder builds: {}",
                path.display()
            );
        }
    }
    Ok(())
}
