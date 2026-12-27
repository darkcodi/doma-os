//! Pictures that somebody else made, decoded in a process that can't reach anything (docs/SECURITY.md, "Sensitive
//! settings"). Opening a profile isn't trusting its author yet, and a picture can be made to take over its decoder.
//!
//! ```text
//! System Properties                            the same program, started again
//! ─────────────────                            ────────────────────────────────
//! opens the file          ──── stdin ────▶     gives up everything but reading, writing and memory
//! checks size and length  ◀─── stdout ───      decodes, scales down, writes plain pixels
//! ```
//!
//! The decoder gets the open file and never a name. Before it looks at a single byte, the kernel takes away its right to
//! open files, connect, start programs or look at other processes (seccomp), and limits its memory and time. Whatever it
//! answers is checked like any other foreign data: a size within the limits, and exactly that many pixels.

use image::{ImageReader, Limits};
use rustix::fs::{FileType, Mode, OFlags};
use rustix::process::{Resource, Rlimit, setrlimit};
use seccompiler::{BpfProgram, SeccompAction, SeccompFilter};
use std::io::{self, Cursor, Read, Write};
use std::path::Path;
use std::process::{Command, ExitCode, Stdio};
use std::sync::mpsc;
use std::time::Duration;

/// The first word on the command line of a decoder. Nobody types it.
pub const DECODE: &str = "--decode-picture";

/// Wallpapers for large displays have about 30 MB.
const LARGEST_FILE: u64 = 64 * 1024 * 1024;
const LARGEST_SIDE: u32 = 16_384;
const MEMORY: u64 = 1024 * 1024 * 1024;
/// A slow laptop takes two seconds for the largest wallpaper.
const PATIENCE: Duration = Duration::from_secs(20);

/// Plain pixels: red, green, blue and alpha, row by row, not multiplied.
#[derive(Clone, PartialEq, Eq)]
pub struct Pixels {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl std::fmt::Debug for Pixels {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Pixels({}×{})", self.width, self.height)
    }
}

/// One of the pictures that come with Doma, which is no stranger's file.
pub fn of_doma(name: &str, width: u32, height: u32) -> io::Result<Pixels> {
    let picture = doma_look::LookPlace::find().wallpaper(name, width, height);
    let picture = picture.ok_or_else(|| io::Error::other("this Doma doesn't have it"))?;
    Ok(Pixels {
        width: picture.width,
        height: picture.height,
        rgba: picture.bytes().to_vec(),
    })
}

/// Decodes a picture so that it fits into this size, in a process of `program`, which is System Properties. Blocks until it is
/// there. The error is for the log: on screen, the picture is just missing.
pub fn decode(program: &Path, file: &Path, width: u32, height: u32) -> io::Result<Pixels> {
    decode_with(Command::new(program).arg(DECODE), file, width, height)
}

fn decode_with(decoder: &mut Command, file: &Path, width: u32, height: u32) -> io::Result<Pixels> {
    // Not through a link, and without waiting for whoever is behind a pipe with this name.
    let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
    let picture = rustix::fs::open(file, flags, Mode::empty())?;
    let stat = rustix::fs::fstat(&picture)?;
    if FileType::from_raw_mode(stat.st_mode) != FileType::RegularFile {
        return Err(io::Error::other("it isn't a file"));
    }
    if stat.st_size as u64 > LARGEST_FILE {
        return Err(io::Error::other("it is too large"));
    }
    let mut child = decoder
        .args([width.to_string(), height.to_string()])
        .env_clear()
        .stdin(Stdio::from(picture))
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let Some(mut out) = child.stdout.take() else {
        return Err(io::Error::other("there is no pipe to the decoder"));
    };
    // Reading ends when the decoder does, so the watch only has to end the decoder.
    let (done, watch) = mpsc::channel::<()>();
    let reader = std::thread::spawn(move || {
        let answer = read_answer(&mut out, width, height);
        drop(done);
        answer
    });
    if watch.recv_timeout(PATIENCE) == Err(mpsc::RecvTimeoutError::Timeout) {
        child.kill()?;
    }
    let status = child.wait()?;
    let answer = reader
        .join()
        .map_err(|_| io::Error::other("the reader stopped"))?;
    if !status.success() {
        return Err(io::Error::other(format!("the decoder gave up: {status}")));
    }
    answer
}

