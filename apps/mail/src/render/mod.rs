//! One new copy of the Mail binary per rendered message. It starts no
//! desktop or mail services. Its entire input and output are two anonymous
//! files, and the window accepts only a bounded rectangle of opaque pixels.
mod body;
mod images;
pub(crate) use images::sources;
mod layout;

use doma_toolkit::Picture;
use rustix::{
    event::{PollFd, PollFlags},
    fs::{MemfdFlags, SealFlags},
    process::{Pid, PidfdFlags, Resource, Rlimit},
};
use seccompiler::{BpfProgram, SeccompAction, SeccompFilter};
use std::{
    fs::File,
    io::{self, Read, Seek, Write},
    path::Path,
    process::{Command, ExitCode, Stdio},
    time::Duration,
};

type Images = std::collections::BTreeMap<String, Picture>;

pub(crate) const INPUT: usize = 2 << 20;
const OUTPUT: usize = 32 << 20;
const WIDTH: std::ops::RangeInclusive<u32> = 128..=4096;
const HEIGHT: u32 = 32_768;

/// The width is in physical pixels. The scale turns the same Doma type and
/// spacing used by the rest of the window into pixels inside the helper.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Pane {
    pub width: u32,
    pub scale: f32,
}

impl Pane {
    pub fn new(width: i32, scale: f32) -> Self {
        Self {
            width: (width.max(0) as u32).clamp(*WIDTH.start(), *WIDTH.end()),
            scale,
        }
    }

    fn valid(self) -> bool {
        WIDTH.contains(&self.width) && (0.5..=8.0).contains(&self.scale)
    }
}

fn memory() -> io::Result<File> {
    let flags = MemfdFlags::CLOEXEC | MemfdFlags::ALLOW_SEALING;
    Ok(File::from(rustix::fs::memfd_create("mail", flags)?))
}

fn seal(file: &File) -> io::Result<()> {
    let flags = SealFlags::WRITE | SealFlags::GROW | SealFlags::SHRINK | SealFlags::SEAL;
    Ok(rustix::fs::fcntl_add_seals(file, flags)?)
}

/// Production uses /proc/self/exe. A process test passes the built binary.
#[doc(hidden)]
pub fn render_at(program: &Path, html: &str, width: u32) -> io::Result<Picture> {
    render_with_pictures(program, html, width, &Images::new()).map(|(picture, _)| picture)
}

/// Only already-decoded, bounded pictures are passed to the isolated process.
#[doc(hidden)]
pub fn render_with_pictures(
    program: &Path,
    html: &str,
    width: u32,
    images: &Images,
) -> io::Result<(Picture, Vec<String>)> {
    render(program, html, Pane { width, scale: 1.0 }, images)
}

