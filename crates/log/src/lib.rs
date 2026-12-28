//! What Doma's programs say about themselves, in one form for all of them.
//!
//! In the system's journal, each line has a level in front, as `<3>` for an error. The journal takes it off and keeps it, and
//! Event Viewer shows an error of Doma as an error. Without it, every line would count as information. Anywhere else, such as in
//! a terminal or in the file of a virtual screen, the level is a word, and the time is there too.
//!
//! `DOMA_LOG` chooses what is written, such as `debug` or `warn,doma_toolkit=trace`.

use std::fmt;
use std::io::{IsTerminal, stderr};
use std::os::fd::AsFd;
use std::os::unix::net::UnixStream;
use tracing::{Event, Level, Subscriber};
use tracing_subscriber::Layer;
use tracing_subscriber::filter::Targets;
use tracing_subscriber::fmt::format::Writer;
use tracing_subscriber::fmt::{FmtContext, FormatEvent, FormatFields, layer};
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::registry::LookupSpan;
use tracing_subscriber::util::SubscriberInitExt;

/// Where systemd takes lines of text.
const JOURNAL: &str = "/run/systemd/journal/stdout";

/// What Doma's apps write: from the crates they are made with, only what is wrong.
pub const APPS: &str = "warn,doma=info";

const KEYS: &str = "smithay::input::keyboard";

/// From now on, `tracing` writes to standard error, and so does a panic. `usual` counts if `DOMA_LOG` says nothing, or
/// nothing that can be read. A second call changes nothing.
pub fn start(usual: &str) {
    let asked = std::env::var("DOMA_LOG").ok();
    let asked = asked.and_then(|asked| asked.parse::<Targets>().ok());
    let wanted = without_keys(asked.unwrap_or_else(|| usual.parse().unwrap_or_default()));
    // If the log can't be written, on a full disk for example, the program goes on without it.
    let quietly = || layer().with_writer(stderr).log_internal_errors(false);
    let all = tracing_subscriber::registry();
    if in_journal() {
        let lines = quietly().with_ansi(false).event_format(Leveled);
        if all.with(lines.with_filter(wanted)).try_init().is_ok() {
            std::panic::set_hook(Box::new(|panic| {
                let trace = std::backtrace::Backtrace::capture();
                let trace = match trace.status() {
                    std::backtrace::BacktraceStatus::Captured => format!("\n{trace}"),
                    _ => String::new(),
                };
                eprint!("{}", leveled(2, &format!("{panic}{trace}")));
            }));
        }
    } else {
        let lines = quietly().with_ansi(stderr().is_terminal());
        let _ = all.with(lines.with_filter(wanted)).try_init();
    }
}

/// The compositor's library writes each key down if it is asked for everything, and somebody types a password with them.
fn without_keys(wanted: Targets) -> Targets {
    match wanted.would_enable(KEYS, &Level::TRACE) {
        true => wanted.with_target(KEYS, Level::DEBUG),
        false => wanted,
    }
}

/// Whether standard error leads into the journal, by a service of systemd or by the session manager.
fn in_journal() -> bool {
    let Ok(copy) = stderr().as_fd().try_clone_to_owned() else {
        return false;
    };
    let other = UnixStream::from(copy).peer_addr();
    other.is_ok_and(|other| other.as_pathname().is_some_and(|path| path == JOURNAL))
}

/// Only the words, because the journal has the time and the name of the program already.
struct Leveled;

impl<S, N> FormatEvent<S, N> for Leveled
where
    S: Subscriber + for<'a> LookupSpan<'a>,
    N: for<'a> FormatFields<'a> + 'static,
{
    fn format_event(
        &self,
        cx: &FmtContext<'_, S, N>,
        mut out: Writer<'_>,
        event: &Event<'_>,
    ) -> fmt::Result {
        let mut words = String::new();
        let about = event.metadata();
        // What Doma's own crates say is clear without it.
        if !about.target().starts_with("doma") {
            words = format!("{}: ", about.target());
        }
        cx.format_fields(Writer::new(&mut words), event)?;
        out.write_str(&leveled(level(*about.level()), &words))
    }
}

/// As in syslog.
fn level(level: Level) -> u8 {
    match level {
        Level::ERROR => 3,
        Level::WARN => 4,
        Level::INFO => 6,
        _ => 7,
    }
}

/// Every line needs its own, because the journal takes each one by itself.
fn leveled(level: u8, words: &str) -> String {
    words
        .lines()
        .map(|line| format!("<{level}>{line}\n"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::sync::{Arc, Mutex};

    #[derive(Clone, Default)]
    struct Paper(Arc<Mutex<Vec<u8>>>);

    impl Write for Paper {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().write(bytes)
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn every_line_has_its_level_in_front() {
        let paper = Paper::default();
        let writer = paper.clone();
        let lines = layer().with_writer(move || writer.clone()).with_ansi(false);
        let wanted: Targets = APPS.parse().unwrap();
        let log = lines.event_format(Leveled).with_filter(wanted);
        tracing::subscriber::with_default(tracing_subscriber::registry().with(log), || {
            tracing::error!("two\nlines");
            tracing::warn!(target: "zbus::connection", why = "gone", "it ended");
            tracing::info!("ready");
            tracing::info!(target: "zbus::connection", "nobody needs this");
            tracing::debug!("nor this");
        });
        let written = String::from_utf8(paper.0.lock().unwrap().clone()).unwrap();
        assert_eq!(
            written,
            "<3>two\n<3>lines\n<4>zbus::connection: it ended why=\"gone\"\n<6>ready\n"
        );
    }

    #[test]
    fn no_key_gets_into_a_log() {
        let shows = |asked: &str, target: &str, level: Level| {
            let wanted = without_keys(asked.parse().unwrap());
            wanted.would_enable(target, &level)
        };
        for asked in [
            "trace",
            "warn,smithay=trace",
            "smithay::input::keyboard=trace",
        ] {
            assert!(!shows(asked, KEYS, Level::TRACE), "{asked}");
            assert!(shows(asked, KEYS, Level::DEBUG), "{asked}");
        }
        assert!(shows("trace", "smithay::input::pointer", Level::TRACE));
        assert!(!shows(APPS, KEYS, Level::DEBUG));
    }

    #[test]
    fn a_test_doesnt_write_to_the_journal() {
        assert!(!in_journal());
    }
}
