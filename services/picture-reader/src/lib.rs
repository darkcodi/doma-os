//! Reads one picture: a file comes in, plain pixels go out. `doma_pictures` starts it and says why.
//!
//! [`cage`] takes every right away, [`decode`] knows the kinds of files, [`size`] makes smaller copies, and [`frames`] is for
//! what moves. Each picture gets a process of its own, so what one file does to it can't reach the next one.

mod avif;
pub mod cage;
pub mod decode;
mod drawing;
mod exif;
mod frames;
mod jpeg;
mod size;
pub mod testing;

use std::{
    fs::File,
    io::{self, Write},
    process::ExitCode,
};

use doma_pictures::answer::{Head, Outcome, Want};
use image::RgbaImage;

/// Why there is no picture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum No {
    Unknown,
    Damaged,
    TooLarge,
}

impl From<image::ImageError> for No {
    fn from(error: image::ImageError) -> No {
        match error {
            image::ImageError::Unsupported(_) => No::Unknown,
            image::ImageError::Limits(_) => No::TooLarge,
            _ => No::Damaged,
        }
    }
}

/// What the words of the command line ask for. Without a cage, nothing is read at all.
pub fn run(words: &[String]) -> ExitCode {
    let want = match words {
        [word, number, kind] => Want::read(word, number).map(|want| (want, kind == "drawing")),
        _ => None,
    };
    let Some((want, is_drawing)) = want else {
        eprintln!(
            "This program belongs to Doma, and Doma starts it. It reads pictures for others."
        );
        return ExitCode::from(2);
    };
    // The last chance to open anything.
    let fonts = is_drawing.then(drawing::fonts).unwrap_or_default();
    let ends = || Ok((cage::input()?, cage::output()?));
    let answered = ends().and_then(|(file, out)| {
        cage::close(want)?;
        answer(want, &file, out, &fonts)
    });
    match answered {
        Ok(()) => ExitCode::SUCCESS,
        Err(_) => ExitCode::FAILURE,
    }
}

fn answer(want: Want, file: &[u8], out: File, fonts: &drawing::Fonts) -> io::Result<()> {
    let mut out = io::BufWriter::with_capacity(1 << 18, out);
    let no = match want {
        Want::Moving(side) => frames::write(file, side, &mut out)?,
        Want::Small(side) => match decode::small(file, side, fonts) {
            Ok(small) => return small.write(&mut out),
            Err(no) => no,
        },
        Want::Whole(most) => match decode::whole(file, most, fonts) {
            Ok(whole) => return whole.write(&mut out),
            Err(no) => no,
        },
    };
    let outcome = match no {
        No::Unknown => Outcome::Unknown,
        No::Damaged => Outcome::Damaged,
        No::TooLarge => Outcome::TooLarge,
    };
    Head::problem(outcome).write(&mut out)?;
    out.flush()
}

/// A picture that is no larger than what was asked for. The colors are multiplied with the opacity.
pub struct Small {
    /// The size of the picture itself.
    pub own: (u32, u32),
    pub pixels: RgbaImage,
    /// How long it shows, if it is a frame of one that moves.
    pub delay: Option<u32>,
}

impl Small {
    pub fn write(&self, out: &mut impl Write) -> io::Result<()> {
        let head = Head {
            outcome: Outcome::Fine,
            width: self.own.0,
            height: self.own.1,
            is_clear: true,
            moves: self.delay.is_some(),
            delay: self.delay.unwrap_or(0),
            levels: 1,
        };
        head.write(out)?;
        out.write_all(&self.pixels.width().to_le_bytes())?;
        out.write_all(&self.pixels.height().to_le_bytes())?;
        out.write_all(&self.pixels)?;
        out.flush()
    }
}

/// The two ends of this process. They are open already.
fn standing(fd: std::os::fd::BorrowedFd) -> io::Result<File> {
    Ok(File::from(rustix::io::fcntl_dupfd_cloexec(fd, 3)?))
}
