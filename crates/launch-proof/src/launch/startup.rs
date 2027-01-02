//! A disposable guest can classify one bounded sample of standard error.
//! Its contents are untrusted and never decide a permission or test result.
use rustix::fs::{OFlags, fcntl_setfl};
use std::io::{self, PipeReader, PipeWriter, Read};

/// Only this module can make the pair. No caller supplies a descriptor.
pub struct Startup {
    reader: PipeReader,
    pub(super) writer: PipeWriter,
    #[cfg(feature = "nested-proof")]
    pub(super) listener: std::sync::OnceLock<std::os::fd::OwnedFd>,
}

impl Startup {
    pub fn new() -> io::Result<Self> {
        let (reader, writer) = io::pipe()?;
        fcntl_setfl(&reader, OFlags::NONBLOCK)?;
        fcntl_setfl(&writer, OFlags::NONBLOCK)?;
        Ok(Self {
            reader,
            writer,
            #[cfg(feature = "nested-proof")]
            listener: std::sync::OnceLock::new(),
        })
    }

    #[cfg(feature = "nested-proof")]
    pub fn listener(&self) -> io::Result<&std::os::fd::OwnedFd> {
        self.listener.get().ok_or_else(super::refused)
    }

    /// Sample once even if the app lives on or a descendant holds the pipe.
    /// Only fixed labels and a bounded source line can leave this module.
    pub fn diagnostic(self) -> io::Result<Option<String>> {
        self.sample(classify)
    }

    /// The GTK check also needs warnings that precede an early exit.
    /// Never report source locations or values supplied by the app.
    pub fn display_diagnostic(self) -> io::Result<Option<String>> {
        self.sample(display)
    }

    fn sample(mut self, classify: fn(&[u8]) -> Option<String>) -> io::Result<Option<String>> {
        let mut bytes = [0; 8192];
        match self.reader.read(&mut bytes) {
            Ok(n) => Ok(classify(&bytes[..n])),
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => Ok(None),
            Err(error) => Err(error),
        }
    }
}

fn reason(fatal: &str) -> &'static str {
    [
        ("Operation not permitted", " (EPERM)"),
        ("Permission denied", " (EACCES)"),
        ("No such file or directory", " (ENOENT)"),
        ("Invalid argument", " (EINVAL)"),
        ("Function not implemented", " (ENOSYS)"),
        ("Bad file descriptor", " (EBADF)"),
        ("Broken pipe", " (EPIPE)"),
        ("Connection reset by peer", " (ECONNRESET)"),
        ("Resource temporarily unavailable", " (EAGAIN)"),
    ]
    .into_iter()
    .find_map(|(message, name)| fatal.contains(message).then_some(name))
    .unwrap_or_default()
}

fn glib_fatal(text: &str, fallback: Option<&str>) -> Option<String> {
    if let Some(fatal) = text
        .lines()
        .find(|line| line.contains("GLib-ERROR") || line.contains("GLib-GIO-ERROR"))
    {
        // GLib's POSIX errors name the operation in a "during" clause.
        // Match above the general thread category, without printing the
        // function, source path or the thread's caller-selected name.
        let lower = fatal.to_ascii_lowercase();
        let category = [
            ("pthread_create", "pthread_create"),
            (
                "pthread_attr_setinheritsched",
                "pthread_attr_setinheritsched",
            ),
            ("pthread_attr_setstacksize", "pthread_attr_setstacksize"),
            ("pthread_getaffinity_np", "pthread_getaffinity_np"),
            ("pthread_setname_np", "pthread_setname_np"),
            ("pthread_sigmask", "pthread_sigmask"),
            ("pthread_", "POSIX thread setup"),
            ("gthread-posix.c", "POSIX thread setup"),
            ("creating thread", "thread creation"),
            ("creating pipes for gwakeup", "wakeup pipe creation"),
            (
                "set pipes non-blocking for gwakeup",
                "nonblocking wakeup pipes",
            ),
            ("gwakeup", "wakeup"),
            ("failed to create pipe", "pipe creation"),
            ("settings schema", "settings schema"),
            ("unable to duplicate fd", "descriptor duplication"),
            ("failed to create xdg_runtime_dir", "runtime directory"),
            ("getpwuid_r()", "user lookup"),
            ("getauxval", "auxiliary vector"),
            ("pidfd_open", "pidfd lookup"),
            ("poll(2)", "poll"),
            ("unable to create socket", "socket creation"),
            ("error setting fd nonblocking", "nonblocking descriptor"),
            ("failed to allocate", "allocation"),
        ]
        .into_iter()
        .find_map(|(marker, label)| lower.contains(marker).then_some(label))
        .or(fallback)?;
        return Some(format!("GLib {category}{}", reason(fatal)));
    }
    None
}

