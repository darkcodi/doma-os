//! Doma's pointers as a theme, for apps that load the pictures themselves: those for X11, and others that are older than the
//! protocol for asking the compositor. It runs while Doma is built (`dress` in nix/package.nix).
//!
//! `doma-pointers OUT` makes the folder for the theme, such as share/icons/doma.

use std::{fs, io, os::unix::fs::symlink, path::Path, process::ExitCode};

use cursor_icon::CursorIcon;
use doma_pointers::Art;

/// What each picture is called. The first name is that of a [`CursorIcon`], and the others become links to it.
const NAMES: [&str; 18] = [
    "default left_ptr arrow top_left_arrow left_arrow context-menu zoom-in zoom-out",
    "progress left_ptr_watch half-busy",
    "copy dnd-ask",
    "alias link",
    "help question_arrow whats_this",
    "pointer hand2 hand1 hand pointing_hand",
    "wait watch",
    "text xterm ibeam",
    "vertical-text",
    "crosshair cross cell plus",
    "grab openhand",
    "grabbing closedhand",
    "not-allowed crossed_circle forbidden no-drop circle",
    "move fleur all-scroll size_all all-resize",
    "ew-resize e-resize w-resize col-resize h_double_arrow sb_h_double_arrow left_side right_side size_hor split_h",
    "ns-resize n-resize s-resize row-resize v_double_arrow sb_v_double_arrow top_side bottom_side size_ver split_v",
    "nwse-resize nw-resize se-resize bd_double_arrow top_left_corner bottom_right_corner size_fdiag",
    "nesw-resize ne-resize sw-resize fd_double_arrow top_right_corner bottom_left_corner size_bdiag",
];

/// How a file for Xcursor calls a picture.
const PICTURE: u32 = 0xfffd_0002;

fn main() -> ExitCode {
    let Some(out) = std::env::args_os().nth(1) else {
        eprintln!("doma-pointers OUT");
        return ExitCode::from(2);
    };
    match write(Path::new(&out)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("The pointers can't be written: {e}.");
            ExitCode::FAILURE
        }
    }
}

fn write(theme: &Path) -> io::Result<()> {
    let cursors = theme.join("cursors");
    fs::create_dir_all(&cursors)?;
    fs::write(
        theme.join("index.theme"),
        "[Icon Theme]\nName=Doma\nComment=White with a dark line, as on the desktop\n",
    )?;
    for names in NAMES {
        let mut names = names.split(' ');
        let first = names.next().expect("a name");
        let icon: CursorIcon = first.parse().expect("the name of an icon");
        fs::write(cursors.join(first), file(&doma_pointers::of(icon)))?;
        for name in names {
            symlink(first, cursors.join(name))?;
        }
    }
    Ok(())
}

/// A pointer in the sizes 24 and 48.
fn file(art: &Art) -> Vec<u8> {
    let pictures = [(24, 1), (48, 2)].map(|(size, times)| (size, picture(art, size, times)));
    let mut words = vec![16, 0x1_0000, pictures.len() as u32];
    let mut at = 16 + 12 * pictures.len();
    for (size, picture) in &pictures {
        words.extend([PICTURE, *size, at as u32]);
        at += 4 * picture.len();
    }
    words.extend(pictures.into_iter().flat_map(|(_, picture)| picture));
    let mut bytes = b"Xcur".to_vec();
    bytes.extend(words.into_iter().flat_map(u32::to_le_bytes));
    bytes
}

fn picture(art: &Art, size: u32, times: u32) -> Vec<u32> {
    let (width, height, pixels) = art.pixels(times.into());
    let tip = [art.tip.0, art.tip.1].map(|at| at as u32 * times);
    // The length of this head, and at its end how long the picture stays in an animation.
    let mut words = vec![36, PICTURE, size, 1, width as u32, height as u32];
    words.extend([tip[0], tip[1], 0]);
    let color = |(white, opaque): (u8, u8)| u32::from_be_bytes([opaque, white, white, white]);
    words.extend(pixels.into_iter().map(color));
    words
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_app_finds_every_pointer_in_both_sizes() {
        let folder = tempfile::tempdir().unwrap();
        write(folder.path()).unwrap();
        let icons = NAMES.iter().flat_map(|names| names.split(' '));
        for (name, icon) in icons.filter_map(|name| Some((name, name.parse().ok()?))) {
            let art = doma_pointers::of(icon);
            let read = fs::read(folder.path().join("cursors").join(name)).unwrap();
            let images = xcursor::parser::parse_xcursor(&read).unwrap();
            assert_eq!(images.len(), 2, "{name}");
            for (image, times) in images.iter().zip([1, 2]) {
                let (width, height) = art.size();
                assert_eq!(image.size, 24 * times, "{name}");
                assert_eq!(
                    (image.width, image.height),
                    (width as u32 * times, height as u32 * times),
                    "{name}"
                );
                let tip = (art.tip.0 as u32 * times, art.tip.1 as u32 * times);
                assert_eq!((image.xhot, image.yhot), tip, "{name}");
            }
        }
    }
}
