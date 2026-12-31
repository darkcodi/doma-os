//! The owner's rule of 26 December 2026 (docs/DECISIONS.md): only Rust and only compiled programs. No JavaScript, no TypeScript
//! and no Python, also not in tests and generators, and not as text in another file. Nix files and small shell scripts may stay.
//!
//! It looks at every file that Git has or would take. The tests in Nix get only a part of the repository, and no Git.

use std::path::Path;
use std::process::Command;
use std::{fs, iter};

/// The only JavaScript that stays: one rule, because polkit reads its rules in no other language. The file says why the rule has
/// to be there.
const POLKIT: &str = "nix/modules/session.nix";

/// The other one: the add-on of Doma Keys, because Firefox takes add-ons in nothing else, and the pages that it is tried on, with the
/// script that lets Doma look into them. The owner allows it in these two folders and not beside them. Python and all the rest stay out
/// of them, too.
const WITH_JAVASCRIPT: [&str; 2] = [
    "services/keys-firefox/addon/",
    "services/keys-firefox/examples/",
];

/// The third one, since 31 December 2026: the file with which Firefox loads that add-on at each start. **Only this one,** and no other in its
/// folder.
const LOADER: &str = "services/keys-firefox/loader/loader.js";

/// These examples.
const HERE: &str = "crates/fakes/tests/only_rust.rs";

const ENDINGS: [&str; 10] = [
    "js", "mjs", "cjs", "jsx", "ts", "mts", "tsx", "py", "pyw", "ipynb",
];

#[test]
fn there_is_only_rust() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut names = files(&root);
    names.retain(|name| name != HERE);
    assert!(names.iter().any(|name| name == "Cargo.toml"), "{names:?}");
    let mut found = Vec::new();
    for name in &names {
        // One that has just been deleted, or a link to nowhere.
        let Ok(bytes) = fs::read(root.join(name)) else {
            continue;
        };
        let text = String::from_utf8(bytes).unwrap_or_default();
        let problems = problems(name, &text);
        found.extend(problems.map(|(line, what)| format!("{name}:{line}: {what}")));
    }
    assert!(
        found.is_empty(),
        "only Rust, says the owner (docs/DECISIONS.md):\n{}",
        found.join("\n")
    );
}

fn files(root: &Path) -> Vec<String> {
    let listed = root.join(".git").exists().then(|| {
        Command::new("git")
            .arg("-C")
            .arg(root)
            .args([
                "ls-files",
                "-z",
                "--cached",
                "--others",
                "--exclude-standard",
            ])
            .output()
    });
    if let Some(Ok(listed)) = listed
        && listed.status.success()
    {
        let names = String::from_utf8_lossy(&listed.stdout);
        return names.split_terminator('\0').map(String::from).collect();
    }
    let ours =
        |entry: &walkdir::DirEntry| entry.file_name() != "target" && entry.file_name() != ".git";
    let all = walkdir::WalkDir::new(root).into_iter().filter_entry(ours);
    all.filter_map(|entry| Some(entry.ok()?.path().strip_prefix(root).ok()?.to_str()?.into()))
        .collect()
}

/// What is wrong with a file, and in which line.
fn problems<'a>(name: &'a str, text: &'a str) -> impl Iterator<Item = (usize, &'static str)> + 'a {
    let ending = name.rsplit_once('.').map_or("", |(_, ending)| ending);
    let may = WITH_JAVASCRIPT
        .iter()
        .any(|folder| name.starts_with(folder))
        || name == LOADER;
    let is_another = ENDINGS.contains(&ending) && !(may && ending == "js");
    let whole = is_another.then_some((1, "another language"));
    let mut rules = usize::from(name == POLKIT);
    let in_lines = text.lines().zip(1..).filter_map(move |(line, number)| {
        let what = match ending {
            _ if starts(line) => "starts Python or JavaScript",
            _ if !may && has_a_handler(line) => "JavaScript in a page",
            "html" | "htm" | "svg" if !may && has_a_script(line) => "a script in a page",
            "nix" if line.contains("testScript") => {
                "a test in Python: `test` and crates/machines/src/tests take its place"
            }
            "nix" if gets_it(line) => "gets Python or JavaScript",
            "nix" if line.replace(' ', "").contains("function(") => {
                if rules > 0 {
                    rules -= 1;
                    return None;
                }
                "JavaScript"
            }
            _ => return None,
        };
        Some((number, what))
    });
    whole.into_iter().chain(in_lines)
}

/// `python3 -c`, `node x.js`, `#!/usr/bin/env python3`, `Command::new("node")` and the like, in any file.
fn starts(line: &str) -> bool {
    let apart = |c: char| c.is_whitespace() || "\"'`()[]{};|&=,".contains(c);
    let words: Vec<&str> = line.split(apart).filter(|word| !word.is_empty()).collect();
    let next = words.iter().skip(1).copied().chain(iter::once(""));
    words.iter().zip(next).any(|(word, next)| {
        let program = word.rsplit('/').next().unwrap_or(word);
        is_an_interpreter(program)
            && (word.contains("bin/")
                || line.trim_start().starts_with("#!")
                || line.contains(&format!("Command::new(\"{program}\")"))
                || next.starts_with("<<")
                || next.starts_with("--")
                || next
                    .strip_prefix('-')
                    .is_some_and(|option| option.starts_with(char::is_alphabetic))
                || (next == "-" && program.starts_with("python"))
                // The name of the app is no file.
                || next != "Node.js"
                    && next
                        .rsplit_once('.')
                        .is_some_and(|(_, ending)| ENDINGS.contains(&ending)))
    })
}

