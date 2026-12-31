//! Names for the ones who bring packages in: people, and agents that write their name into a commit or work in a folder of their own.

use super::asked::clean;
use std::path::Path;

/// What agents write below a commit, and the name that people know. A person can be called Claude, so a first name isn't enough.
const HELPERS: [(&str, &str); 8] = [
    ("@anthropic.com", "Claude Code"),
    ("@openai.com", "Codex"),
    ("copilot", "Copilot"),
    ("@cursor.com", "Cursor"),
    ("gemini-code-assist", "Gemini"),
    ("(aider)", "Aider"),
    ("dependabot", "Dependabot"),
    ("renovate[bot]", "Renovate"),
];

/// Folders in which agents keep the worktrees that they make.
const FOLDERS: [(&str, &str); 3] = [
    (".claude", "Claude Code"),
    (".codex", "Codex"),
    (".cursor", "Cursor"),
];

/// Whoever helped with a commit has probably changed the lock file, and `Co-authored-by` says who that was.
pub(crate) fn of_commit<'a>(author: &'a str, helpers: impl Iterator<Item = &'a str>) -> String {
    let agent = |words: &str| {
        let words = words.to_ascii_lowercase();
        HELPERS
            .iter()
            .find(|(word, _)| words.contains(word))
            .map(|(_, name)| *name)
    };
    let agent = helpers.chain([author]).find_map(agent);
    agent.map_or_else(|| clean(author), str::to_owned)
}

pub(crate) fn of_folder(folder: &Path) -> Option<&'static str> {
    folder.components().find_map(|part| {
        let part = part.as_os_str();
        FOLDERS
            .iter()
            .find(|(name, _)| part == *name)
            .map(|(_, name)| *name)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agents_are_named_as_people_know_them() {
        let claude = "Claude Opus <noreply@anthropic.com>";
        assert_eq!(of_commit("Sam", [claude].into_iter()), "Claude Code");
        assert_eq!(
            of_commit("Sam", ["", "Kim <kim@example.org>"].into_iter()),
            "Sam"
        );
        assert_eq!(of_commit("dependabot[bot]", [].into_iter()), "Dependabot");
        let person = "Claude Dupont <claude@example.org>";
        assert_eq!(
            of_commit("Claude Dupont", [person].into_iter()),
            "Claude Dupont"
        );
        let folder = |path: &str| of_folder(Path::new(path));
        assert_eq!(
            folder("/home/sam/shop/.claude/worktrees/fix"),
            Some("Claude Code")
        );
        assert_eq!(folder("/home/sam/claude"), None);
    }
}
