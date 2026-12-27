//! Puts the drawings and fonts in `assets` into the program, as a copy for when the folder isn't there.

use std::fmt::Write;
use std::path::{Path, PathBuf};
use std::{env, fs};

fn main() {
    let assets =
        PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").expect("cargo sets it")).join("assets");
    let mut code = String::from("pub static DRAWINGS: &[(&str, &str)] = &[\n");
    let mut drawings = Vec::new();
    for folder in [
        "glyphs",
        "icons/16",
        "icons/24",
        "icons/32",
        "icons/48",
        "icons/64",
        "icons/112",
        "wallpapers",
    ] {
        drawings.extend(files(&assets.join(folder), "svg"));
    }
    let name = |path: &Path| {
        let short = path
            .strip_prefix(&assets)
            .expect("inside assets")
            .with_extension("");
        short.to_str().expect("a plain name").to_owned()
    };
    drawings.sort_by_key(|p| name(p));
    for path in &drawings {
        writeln!(code, "    ({:?}, include_str!({path:?})),", name(path))
            .expect("a string takes everything");
    }
    code.push_str("];\npub static FONTS: &[(&str, &[u8])] = &[\n");
    for path in files(&assets.join("fonts"), "ttf") {
        let file = path.file_name().expect("a file");
        // Only Terminal uses these, and every program would grow by them. Without the folder, its letters are upright.
        if file.to_string_lossy().contains("Italic") {
            continue;
        }
        writeln!(code, "    ({file:?}, include_bytes!({path:?})),")
            .expect("a string takes everything");
    }
    code.push_str("];\n");
    let out = PathBuf::from(env::var_os("OUT_DIR").expect("cargo sets it")).join("embedded.rs");
    fs::write(&out, code).unwrap_or_else(|e| panic!("{} can't be written: {e}", out.display()));
}

fn files(folder: &Path, kind: &str) -> Vec<PathBuf> {
    println!("cargo::rerun-if-changed={}", folder.display());
    let entries =
        fs::read_dir(folder).unwrap_or_else(|e| panic!("{} can't be read: {e}", folder.display()));
    let mut files: Vec<PathBuf> = entries.filter_map(|e| Some(e.ok()?.path())).collect();
    files.retain(|f| f.extension().is_some_and(|x| x == kind));
    files.sort();
    files
}