/// Believes nothing that a decoder says.
fn read_answer(from: &mut impl Read, width: u32, height: u32) -> io::Result<Pixels> {
    let mut size = [0; 8];
    from.read_exact(&mut size)?;
    let number =
        |at: usize| u32::from_le_bytes([size[at], size[at + 1], size[at + 2], size[at + 3]]);
    let (w, h) = (number(0), number(4));
    if w == 0 || h == 0 || w > width || h > height {
        return Err(io::Error::other(format!(
            "{w}×{h} isn't what was asked for"
        )));
    }
    let bytes = w as u64 * h as u64 * 4;
    let mut rgba = Vec::new();
    // One more than there should be, to notice it.
    from.take(bytes + 1).read_to_end(&mut rgba)?;
    if rgba.len() as u64 != bytes {
        return Err(io::Error::other("the number of pixels is wrong"));
    }
    Ok(Pixels {
        width: w,
        height: h,
        rgba,
    })
}

/// The decoder, if that is what this process was started as. Call it first in `main`, before anything else is opened.
pub fn run_as_decoder() -> Option<ExitCode> {
    let mut args = std::env::args().skip(1);
    if args.next().as_deref() != Some(DECODE) {
        return None;
    }
    let side = |text: Option<String>| text?.parse().ok().filter(|n| *n <= LARGEST_SIDE);
    let (Some(width), Some(height)) = (side(args.next()), side(args.next())) else {
        return Some(ExitCode::FAILURE);
    };
    // Without a cage, nothing is decoded at all.
    Some(match confine().and_then(|()| answer(width, height)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(_) => ExitCode::FAILURE,
    })
}

fn answer(width: u32, height: u32) -> io::Result<()> {
    let mut file = Vec::new();
    io::stdin()
        .lock()
        .take(LARGEST_FILE + 1)
        .read_to_end(&mut file)?;
    let wrong = |e: image::ImageError| io::Error::other(e.to_string());
    let mut reader = ImageReader::new(Cursor::new(&file)).with_guessed_format()?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(LARGEST_SIDE);
    limits.max_image_height = Some(LARGEST_SIDE);
    limits.max_alloc = Some(MEMORY / 2);
    reader.limits(limits);
    let picture = reader.decode().map_err(wrong)?;
    let picture = if picture.width() > width || picture.height() > height {
        picture.thumbnail(width.max(1), height.max(1))
    } else {
        picture
    };
    let picture = picture.into_rgba8();
    let mut out = io::stdout().lock();
    out.write_all(&picture.width().to_le_bytes())?;
    out.write_all(&picture.height().to_le_bytes())?;
    out.write_all(picture.as_raw())?;
    out.flush()
}

/// Everything a decoder may ask of the kernel: read and write what is open, get and return memory, end.
const ALLOWED: &[libc::c_long] = &[
    libc::SYS_read,
    libc::SYS_write,
    libc::SYS_close,
    libc::SYS_lseek,
    libc::SYS_mmap,
    libc::SYS_munmap,
    libc::SYS_mremap,
    libc::SYS_mprotect,
    libc::SYS_madvise,
    libc::SYS_brk,
    libc::SYS_futex,
    libc::SYS_sigaltstack,
    libc::SYS_rt_sigreturn,
    libc::SYS_rt_sigprocmask,
    libc::SYS_rt_sigaction,
    libc::SYS_getrandom,
    libc::SYS_exit,
    libc::SYS_exit_group,
];

