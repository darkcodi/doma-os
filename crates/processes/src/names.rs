//! What a process is called.

use std::path::Path;

/// The kernel cuts names after this many letters.
const CUT: usize = 15;
/// They run something that has a name of its own.
const RUN_OTHERS: [&str; 7] = ["bash", "sh", "dash", "zsh", "fish", "perl", "ruby"];

/// `short` is the name that the kernel has for it. A process can change that, as Firefox does for each of its processes, so it
/// comes first. Where it was cut, the rest is in the file or in the words.
pub fn name(short: &str, program: &Path, words: &[String]) -> String {
    let last = |path: &str| path.rsplit('/').next().unwrap_or(path).to_owned();
    let file = program.file_name().unwrap_or_default().to_string_lossy();
    // The kernel adds this once the file is replaced, for example by an update.
    let file = file.trim_end_matches(" (deleted)").to_owned();
    // `perl tidy.pl` is `tidy.pl` for those who started it, and so is a script that is run by its own name.
    let runs_others = RUN_OTHERS.iter().any(|shell| {
        file.strip_prefix(shell)
            .is_some_and(|rest| rest.chars().all(|c| c.is_ascii_digit() || c == '.'))
    });
    let script = words
        .get(1)
        .filter(|word| runs_others && !word.starts_with('-'));
    if let Some(script) = script {
        return last(script);
    }
    let whole = [
        file,
        words.first().map(|word| last(word)).unwrap_or_default(),
    ];
    let whole = whole
        .into_iter()
        .find(|name| short.len() >= CUT && name.len() > short.len() && name.starts_with(short));
    plain(whole.as_deref().unwrap_or(short)).to_owned()
}

/// On NixOS, a program that needs a few settings first is called `.gimp-wrapped`, and `gimp` is what sets them.
fn plain(name: &str) -> &str {
    let inner = name.strip_prefix('.').and_then(|rest| {
        let (inner, end) = rest.rsplit_once('-')?;
        (!end.is_empty() && "wrapped_".starts_with(end.trim_end_matches('_'))).then_some(inner)
    });
    inner.filter(|inner| !inner.is_empty()).unwrap_or(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_process_is_called_what_people_call_it() {
        let named = |short: &str, program: &str, words: &[&str]| {
            let words: Vec<String> = words.iter().map(|word| word.to_string()).collect();
            name(short, Path::new(program), &words)
        };
        assert_eq!(
            named("firefox", "/nix/store/x/firefox", &["firefox"]),
            "firefox"
        );
        // Firefox names each of its processes itself.
        assert_eq!(
            named(
                "Web Content",
                "/nix/store/x/firefox",
                &["firefox", "-contentproc"]
            ),
            "Web Content"
        );
        assert_eq!(
            named(
                "doma-session-ma",
                "/nix/store/x/bin/doma-session-manager",
                &[]
            ),
            "doma-session-manager"
        );
        assert_eq!(
            named(
                "NetworkManager-",
                "",
                &["/usr/bin/NetworkManager-dispatcher"]
            ),
            "NetworkManager-dispatcher"
        );
        assert_eq!(
            named(".gimp-3.0-wrapp", "/nix/store/x/bin/.gimp-3.0-wrapped", &[]),
            "gimp-3.0"
        );
        assert_eq!(named(".blueman-wrappe", "", &[]), "blueman");
        assert_eq!(
            named(
                "perl5.42",
                "/usr/bin/perl5.42",
                &["perl", "/home/ada/tidy.pl"]
            ),
            "tidy.pl"
        );
        assert_eq!(named("bash", "/bin/bash", &["-bash"]), "bash");
        assert_eq!(named("bash", "/bin/bash", &["bash", "-c", "ls"]), "bash");
        assert_eq!(named("", "", &[]), "");
        assert_eq!(named(".-", "", &[]), ".-");
    }
}