fn is_an_interpreter(program: &str) -> bool {
    let version = |rest: &str| rest.chars().all(|c| c.is_ascii_digit() || c == '.');
    [
        "node", "nodejs", "deno", "bun", "npm", "npx", "tsx", "ts-node",
    ]
    .contains(&program)
        || ["python", "pypy"]
            .iter()
            .any(|name| program.strip_prefix(name).is_some_and(version))
}

fn has_a_script(line: &str) -> bool {
    let line = line.to_lowercase();
    line.contains("<script") || line.contains("javascript:")
}

/// `<input onfocus='…'>`, also in a page that a test in Rust writes.
fn has_a_handler(line: &str) -> bool {
    let events = "blur change click error focus input keydown keypress keyup load mousedown mouseup submit toggle";
    line.contains(" on")
        && events.split(' ').any(|event| {
            let attribute = format!(" on{event}=");
            line.match_indices(&attribute).any(|(at, found)| {
                let after = line[at + found.len()..].trim_start_matches('\\');
                after.starts_with(['"', '\''])
            })
        })
}

/// A package of nixpkgs that runs one of them, or a program made of it.
fn gets_it(line: &str) -> bool {
    let code = line.split('#').next().unwrap_or(line).to_lowercase();
    [
        "python",
        "nodejs",
        "writejs",
        "buildnpm",
        "pkgs.deno",
        "pkgs.bun",
    ]
    .iter()
    .any(|name| code.contains(name))
}

#[test]
fn it_is_found_wherever_it_hides() {
    let found = |name: &str, text: &str| problems(name, text).count();
    for (name, text) in [
        ("tests/a.py", ""),
        ("design/a.mjs", "let a = 1"),
        ("tests/a", "#!/usr/bin/env python3\nprint(1)"),
        ("tests/a.sh", "set -e\n  cat a | python3 -c 'import sys'"),
        ("tests/a.sh", "python3 - \"$1\" <<'END'"),
        ("tests/a.sh", "node make.js > a"),
        ("tests/a.toml", "run = \"npx --yes a\""),
        ("crates/a.rs", "    Command::new(\"python3\")"),
        ("crates/a.rs", "let program = \"/usr/bin/python3.13\";"),
        ("page.html", "<p>a</p><SCRIPT src=a>"),
        ("crates/a.rs", "\"<input onfocus='a()'>\""),
        ("crates/a.rs", "\"<body onload=\\\"a()\\\">\""),
        ("nix/a.nix", "  testScript = \"\";"),
        ("nix/a.nix", "${pkgs.python3Minimal}/bin/python3 ${./a}"),
        ("nix/a.nix", "  path = [ pkgs.nodejs ];"),
        ("nix/a.nix", "polkit.addRule(function(action, subject) {"),
    ] {
        assert_eq!(found(name, text), 1, "{name}: {text}");
    }
    assert_eq!(found(LOADER, "let a = 1"), 0);
    for other in [
        "services/keys-firefox/loader/other.js",
        "services/keys-firefox/loader/more/loader.js",
        "services/keys-firefox/loader/loader.js.js",
        "services/keys-firefox/loader.js",
    ] {
        assert_eq!(found(other, "let a = 1"), 1, "{other}");
    }
    // The add-on and its pages, and nothing beside them.
    for folder in WITH_JAVASCRIPT {
        for (name, text) in [
            ("a.js", "let a = 1"),
            ("pages/a.html", "<script>a()</script>"),
            ("pages/a.html", "<p onclick=\"a()\">"),
        ] {
            assert_eq!(found(&format!("{folder}{name}"), text), 0, "{name}");
            let folder = folder.trim_end_matches('/');
            for other in [
                format!("{folder}-{name}"),
                format!("services/keys-firefox/{name}"),
            ] {
                assert_eq!(found(&other, text), 1, "{other}: {text}");
            }
        }
        for (name, text) in [
            ("a.py", ""),
            ("a.ts", ""),
            ("a.sh", "node a.js"),
            ("a.nix", "  path = [ pkgs.nodejs ];"),
        ] {
            assert_eq!(found(&format!("{folder}{name}"), text), 1, "{name}: {text}");
        }
    }
    let rule = "polkit.addRule(function (action, subject) {\n";
    assert_eq!(found(POLKIT, rule), 0);
    assert_eq!(found(POLKIT, &rule.repeat(2)), 1);
    for (name, text) in [
        (
            "crates/a.rs",
            "(\"python3\", \"Python\"), (App, \"python3Packages.numpy\")",
        ),
        (
            "crates/a.rs",
            "let left = node - 1; // The node -> its parent",
        ),
        ("crates/a.toml", "words = \"npm development\""),
        ("nix/a.nix", "nodes.machine = { }; # Not in Python"),
    ] {
        assert_eq!(found(name, text), 0, "{name}: {text}");
    }
}
