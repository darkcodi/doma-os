//! Pictures that move, one frame at a time.

use std::{
    io::Read,
    path::{Path, PathBuf},
    process::{Child, ChildStdout, Stdio},
    time::Duration,
};

use crate::{
    Problem, Small,
    answer::{HEAD, Head, Outcome, Want, number_at},
    ask, testing,
};

/// No frame is shorter than this. Browsers have the same rule, because some files say 0 and don't mean it.
const SHORTEST: u32 = 20;

/// The frames of a picture, without an end: after the last comes the first. The reader waits as long as nobody asks for the
/// next one, and ends with this.
pub struct Moving {
    file: PathBuf,
    side: u32,
    child: Child,
    out: ChildStdout,
    /// How many came from this reader.
    frames: u64,
}

#[derive(Debug, Clone)]
pub struct Frame {
    pub picture: Small,
    pub lasts: Duration,
}

/// Begins to read a picture that moves, with no side longer than this.
pub fn moving(file: &Path, side: u32) -> Result<Moving, Problem> {
    let (child, out) = start(file, side)?;
    Ok(Moving {
        file: file.to_owned(),
        side,
        child,
        out,
        frames: 0,
    })
}

fn start(file: &Path, side: u32) -> Result<(Child, ChildStdout), Problem> {
    let (open, _) = ask::open(file)?;
    let mut command = ask::reader(file, open, Want::Moving(side))?;
    let mut child = command
        .stdout(Stdio::piped())
        .spawn()
        .map_err(Problem::NoReader)?;
    let mut out = child.stdout.take().ok_or(Problem::Damaged)?;
    if ask::READER
        .get()
        .is_some_and(|(_, words)| !words.is_empty())
    {
        skip_words(&mut out);
    }
    Ok((child, out))
}

/// A test program that reads for itself says first that it runs a test. Nobody else does.
fn skip_words(out: &mut ChildStdout) {
    let mut byte = [0];
    while matches!(out.read(&mut byte), Ok(1)) && byte != [testing::MARK] {}
}

impl Moving {
    /// The next frame. Waits until it is there.
    pub fn next_frame(&mut self) -> Result<Frame, Problem> {
        match self.read() {
            Ok(frame) => {
                self.frames += 1;
                Ok(frame)
            }
            // A reader has only so much time, and somebody may look at a picture for hours.
            Err(Problem::Damaged) if self.frames > 1 => {
                self.end();
                (self.child, self.out) = start(&self.file, self.side)?;
                self.frames = 0;
                self.read()
            }
            Err(problem) => Err(problem),
        }
    }

    fn read(&mut self) -> Result<Frame, Problem> {
        let mut head = [0; HEAD * 4];
        self.exact(&mut head)?;
        let head = Head::read(&head).ok_or(Problem::Damaged)?;
        match head.outcome {
            Outcome::Fine => {}
            Outcome::Unknown => return Err(Problem::Unknown),
            Outcome::Damaged => return Err(Problem::Damaged),
            Outcome::TooLarge => return Err(Problem::TooLarge),
        }
        let mut size = [0; 8];
        self.exact(&mut size)?;
        let width = number_at(&size, 0).unwrap_or(0);
        let height = number_at(&size, 1).unwrap_or(0);
        let fits = |side: u32| (1..=self.side).contains(&side);
        if head.levels != 1 || !fits(width) || !fits(height) {
            return Err(Problem::Damaged);
        }
        let mut pixels = vec![[0; 4]; width as usize * height as usize];
        self.exact(pixels.as_flattened_mut())?;
        Ok(Frame {
            picture: Small {
                width,
                height,
                pixels,
            },
            lasts: Duration::from_millis(u64::from(head.delay.clamp(SHORTEST, 60_000))),
        })
    }

    fn exact(&mut self, into: &mut [u8]) -> Result<(), Problem> {
        self.out.read_exact(into).map_err(|_| Problem::Damaged)
    }

    fn end(&mut self) {
        // It may have ended by itself.
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Drop for Moving {
    fn drop(&mut self) {
        self.end();
    }
}
