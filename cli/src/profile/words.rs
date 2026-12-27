//! Answers in sentences, for `doma` without `--json`.

use doma_bus::types::{
    Applied, Incoming, Opened, Pending, PendingState, ShareReview, SharedFile, Status, Unchecked,
    Version, Visit, Warning,
};
use doma_profile::{Activation, Difference};
use serde_json::Value;
use std::fmt::Write;

/// A heading with indented lines below it. Nothing at all without lines.
fn section(out: &mut String, title: &str, lines: impl IntoIterator<Item = String>) {
    let mut lines = lines.into_iter().peekable();
    if lines.peek().is_some() {
        let _ = writeln!(out, "{title}:");
        for line in lines {
            let _ = writeln!(out, "  {line}");
        }
    }
}

fn said(difference: &Difference) -> String {
    if difference.computers.is_empty() {
        return difference.text.clone();
    }
    format!("{} ({})", difference.text, difference.computers.join(", "))
}

fn all_said(differences: &[Difference]) -> Vec<String> {
    differences.iter().map(said).collect()
}

/// `versions-days = 7` and so on, one line for each value. Plain text for a single one.
pub fn value(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::String(text) => text.clone(),
        Value::Array(items) if items.iter().all(|i| !i.is_object()) => {
            items.iter().map(|item| self::value(item) + "\n").collect()
        }
        Value::Array(_) | Value::Object(_) => {
            serde_json::to_string_pretty(value).unwrap_or_default()
        }
        other => other.to_string(),
    }
}

pub fn applied(applied: &Applied) -> String {
    if !applied.changed {
        return "Nothing had to change.".into();
    }
    let when = match applied.activation {
        Activation::Immediate | Activation::Live => "",
        Activation::Rebuild => " It isn't active yet: run \"doma profile build\".",
        Activation::Reboot => {
            " It isn't active yet: run \"doma profile build\", and restart afterwards."
        }
    };
    format!("Changed {}.{when}", applied.files.join(", "))
}

pub fn warnings(out: &mut String, warnings: &[Warning]) {
    for warning in warnings {
        let _ = write!(out, "\n{}", warning.text);
    }
}

pub fn status(status: &Status) -> String {
    let mut out = String::new();
    if let Some(notice) = &status.notice {
        let _ = writeln!(out, "{notice}");
    }
    if let Some(version) = &status.visiting {
        let _ = writeln!(
            out,
            "You are looking at an earlier version: {} ({}). Return with \"doma profile end-visit\", or keep it with \"doma profile keep-version\".",
            version.message,
            short(&version.id)
        );
    }
    let from = |from: &doma_bus::types::IncomingFrom| match from.versions {
        1 => format!("1 version from {}", from.computer),
        n => format!("{n} versions from {}", from.computer),
    };
    section(
        &mut out,
        "New on your other computers",
        status.incoming.iter().map(from),
    );
    section(
        &mut out,
        "Not active yet",
        status.pending.iter().map(pending),
    );
    let uncommitted = |change: &doma_bus::types::Uncommitted| {
        format!("{}  {}", change.id, said(&change.difference))
    };
    section(
        &mut out,
        "Not committed",
        status.uncommitted.iter().map(uncommitted),
    );
    section(&mut out, "Not pushed", status.unpushed.iter().cloned());
    if out.is_empty() {
        out = "Everything is active, committed and pushed.".into();
    }
    out
}

/// `Blender installed: downloading`
pub fn pending(pending: &Pending) -> String {
    let of_the_set = pending.app_of_the_set().is_some();
    let state = match (pending.state, &pending.snapshot) {
        (PendingState::Waiting, Some(id)) if pending.comes_with_activate() => {
            format!(
                "waiting, activate it with \"doma profile activate {}\"",
                short(id)
            )
        }
        (PendingState::Waiting, _) if of_the_set => {
            "waiting, go on with \"doma profile build\"".into()
        }
        (PendingState::Building, _) if of_the_set => {
            match pending.difference.text.ends_with(" removed") {
                true => "being removed".into(),
                false => "downloading".into(),
            }
        }
        (PendingState::Waiting, _) => "not built yet".into(),
        (PendingState::Building, _) => "being built".into(),
        (PendingState::Built, Some(id)) => {
            format!(
                "built, activate it with \"doma profile activate {}\"",
                short(id)
            )
        }
        (PendingState::Built, None) => "built".into(),
        (PendingState::Failed, _) => match &pending.error {
            Some(error) => format!("failed: {error}"),
            None => "failed".into(),
        },
        (PendingState::NeedsRestart, _) => "needs a restart".into(),
        (PendingState::NeedsSignIn, _) => "needs a new sign-in".into(),
    };
    format!("{}: {state}", said(&pending.difference))
}