pub(crate) fn render(
    program: &Path,
    html: &str,
    pane: Pane,
    images: &Images,
) -> io::Result<(Picture, Vec<String>)> {
    if !pane.valid() || html.is_empty() || html.len() > INPUT {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let mut input = memory()?;
    images::send(&mut input, html, images)?;
    input.rewind()?;
    seal(&input)?;
    let mut output = memory()?;
    let mut command = Command::new(program);
    // Like the picture reader, a library test can be its own helper.
    #[cfg(test)]
    if program == std::env::current_exe()? {
        command.args(["--exact", "render::tests::renderer", "--nocapture", "--"]);
    }
    let mut child = command
        .args([
            "--render-message",
            &pane.width.to_string(),
            &pane.scale.to_string(),
        ])
        .env_clear()
        .current_dir("/")
        .stdin(input)
        .stdout(output.try_clone()?)
        .stderr(Stdio::null())
        .spawn()?;
    let finished = || -> io::Result<bool> {
        let fd = rustix::process::pidfd_open(Pid::from_child(&child), PidfdFlags::empty())?;
        let limit = Duration::from_secs(8)
            .try_into()
            .map_err(io::Error::other)?;
        Ok(rustix::event::poll(&mut [PollFd::new(&fd, PollFlags::IN)], Some(&limit))? == 1)
    };
    let done = finished();
    if !matches!(done, Ok(true)) {
        let _ = child.kill();
    }
    let status = child.wait()?;
    if !done? || !status.success() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    seal(&output)?;
    output.rewind()?;
    Ok((pixels(output, pane.width)?, images::sources(html)))
}

fn pixels(mut file: File, width: u32) -> io::Result<Picture> {
    let len = file.metadata()?.len();
    let stride = u64::from(width) * 4;
    if len == 0
        || len > OUTPUT as u64
        || !len.is_multiple_of(stride)
        || len / stride > u64::from(HEIGHT)
    {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut pixels = vec![[0u8; 4]; (len / 4) as usize];
    file.read_exact(pixels.as_flattened_mut())?;
    if pixels.iter().any(|p| p[3] != 255) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(Picture {
        width,
        height: (len / stride) as u32,
        pixels: pixels.into(),
    })
}

/// This is a single-threaded renderer. It needs neither new descriptors nor
/// subprocesses, clocks, files, sockets, signals to others or a script engine.
fn isolate() -> io::Result<()> {
    // SAFETY: at process entry the child owns no Rust handles above stderr.
    // A descriptor not explicitly passed to this child must be closed too.
    if unsafe { libc::syscall(libc::SYS_close_range, 3u32, u32::MAX, 0u32) } != 0 {
        return Err(io::Error::last_os_error());
    }
    for (what, most) in [
        (Resource::As, 512 << 20),
        (Resource::Cpu, 5),
        (Resource::Fsize, OUTPUT as u64),
        (Resource::Core, 0),
    ] {
        rustix::process::setrlimit(
            what,
            Rlimit {
                current: Some(most),
                maximum: Some(most),
            },
        )?;
    }
    let allowed = [
        libc::SYS_read,
        libc::SYS_write,
        libc::SYS_writev,
        libc::SYS_close,
        libc::SYS_mmap,
        libc::SYS_munmap,
        libc::SYS_mremap,
        libc::SYS_mprotect,
        libc::SYS_madvise,
        libc::SYS_brk,
        libc::SYS_futex,
        libc::SYS_getrandom,
        libc::SYS_getpid,
        libc::SYS_gettid,
        libc::SYS_sigaltstack,
        libc::SYS_rt_sigreturn,
        libc::SYS_rt_sigprocmask,
        libc::SYS_rt_sigaction,
        libc::SYS_exit,
        libc::SYS_exit_group,
    ];
    let rules = allowed.into_iter().map(|nr| (nr, Vec::new())).collect();
    let arch = std::env::consts::ARCH
        .try_into()
        .map_err(io::Error::other)?;
    let filter = SeccompFilter::new(
        rules,
        SeccompAction::Errno(libc::EPERM as u32),
        SeccompAction::Allow,
        arch,
    )
    .map_err(io::Error::other)?;
    let program: BpfProgram = filter.try_into().map_err(io::Error::other)?;
    seccompiler::apply_filter(&program).map_err(io::Error::other)
}

pub(super) fn child() -> ExitCode {
    let mut args = std::env::args_os().rev();
    let scale = args.next().and_then(|v| v.to_str()?.parse().ok());
    let width = args.next().and_then(|v| v.to_str()?.parse().ok());
    let (Some(width), Some(scale)) = (width, scale) else {
        return ExitCode::FAILURE;
    };
    let pane = Pane { width, scale };
    if !pane.valid() || isolate().is_err() {
        return ExitCode::FAILURE;
    }
    let Ok((html, images)) = images::receive(&mut io::stdin().lock()) else {
        return ExitCode::FAILURE;
    };
    let Some(pixels) = layout::draw(&html, pane, &images) else {
        return ExitCode::FAILURE;
    };
    let mut out = io::stdout().lock();
    if out.write_all(&pixels).and_then(|()| out.flush()).is_err() {
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renderer() {
        if std::env::args().any(|arg| arg == "--render-message") {
            // Discard the line written by the test runner before drawing.
            let out = io::stdout();
            rustix::fs::ftruncate(&out, 0).unwrap();
            rustix::fs::seek(&out, rustix::fs::SeekFrom::Start(0)).unwrap();
            std::process::exit(i32::from(child() != ExitCode::SUCCESS));
        }
    }

    #[test]
    fn formatted_links_keep_labels_and_written_addresses_without_appending_targets() {
        let html = concat!(
            "<a href='https://birch.example'><img src='https://assets.example/logo' alt='Birch Press'></a>",
            "<a href='https://dispatch.example/receipt'><b>Download receipt</b></a>",
            "<p>Also at https://shop.example/</p>",
            "<a href='https://other.example/path'>https://other.example/path</a>"
        );
        let blocks = body::blocks(html, Pane::new(400, 1.)).unwrap();
        let [body::Block::Image(logo), body::Block::Words(words)] = &blocks[..] else {
            panic!("a linked picture must not create a line for its address")
        };
        assert_eq!(logo.alt, "Birch Press");
        assert_eq!(
            words.text.as_ref(),
            "Download receipt\n\nAlso at https://shop.example/\n\nhttps://other.example/path"
        );
        assert!(words.spans[0].underline);
    }

    #[test]
    fn text_and_picture_dimensions_use_the_same_display_scale() {
        let program = std::env::current_exe().unwrap();
        let address = "https://assets.example/banner";
        let pixel = [117, 184, 203, 255];
        let banner = Picture {
            width: 96,
            height: 48,
            pixels: vec![pixel; 96 * 48].into(),
        };
        let images = [(address.to_owned(), banner)].into();
        let html = format!(
            "<p style='font-size:1px'>Receipt</p><img src='{address}' width='48'>\
             <img src='{address}' width='25%'><img src='{address}'>"
        );
        let look = doma_toolkit::Look::built_in();
        for scale in [1., 1.5, 2.] {
            let px = |n| doma_toolkit::px(n, scale) as u32;
            let pane = Pane::new(px(256.) as i32, scale);
            let (picture, _) = render(&program, &html, pane, &images).unwrap();
            let line = px(look.text(doma_toolkit::Type::Body).line);
            let spacing = 6 * px(look.size.unit);
            assert_eq!(picture.height, line + spacing + px(24. + 32. + 48.));
            let colored = picture.pixels.iter().filter(|&&p| p == pixel).count();
            let area = px(48.) * px(24.) + px(64.) * px(32.) + px(96.) * px(48.);
            assert_eq!(colored, area as usize);
        }
    }

    #[test]
    fn the_helper_cannot_read_files_use_inherited_handles_or_open_a_socket() {
        const CASE: &str =
            "render::tests::the_helper_cannot_read_files_use_inherited_handles_or_open_a_socket";
        if std::env::args().any(|arg| arg == "inside") {
            let outside = File::open("/").unwrap();
            let fd = std::os::fd::IntoRawFd::into_raw_fd(outside);
            isolate().unwrap();
            // SAFETY: read uses a valid local buffer. The fd must now be closed.
            let closed = unsafe { libc::read(fd, [0u8; 1].as_mut_ptr().cast(), 1) } == -1
                && io::Error::last_os_error().raw_os_error() == Some(libc::EBADF);
            let denied = std::fs::read("/etc/passwd").is_err()
                && std::net::TcpListener::bind("127.0.0.1:0").is_err()
                && Command::new("/bin/true").status().is_err();
            std::process::exit(i32::from(!closed || !denied));
        }
        let status = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", CASE, "--nocapture", "--", "inside"])
            .stdout(Stdio::null())
            .status()
            .unwrap();
        assert!(status.success());
    }

    #[test]
    fn malformed_or_transparent_answers_are_never_displayed() {
        for count in [0, 1, 512, 513, OUTPUT as u64 + 1] {
            let file = memory().unwrap();
            file.set_len(count).unwrap();
            assert!(pixels(file, 128).is_err());
        }
    }
}
