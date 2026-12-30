//! What the name of a file says about its content.

/// Where something was found.
#[derive(Debug, Clone, Default)]
pub struct Place {
    /// Keys in tests and examples are nearly always made up for them.
    pub test: bool,
    /// Text for people. Its keys show how something is done.
    pub docs: bool,
    /// Values stand without quotes, as in `password=...`.
    pub bare: bool,
    /// `.env` and others that exist for nothing but such values. So one that a person has chosen counts, too.
    pub env: bool,
    /// Written by a program, with a checksum in each line.
    pub lock: bool,
    /// The name of the file, in lower case.
    pub name: String,
    /// In a file of Rust, where its tests begin.
    pub tests_from: Option<usize>,
}

const TESTS: &[&str] = &[
    "test",
    "tests",
    "testing",
    "testdata",
    "testfiles",
    "testutil",
    "testutils",
    "fixture",
    "fixtures",
    "spec",
    "specs",
    "mock",
    "mocks",
    "example",
    "examples",
    "sample",
    "samples",
    "demo",
    "demos",
    "bench",
    "benches",
    "e2e",
    "snapshots",
    "cassettes",
    "recordings",
    "template",
    "templates",
    "dist",
    "tmpl",
    "tpl",
    "fake",
    "fakes",
    "stub",
    "stubs",
    "fuzz",
];

const DOCS: &[&str] = &[
    "md", "mdx", "markdown", "rst", "adoc", "txt", "html", "htm", "ipynb", "1", "5", "7", "8",
    "po", "tex", "svg",
];

const BARE: &[&str] = &[
    "ini",
    "cfg",
    "conf",
    "config",
    "cnf",
    "properties",
    "yaml",
    "yml",
    "toml",
    "sh",
    "bash",
    "zsh",
    "fish",
    "service",
    "tfvars",
    "env",
    "envrc",
    "npmrc",
    "pypirc",
    "netrc",
    "credentials",
    "keys",
    "secrets",
    "profile",
    "bashrc",
    "zshrc",
];

const LOCKS: &[&str] = &[
    "cargo.lock",
    "package-lock.json",
    "npm-shrinkwrap.json",
    "yarn.lock",
    "pnpm-lock.yaml",
    "flake.lock",
    "poetry.lock",
    "uv.lock",
    "go.sum",
    "composer.lock",
    "gemfile.lock",
    "packages.lock.json",
    "deno.lock",
    "bun.lock",
    ".cargo-checksum.json",
    ".cargo_vcs_info.json",
];

impl Place {
    pub fn of(path: &str, bytes: &[u8]) -> Place {
        let path = path.to_lowercase();
        let mut parts = path.rsplit('/');
        let name = parts.next().unwrap_or_default().to_string();
        let folder = parts.next().unwrap_or_default().to_string();
        let words = |text: &str| -> bool {
            text.split(['.', '_', '-'])
                .any(|word| TESTS.contains(&word))
        };
        let test = path.split('/').any(words);
        let end = name.rsplit('.').next().unwrap_or_default();
        let env = name.split('.').any(|part| matches!(part, "env" | "envrc"))
            || is_for_keys(&name, &folder);
        let is_shell = name.starts_with('.') && !name[1..].contains('.');
        Place {
            test,
            docs: DOCS.contains(&end)
                || path
                    .split('/')
                    .any(|part| matches!(part, "doc" | "docs" | "man")),
            bare: env || is_shell || BARE.contains(&end) || !name.contains('.'),
            env,
            lock: LOCKS.contains(&name.as_str()) || end == "map" || name.contains(".min."),
            tests_from: if end == "rs" { tests_from(bytes) } else { None },
            name,
        }
    }

    /// Whether what stands at this place is in a test or explains something.
    pub fn is_test_at(&self, at: usize) -> bool {
        self.test || self.docs || self.tests_from.is_some_and(|from| from <= at)
    }
}

/// The files in which programs keep what they sign in with.
fn is_for_keys(name: &str, folder: &str) -> bool {
    matches!(
        name,
        ".npmrc"
            | ".netrc"
            | "_netrc"
            | ".pypirc"
            | ".pgpass"
            | ".my.cnf"
            | ".git-credentials"
            | ".s3cfg"
    ) || matches!(
        name,
        "credentials"
            | "credentials.toml"
            | "secrets"
            | "secrets.toml"
            | "secrets.yaml"
            | "secrets.yml"
            | "secrets.json"
    ) || (folder, name) == ("gh", "hosts.yml")
}

/// `#[cfg(test)]` before a module. It is the last thing in a file, usually.
fn tests_from(bytes: &[u8]) -> Option<usize> {
    const MARK: &[u8] = b"#[cfg(test)]";
    let mut from = 0;
    while let Some(at) = bytes[from..]
        .iter()
        .position(|b| *b == b'#')
        .map(|at| at + from)
    {
        from = at + 1;
        if bytes[at..].starts_with(MARK) {
            let rest = &bytes[at + MARK.len()..];
            let line = rest.trim_ascii_start();
            // `mod tests;` is another file.
            let head = line
                .split(|b| *b == b'\n')
                .next()
                .unwrap_or_default()
                .trim_ascii_end();
            let is_module = head
                .split(|b| *b == b' ')
                .take(2)
                .any(|word| word == b"mod");
            if is_module && head.ends_with(b"{") {
                return Some(at);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_say_where_something_is() {
        for test in [
            "tests/a.rs",
            "src/user_test.go",
            "web/login.spec.ts",
            ".env.example",
            "examples/run.sh",
            "a/testdata/key.pem",
        ] {
            assert!(Place::of(test, b"").test, "{test}");
        }
        for real in [
            "src/contest.rs",
            "latest/config.yml",
            ".env",
            ".env.local",
            "src/greatest_hits.rs",
        ] {
            assert!(!Place::of(real, b"").test, "{real}");
        }
        assert!(Place::of(".env.production", b"").env);
        assert!(Place::of("deploy/shop.env", b"").env);
        assert!(!Place::of("src/environment.rs", b"").env);
        assert!(!Place::of("src/main.rs", b"").bare);
    }

    #[test]
    fn a_module_with_tests_begins_somewhere() {
        let file = b"fn a() {}\n#[cfg(test)]\nuse x;\n#[cfg(test)]\nmod tests {\n}";
        assert_eq!(Place::of("src/a.rs", file).tests_from, Some(30));
        assert_eq!(
            Place::of("src/a.rs", b"#[cfg(test)]\nmod tests;").tests_from,
            None
        );
    }
}