/// Gives up everything but [`ALLOWED`], for good. What is refused fails like a missing permission.
fn confine() -> io::Result<()> {
    let limit = |resource, most| {
        let limit = Rlimit {
            current: Some(most),
            maximum: Some(most),
        };
        setrlimit(resource, limit)
    };
    limit(Resource::As, MEMORY)?;
    limit(Resource::Cpu, PATIENCE.as_secs())?;
    limit(Resource::Core, 0)?;
    limit(Resource::Fsize, 0)?;
    let rules = ALLOWED.iter().map(|call| (*call, Vec::new())).collect();
    let arch = std::env::consts::ARCH
        .try_into()
        .map_err(|e| io::Error::other(format!("{e:?}")))?;
    let refused = SeccompAction::Errno(libc::EPERM as u32);
    let filter = SeccompFilter::new(rules, refused, SeccompAction::Allow, arch)
        .map_err(|e| io::Error::other(e.to_string()))?;
    let filter: BpfProgram = filter
        .try_into()
        .map_err(|e: seccompiler::BackendError| io::Error::other(e.to_string()))?;
    // Also sets no_new_privs, which the kernel asks for.
    seccompiler::apply_filter(&filter).map_err(|e| io::Error::other(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::path::PathBuf;

    /// This test program again, as a decoder.
    fn decoder(what: &str) -> Command {
        let mut command = Command::new(std::env::current_exe().unwrap());
        command.args([
            "--exact",
            "picture::tests::in_the_cage",
            "--nocapture",
            "--",
        ]);
        command.arg(what);
        command
    }

    /// Not a test of its own: what the other tests start as another process.
    #[test]
    fn in_the_cage() {
        let args: Vec<String> = std::env::args().collect();
        let Some(at) = args.iter().position(|a| a == "decode" || a == "break-out") else {
            return;
        };
        let code = if args[at] == "decode" {
            let side = |n: usize| args[at + n].parse().unwrap();
            confine().and_then(|()| answer(side(1), side(2))).is_err() as i32
        } else {
            break_out()
        };
        // The rest of the test program would like to do more than it can now.
        std::process::exit(code)
    }

    /// Tries what a decoder that was taken over would try. The number says what worked.
    fn break_out() -> i32 {
        let port = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = port.local_addr().unwrap();
        // Asking for it later is refused, too.
        let parent = rustix::process::getppid().unwrap();
        confine().unwrap();
        let tries: [&dyn Fn() -> bool; 6] = [
            &|| std::fs::read("/etc/passwd").is_ok(),
            &|| std::fs::read_dir("/").is_ok(),
            &|| std::fs::write("/tmp/doma-was-here", "").is_ok(),
            &|| std::net::TcpStream::connect(address).is_ok(),
            &|| Command::new("/bin/true").status().is_ok(),
            &|| rustix::process::test_kill_process(parent).is_ok(),
        ];
        let worked = tries.iter().position(|works| works());
        worked.map_or(0, |at| at as i32 + 1)
    }

    fn folder() -> tempfile::TempDir {
        tempfile::tempdir().unwrap()
    }
    fn png(folder: &tempfile::TempDir, width: u32, height: u32) -> PathBuf {
        let path = folder.path().join("meadow.png");
        let picture = image::RgbImage::from_fn(width, height, |x, _| {
            image::Rgb(if x < width / 2 {
                [90, 140, 60]
            } else {
                [20, 40, 200]
            })
        });
        picture.save(&path).unwrap();
        path
    }

    /// The test program prints a few lines before the decoder answers.
    fn decode_in_test(file: &Path, width: u32, height: u32) -> io::Result<Pixels> {
        let output = decoder("decode")
            .args([width.to_string(), height.to_string()])
            .stdin(std::fs::File::open(file)?)
            .stderr(Stdio::null())
            .output()?;
        if !output.status.success() {
            return Err(io::Error::other("the decoder gave up"));
        }
        // Everything from the size on.
        let at = output.stdout.windows(8).position(|w| {
            let n = |i: usize| u32::from_le_bytes([w[i], w[i + 1], w[i + 2], w[i + 3]]);
            n(0) > 0 && n(0) <= width && n(4) > 0 && n(4) <= height
        });
        read_answer(&mut &output.stdout[at.unwrap()..], width, height)
    }

    #[test]
    fn a_picture_is_decoded_and_scaled_down() {
        let folder = folder();
        let pixels = decode_in_test(&png(&folder, 400, 300), 200, 200).unwrap();
        assert_eq!((pixels.width, pixels.height), (200, 150));
        assert_eq!(pixels.rgba[..4], [90, 140, 60, 255]);
        assert_eq!(pixels.rgba[199 * 4..200 * 4], [20, 40, 200, 255]);
    }

    #[test]
    fn whoever_takes_over_the_decoder_reaches_nothing() {
        let status = decoder("break-out").stdout(Stdio::null()).status().unwrap();
        assert_eq!(status.code(), Some(0), "the number says what worked");
    }

    #[test]
    fn only_a_plain_file_is_a_picture() {
        let folder = folder();
        let real = png(&folder, 4, 4);
        let link = folder.path().join("link.png");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let me = std::env::current_exe().unwrap();
        assert!(decode(&me, &link, 10, 10).is_err());
        assert!(decode(&me, folder.path(), 10, 10).is_err());
        assert!(decode(&me, Path::new("/dev/zero"), 10, 10).is_err());
        let pipe = folder.path().join("pipe.png");
        rustix::fs::mknodat(rustix::fs::CWD, &pipe, FileType::Fifo, Mode::RUSR, 0).unwrap();
        assert!(decode(&me, &pipe, 10, 10).is_err(), "and it doesn't wait");
    }

    #[test]
    fn an_answer_that_lies_is_refused() {
        let answer = |w: u32, h: u32, bytes: usize| {
            let mut data = [w.to_le_bytes(), h.to_le_bytes()].concat();
            data.resize(8 + bytes, 7);
            read_answer(&mut data.as_slice(), 10, 10)
        };
        assert!(answer(10, 10, 400).is_ok());
        assert!(answer(11, 10, 440).is_err());
        assert!(answer(0, 10, 0).is_err());
        assert!(answer(10, 10, 399).is_err());
        assert!(answer(10, 10, 401).is_err());
    }
}