/// What `activate` says if nothing waits for it. Apps that are only links in the set of apps are there by themselves.
pub fn nothing_to_activate(status: &Status) -> String {
    let coming = status.pending.iter();
    let coming = coming.filter(|pending| pending.app_of_the_set().is_some());
    let mut out = String::new();
    section(
        &mut out,
        "Nothing has to be activated. Not active yet",
        coming.map(self::pending),
    );
    if out.is_empty() {
        out = "Everything in your profile is active already.".into();
    }
    out
}

/// Enough of an ID to name it again: 8 digits or more are. The name of an opened profile has two parts.
fn short(id: &str) -> String {
    let (start, digits) = match id.strip_prefix("sha256-") {
        Some(digits) => ("sha256-", digits),
        None => ("", id),
    };
    let parts: Vec<&str> = digits
        .split('+')
        .map(|part| part.get(..12).unwrap_or(part))
        .collect();
    format!("{start}{}", parts.join("+"))
}

pub fn versions(versions: &[Version]) -> String {
    let mut out = String::new();
    for version in versions {
        let mark = if version.current { "*" } else { " " };
        let local = if version.local { ", only here" } else { "" };
        let _ = writeln!(
            out,
            "{mark} {}  {}  {}  ({}{local})",
            short(&version.id),
            version.time,
            version.message,
            version.computer
        );
    }
    if out.is_empty() {
        out = "There is no version yet. Make one with \"doma profile commit\".".into();
    }
    out
}

pub fn visit(visit: &Visit) -> String {
    let mut out = format!("{} from {}\n", visit.version.message, visit.version.time);
    section(
        &mut out,
        "Going there changes",
        all_said(&visit.differences),
    );
    section(
        &mut out,
        "These apps become older, and may not open their data",
        visit.older_apps.iter().cloned(),
    );
    if visit.differences.is_empty() {
        out += "Going there changes nothing on this computer.";
    }
    out
}

pub fn incoming(incoming: &Incoming) -> String {
    if incoming.versions.is_empty() {
        return "There is nothing new. \"doma profile look\" asks your repository.".into();
    }
    let mut out = String::new();
    let version = |v: &Version| format!("{}  {} ({})", short(&v.id), v.message, v.computer);
    section(
        &mut out,
        "New versions",
        incoming.versions.iter().map(version),
    );
    section(
        &mut out,
        "They change here",
        all_said(&incoming.differences),
    );
    let question = |q: &doma_bus::types::Question| {
        format!(
            "{}  {}: {} here, {} from {}",
            q.id, q.about, q.here, q.there, q.from
        )
    };
    section(
        &mut out,
        "Both sides changed the same",
        incoming.questions.iter().map(question),
    );
    out
}

/// `1.4 MB`, counted as Git hosts do.
pub fn size(bytes: u64) -> String {
    let units = ["kB", "MB", "GB", "TB"];
    if bytes < 1000 {
        return format!("{bytes} bytes");
    }
    let mut size = bytes as f64 / 1000.0;
    let mut unit = 0;
    while size >= 999.5 && unit + 1 < units.len() {
        size /= 1000.0;
        unit += 1;
    }
    let digits = usize::from(size < 9.95);
    format!("{size:.digits$} {}", units[unit])
}

fn file(file: &SharedFile) -> String {
    format!("{} ({})", file.path, size(file.size))
}