fn display(bytes: &[u8]) -> Option<String> {
    if bytes.is_empty() {
        return None;
    }
    // Read backwards so routine warnings cannot crowd out the last failure.
    let text = String::from_utf8_lossy(bytes);
    let mut labels = Vec::new();
    for line in text.lines().rev() {
        let lower = line.to_ascii_lowercase();
        let find = |markers: &[(&str, &'static str)]| {
            markers
                .iter()
                .find_map(|(key, label)| lower.contains(*key).then_some(*label))
        };
        let library = find(&[
            ("glib-gobject-", "GObject"),
            ("glib-gio-", "GIO"),
            ("glib-", "GLib"),
            ("gdkpixbuf", "GdkPixbuf"),
            ("gtk-", "GTK"),
            ("gdk-", "GDK"),
            ("pango", "Pango"),
            ("fontconfig", "Fontconfig"),
            ("cairo", "Cairo"),
            ("xkb", "XKB"),
            ("wayland", "Wayland"),
            ("wl_display", "Wayland"),
            ("wl_shm", "Wayland"),
            ("wl_surface", "Wayland"),
            ("xdg_wm_base", "Wayland"),
            ("glibc", "libc"),
        ]);
        let issue = find(&[
            // A GDK error can carry the same errno at several stages.
            // Never report the display name, object ID or protocol text.
            ("flushing", "display flush"),
            ("flush display", "display flush"),
            ("wl_display_flush", "display flush"),
            ("reading events", "event read"),
            ("read events", "event read"),
            ("wl_display_read_events", "event read"),
            ("wl_display_prepare_read", "prepare read"),
            ("dispatching", "dispatch"),
            ("wl_display_dispatch", "dispatch"),
            ("roundtrip", "round trip"),
            ("shm_open", "shared memory open"),
            ("shm_unlink", "shared memory unlink"),
            ("ftruncate", "buffer size"),
            ("wl_shm_pool", "buffer pool"),
            ("shm pool", "buffer pool"),
            ("wl_shm", "shared memory"),
            ("shm file", "shared memory file"),
            ("shm buffer", "shared memory buffer"),
            ("wl_surface", "surface"),
            ("xdg_wm_base", "window manager"),
            ("sending request", "request send"),
            ("sendmsg", "socket send"),
            ("recvmsg", "socket receive"),
            ("file descriptor", "descriptor"),
            ("futex", "futex"),
            ("rseq", "rseq"),
            ("pthread_", "thread setup"),
            ("stack smashing", "stack check"),
            ("buffer overflow", "buffer check"),
            ("malloc", "allocation"),
            ("failed to allocate", "allocation"),
            ("cannot open display", "display connection"),
            ("unable to init server", "display connection"),
            ("xdg_runtime_dir", "runtime directory"),
            ("settings schema", "settings schema"),
            ("session bus", "session bus"),
            ("d-bus", "D-Bus"),
            ("memfd", "memory file"),
            ("anonymous file", "anonymous file"),
            ("shared memory", "shared memory"),
            ("mmap", "memory mapping"),
            ("protocol error", "protocol error"),
            ("marshalling", "protocol arguments"),
            ("socket", "socket"),
            ("pipe", "pipe"),
            ("theme", "theme"),
            ("font ", "font"),
            ("cache", "cache"),
            ("assertion", "assertion"),
            ("assert failed", "assertion"),
            ("bail out!", "abort"),
            ("critical", "critical"),
            ("warning", "warning"),
            ("error", "error"),
        ]);
        let label = if let Some(fatal) = glib_fatal(line, None) {
            fatal
        } else {
            let suffix = reason(line);
            match (library, issue) {
                (Some(lib), Some(kind)) => format!("{lib} {kind}{suffix}"),
                (Some(lib), None) => format!("{lib}{suffix}"),
                (None, Some(kind)) => format!("{kind}{suffix}"),
                (None, None) if !suffix.is_empty() => format!("startup{suffix}"),
                _ => continue,
            }
        };
        if !labels.contains(&label) {
            labels.push(label);
            if labels.len() == 6 {
                break;
            }
        }
    }
    if labels.is_empty() {
        return Some("unrecognized diagnostic".into());
    }
    labels.reverse();
    Some(labels.join(", "))
}

fn classify(bytes: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(bytes);
    if let Some(fatal) = glib_fatal(&text, Some("other fatal error")) {
        return Some(fatal);
    }
    let fatal = text.lines().find(|line| {
        line.contains("FATAL:") || line.contains("Check failed:") || line.contains("Fatal error")
    })?;
    if let Some((file, line)) = location(fatal) {
        return Some(format!("{file}:{line}{}", reason(fatal)));
    }
    for (marker, category) in [
        ("No usable sandbox", "no usable sandbox"),
        ("namespace", "namespace setup"),
        ("sandbox_host_linux.cc", "sandbox channel"),
        ("zygote", "zygote startup"),
        ("sandbox", "sandbox check"),
        ("pthread_create", "thread creation"),
        ("platform_thread", "thread startup"),
        ("pipe", "pipe setup"),
        ("wayland", "Wayland connection"),
        ("ozone", "display setup"),
    ] {
        if fatal.contains(marker) {
            return Some(category.into());
        }
    }
    Some("other fatal error".into())
}

// Only sandbox and zygote sources from the signed image. Never copy text
// from the diagnostic, even when the app claims a familiar source path.
fn location(fatal: &str) -> Option<(&'static str, u16)> {
    let (_, message) = fatal.split_once("FATAL:")?;
    let (source, _) = message.split_once(']')?;
    let (file, line) = source.rsplit_once(':')?;
    let basename = file.rsplit('/').next()?;
    let name = [
        "zygote_host_impl_linux.cc",
        "zygote_communication_linux.cc",
        "zygote_linux.cc",
        "zygote_main_linux.cc",
        "sandbox_host_linux.cc",
        "sandbox_bpf.cc",
        "trap.cc",
        "credentials.cc",
        "init_process_reaper.cc",
        "libc_interceptor.cc",
        "namespace_sandbox.cc",
        "proc_util.cc",
        "thread_helpers.cc",
        "yama.cc",
        "setuid_sandbox_client.cc",
        "setuid_sandbox_host.cc",
        "broker_channel.cc",
        "broker_host.cc",
        "sandbox_debug_handling_linux.cc",
        "sandbox_linux.cc",
    ]
    .into_iter()
    .find(|name| *name == basename)?;
    Some((name, line.parse().ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn graphical_startup_keeps_only_fixed_labels_before_an_abort() -> io::Result<()> {
        assert_eq!(Startup::new()?.display_diagnostic()?, None);
        assert_eq!(
            display(b"FATAL:credentials.cc:71] private\xff").as_deref(),
            Some("unrecognized diagnostic")
        );
        let mut sample = Startup::new()?;
        sample.writer.write_all(
            b"Gtk-WARNING **: cannot open display: private\n\
            Gtk-WARNING **: cannot open display: other\n\
            Gdk-Message: Error 1 (Operation not permitted) dispatching to Wayland display.\n\
            GLib-GObject-CRITICAL **: private: assertion 'secret' failed\n\
            private: /private/path:123: Assertion 'private' failed.",
        )?;
        assert_eq!(
            sample.display_diagnostic()?.as_deref(),
            Some("GTK display connection, GDK dispatch (EPERM), GObject assertion, assertion")
        );
        assert_eq!(
            display(b"GLib-ERROR **: Creating pipes for GWakeup: Permission denied").as_deref(),
            Some("GLib wakeup pipe creation (EACCES)")
        );
        assert_eq!(
            display(
                b"warning\nPango\nCairo\nGDK-ERROR\nXKB\nFontconfig\nGLib-ERROR: assertion failed"
            )
            .as_deref(),
            Some("Pango, Cairo, GDK error, XKB, Fontconfig, GLib assertion")
        );
        Ok(())
    }

    #[test]
    fn display_errors_distinguish_the_operation_without_display_names_or_ids() {
        for (line, expected) in [
            (
                "Gdk-Message: Error 22 (Invalid argument) flushing display: private",
                "GDK display flush (EINVAL)",
            ),
            (
                "Gdk-Message: Error 22 (Invalid argument) reading events from display: private",
                "GDK event read (EINVAL)",
            ),
            (
                "Gdk-WARNING **: shm_open /private: Permission denied",
                "GDK shared memory open (EACCES)",
            ),
            ("wl_shm_pool@77: error 1: private", "Wayland buffer pool"),
            (
                "wl_display@1: error marshalling arguments for private",
                "Wayland protocol arguments",
            ),
            (
                "Gdk-Message: wl_display_dispatch: Invalid argument",
                "GDK dispatch (EINVAL)",
            ),
        ] {
            assert_eq!(display(line.as_bytes()).as_deref(), Some(expected));
        }
    }

    #[test]
    fn only_fixed_categories_leave_the_private_pipe() -> io::Result<()> {
        assert_eq!(Startup::new()?.diagnostic()?, None);
        for (bytes, expected) in [
            ("ERROR: private text", None),
            (
                "GLib-ERROR **: creating thread 'private': Error creating thread: Operation not permitted",
                Some("GLib thread creation (EPERM)"),
            ),
            (
                "GLib-ERROR **: Creating pipes for GWakeup: Permission denied",
                Some("GLib wakeup pipe creation (EACCES)"),
            ),
            (
                "GLib-ERROR **: file private: line 9 (private): error 'Operation not permitted' during 'pthread_create'",
                Some("GLib pthread_create (EPERM)"),
            ),
            ("GLib-GIO-ERROR **: private", Some("GLib other fatal error")),
            ("Check failed: pipe() private text", Some("pipe setup")),
            (
                "FATAL:private source] private text",
                Some("other fatal error"),
            ),
            (
                "FATAL:sandbox_host_linux.cc:41] private text",
                Some("sandbox_host_linux.cc:41"),
            ),
            (
                "[1:FATAL:private/path/credentials.cc:71] secret: Operation not permitted (1)",
                Some("credentials.cc:71 (EPERM)"),
            ),
            (
                "FATAL:secret-credentials.cc:71] private text",
                Some("other fatal error"),
            ),
            (
                "FATAL:credentials.cc:65536] private text",
                Some("other fatal error"),
            ),
            (
                "FATAL:credentials.cc:71 private text] private text",
                Some("other fatal error"),
            ),
            (
                "FATAL:zygote.cc:1] No usable sandbox!",
                Some("no usable sandbox"),
            ),
        ] {
            let mut sample = Startup::new()?;
            sample.writer.write_all(bytes.as_bytes())?;
            assert_eq!(sample.diagnostic()?.as_deref(), expected);
        }
        Ok(())
    }
}