pub fn opened(opened: &Opened) -> String {
    let mut out = format!("{} from {}\n", opened.name, opened.source);
    if let Some(revision) = &opened.revision {
        let _ = writeln!(out, "Pinned to {revision}");
    }
    let build = match (opened.official_build, opened.unchecked) {
        (true, _) => "",
        (false, None) => ", which isn't an official release",
        (false, Some(Unchecked::NotYet)) => {
            ". Doma hasn't checked yet whether this is an official release"
        }
        (false, Some(Unchecked::CouldNot)) => {
            ". Doma couldn't check whether this is an official release"
        }
    };
    let _ = writeln!(out, "Made with Doma {}{build}", opened.build);
    if opened.snapshot.is_empty() {
        section(
            &mut out,
            "Choose one of its computers with --computer",
            opened.computers.iter().cloned(),
        );
        return out;
    }
    section(
        &mut out,
        "Different from this computer",
        all_said(&opened.differences),
    );
    section(
        &mut out,
        "Files that come along",
        opened.files.iter().map(file),
    );
    section(&mut out, "Missing", opened.missing.iter().cloned());
    let id = short(&opened.snapshot);
    let _ = writeln!(
        out,
        "Try it with \"doma profile try {id}\", or use it with \"doma profile use {id}\"."
    );
    out
}

pub fn review(review: &ShareReview) -> String {
    let mut out = String::new();
    section(&mut out, "Your setup", review.setup.iter().cloned());
    section(&mut out, "Files", review.files.iter().map(file));
    section(&mut out, "Just this once", review.extra.iter().map(file));
    section(
        &mut out,
        "Look at these first",
        review.warnings.iter().map(|w| w.text.clone()),
    );
    section(
        &mut out,
        "In the profile, but gone",
        review.gone.iter().cloned(),
    );
    section(
        &mut out,
        "Needed, but can't go along",
        review.missing.iter().cloned(),
    );
    if let Some(image) = &review.image {
        let _ = writeln!(
            out,
            "The image has about {} and starts on {}. {} have to be downloaded first.",
            size(image.size),
            image.platform,
            size(image.download)
        );
    }
    out += "Nothing has been shared. Run the same command with --yes to share exactly this.";
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_app_of_the_set_is_never_built() {
        let status = |key: &str, text: &str, state| {
            let difference = Difference {
                key: format!("software.apps.{key}"),
                text: text.into(),
                activation: doma_profile::activation_of(&format!("software.apps.{key}")).unwrap(),
                sensitive: false,
                computers: Vec::new(),
            };
            Status {
                pending: vec![Pending {
                    difference,
                    state,
                    snapshot: None,
                    error: None,
                    log: None,
                }],
                ..Status::default()
            }
        };
        use PendingState::{Building, Waiting};
        for (key, text, state, said) in [
            ("blender", "Blender installed", Building, "downloading"),
            ("krita", "Krita removed", Building, "being removed"),
            (
                "blender",
                "Blender installed",
                Waiting,
                "waiting, go on with \"doma profile build\"",
            ),
            ("steam", "Steam installed", Building, "being built"),
            ("steam", "Steam installed", Waiting, "not built yet"),
        ] {
            let status = status(key, text, state);
            let line = format!("Not active yet:\n  {text}: {said}\n");
            assert_eq!(self::status(&status), line);
            let nothing = match key {
                "steam" => "Everything in your profile is active already.".into(),
                _ => format!("Nothing has to be activated. {line}"),
            };
            assert_eq!(nothing_to_activate(&status), nothing);
        }

        // One that only the next system has. Another build wouldn't help.
        let mut status = status("krita", "Krita installed", Waiting);
        status.pending[0].snapshot = Some("sha256-0123456789abcdef".into());
        assert_eq!(
            pending(&status.pending[0]),
            format!(
                "Krita installed: waiting, activate it with \"doma profile activate {}\"",
                short("sha256-0123456789abcdef")
            )
        );
    }

    #[test]
    fn sizes_are_short() {
        for (bytes, text) in [
            (0, "0 bytes"),
            (999, "999 bytes"),
            (1_400, "1.4 kB"),
            (11_000_000, "11 MB"),
            (999_999, "1.0 MB"),
            (2_500_000_000, "2.5 GB"),
        ] {
            assert_eq!(size(bytes), text);
        }
    }

    #[test]
    fn ids_are_cut_to_what_still_names_them() {
        let id = format!("sha256-{}", "0123456789abcdef".repeat(4));
        assert_eq!(short(&id), "sha256-0123456789ab");
        assert_eq!(short("0123456789abcdef0123"), "0123456789ab");
        let opened = format!("{id}+{}", "fedcba9876543210".repeat(4));
        assert_eq!(short(&opened), "sha256-0123456789ab+fedcba987654");
        assert_eq!(short(""), "");
    }
}
