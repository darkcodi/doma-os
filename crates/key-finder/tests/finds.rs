//! What is a key and what isn't, with keys that are put together here, so that none of them is in the source.

use doma_key_finder::{Kind, Remembered, Sure, fake, find};
use fake::{BASE64, CAPITAL, HEX, LOWER, URL, WORD, letters};

/// The kind, how sure, and what is shown, of the only key in there.
#[track_caller]
fn one(name: &str, text: &str) -> (Kind, Sure, String) {
    let found = find(name, text.as_bytes());
    assert_eq!(found.len(), 1, "{found:?} in {name}");
    (found[0].kind, found[0].sure, found[0].shown.clone())
}

/// Nothing that is worth a question.
#[track_caller]
fn nothing(name: &str, text: &str) {
    let found = find(name, text.as_bytes());
    assert!(
        found.iter().all(|key| key.sure == Sure::Unsure),
        "{found:?} in {name}: {text}"
    );
}

#[test]
fn every_known_shape() {
    let made = |start: &[&str], of: &str, long: usize| {
        format!("{}{}", start.concat(), letters(7, of, long))
    };
    let table = [
        (fake::github(1), Kind::GitHub, Sure::Certain),
        (
            fake::with_sum(&["gh", "o_"].concat(), 1),
            Kind::GitHub,
            Sure::Certain,
        ),
        (
            fake::with_sum(&["npm", "_"].concat(), 1),
            Kind::Npm,
            Sure::Certain,
        ),
        (
            format!(
                "{}_{}",
                made(&["github", "_pat_"], WORD, 22),
                letters(8, WORD, 59)
            ),
            Kind::GitHub,
            Sure::Likely,
        ),
        (made(&["gh", "s_"], URL, 300), Kind::GitHub, Sure::Likely),
        (fake::cargo(1), Kind::CratesIo, Sure::Likely),
        (
            made(&["pypi-", "AgEIcHlwaS5vcmc"], URL, 150),
            Kind::PyPi,
            Sure::Likely,
        ),
        (made(&["gl", "pat-"], URL, 20), Kind::GitLab, Sure::Likely),
        (
            made(&["dckr", "_pat_"], URL, 27),
            Kind::Docker,
            Sure::Likely,
        ),
        (fake::aws_id(1), Kind::Aws, Sure::Likely),
        (fake::google(1), Kind::Google, Sure::Likely),
        (made(&["GOC", "SPX-"], URL, 28), Kind::Google, Sure::Likely),
        (
            made(&["xo", "xb-604918273645-7310582946173-"], WORD, 24),
            Kind::Slack,
            Sure::Likely,
        ),
        (
            made(&["sk_", "live_"], WORD, 99),
            Kind::Stripe,
            Sure::Likely,
        ),
        (
            made(&["sk_", "test_"], WORD, 99),
            Kind::Stripe,
            Sure::Unsure,
        ),
        (
            made(&["sk-", "proj-"], URL, 156),
            Kind::OpenAi,
            Sure::Likely,
        ),
        (
            format!(
                "{}T3BlbkFJ{}",
                made(&["sk", "-"], WORD, 20),
                letters(9, WORD, 20)
            ),
            Kind::OpenAi,
            Sure::Likely,
        ),
        (
            made(&["sk-", "ant-api03-"], URL, 95),
            Kind::Anthropic,
            Sure::Likely,
        ),
        (
            made(&["sk-", "ant-oat01-"], URL, 95),
            Kind::Anthropic,
            Sure::Likely,
        ),
        (
            made(&["hf", "_"], WORD, 34),
            Kind::Other("Hugging Face token"),
            Sure::Likely,
        ),
        (
            made(&["dop", "_v1_"], HEX, 64),
            Kind::Other("DigitalOcean token"),
            Sure::Likely,
        ),
        (
            made(&["shp", "at_"], HEX, 32),
            Kind::Other("Shopify token"),
            Sure::Likely,
        ),
        (
            made(&["tskey-", "auth-"], WORD, 40),
            Kind::Other("Tailscale key"),
            Sure::Likely,
        ),
        (
            made(&["NR", "AK-"], CAPITAL, 27),
            Kind::Other("New Relic key"),
            Sure::Likely,
        ),
        (
            format!("{}.{}", made(&["S", "G."], URL, 22), letters(8, URL, 43)),
            Kind::Other("SendGrid key"),
            Sure::Likely,
        ),
        (fake::age(1), Kind::Age, Sure::Certain),
    ];
    for (key, kind, sure) in &table {
        // Wherever it stands: alone, in a program, in a settings file and in an address.
        for text in [
            key.clone(),
            format!("use(\"{key}\");"),
            format!("a: {key}\n"),
            format!("say \"\\n{key}\\n\""),
            format!("({key})."),
        ] {
            let found = find("src/main.rs", text.as_bytes());
            assert_eq!(found.len(), 1, "{key} in {text}");
            assert_eq!((found[0].kind, found[0].sure), (*kind, *sure), "{text}");
            assert_eq!(text[found[0].range.clone()], **key);
            assert!(
                !format!("{:?}", found[0]).contains(&key[key.len() - 12..]),
                "Debug shows the key"
            );
            assert!(
                found[0].shown.len() < 40 && found[0].shown.ends_with("..."),
                "{}",
                found[0].shown
            );
        }
        // One letter more, and it is something else.
        let sure = find("src/main.rs", format!("x{key}").as_bytes());
        assert!(sure.is_empty(), "{sure:?}");
    }
}

#[test]
fn a_wrong_checksum_is_no_key() {
    let mut key = fake::github(1);
    let last = if key.pop() == Some('a') { 'b' } else { 'a' };
    key.push(last);
    nothing("src/a.rs", &format!("let token = \"{key}\";"));
}

#[test]
fn values_with_a_telling_name() {
    let aws = fake::aws_secret(1);
    let start = &aws[..4];
    for (name, text, kind, shown) in [
        (
            "src/config.rs",
            format!("pub const AWS_SECRET: &str = \"{aws}\";"),
            Kind::Aws,
            format!("AWS_SECRET = \"{start}...\""),
        ),
        (
            ".aws/credentials",
            format!("aws_secret_access_key = {aws}"),
            Kind::Aws,
            format!("aws_secret_access_key={start}..."),
        ),
        (
            "a.json",
            format!("  \"clientSecret\": \"{aws}\","),
            Kind::Secret,
            format!("clientSecret: \"{start}...\""),
        ),
        (
            "a.py",
            format!("os.environ['api_key'] = '{aws}'"),
            Kind::Secret,
            format!("api_key = \"{start}...\""),
        ),
        (
            "a.go",
            format!("token := \"{aws}\""),
            Kind::Token,
            format!("token = \"{start}...\""),
        ),
        (
            "a.rs",
            format!("let password = Some(String::from(\"{aws}\"));"),
            Kind::Password,
            format!("password = \"{start}...\""),
        ),
        (
            "a.yml",
            format!("db_password: {aws}\n"),
            Kind::Password,
            format!("db_password: {start}..."),
        ),
        (
            "a.sh",
            format!("export HCLOUD_TOKEN={aws}\n"),
            Kind::Hetzner,
            format!("HCLOUD_TOKEN={start}..."),
        ),
        (
            "a.c",
            format!("set(\"password\", \"{aws}\");"),
            Kind::Password,
            "".into(),
        ),
        (
            "settings.xml",
            format!("<password>{aws}</password>"),
            Kind::Password,
            "".into(),
        ),
        (
            "a.rs",
            format!("r.header(\"Authorization\", \"Bearer {aws}\")"),
            Kind::Token,
            "".into(),
        ),
    ] {
        let found = one(name, &text);
        assert_eq!((found.0, found.1), (kind, Sure::Likely), "{text}");
        assert!(
            shown.is_empty() || found.2 == shown,
            "{} for {shown}",
            found.2
        );
        assert!(!found.2.contains(&aws[4..12]), "{}", found.2);
    }
}

#[test]
fn a_password_that_somebody_thought_of_counts_in_env_only() {
    assert_eq!(one(".env", "DB_PASSWORD=Sommer2024!\n").1, Sure::Likely);
    assert_eq!(
        one("deploy/.env.production", "SMTP_PASS='winter-is-near'").2,
        "SMTP_PASS=\"wi...\"".replace("=\"", " = \"")
    );
    nothing("src/a.rs", "let password = \"Sommer2024!\";");
    nothing(".env.example", "DB_PASSWORD=Sommer2024!\n");
    nothing(
        ".env",
        "DB_PASSWORD=postgres\nDB_NAME=shop\nTOKEN_FILE=/run/secrets/token\nSECRET=${OTHER}\nAPI_TOKEN=\n",
    );
}

#[test]
fn passwords_in_addresses() {
    let pass = letters(1, WORD, 20);
    assert_eq!(
        one(
            "a.rs",
            &format!("connect(\"postgres://shop:{pass}@db.shop.org/shop\")")
        )
        .1,
        Sure::Likely
    );
    assert_eq!(
        one(".git-credentials", "https://me:some-word@git.shop.org\n").1,
        Sure::Likely
    );
    nothing("a.rs", "connect(\"postgres://user:password@localhost/db\")");
    nothing("a.rs", "connect(\"postgres://shop:hunter22@localhost/db\")");
    nothing("a.rs", "https://example.org:8080/@name");
}

#[test]
fn files_of_other_programs() {
    assert_eq!(
        one(
            ".netrc",
            "machine git.shop.org\n login me\n password some-word\n"
        )
        .1,
        Sure::Likely
    );
    assert_eq!(
        one(".pgpass", "db.shop.org:5432:*:me:some-word\n").1,
        Sure::Likely
    );
    let docker = r#"{"auths": {"ghcr.io": {"auth": "bWU6c29tZXRoaW5nLXRoYXQtbm9ib2R5LWtub3dz"}}}"#;
    assert_eq!(one(".docker/config.json", docker).0, Kind::Docker);
    let uuid = "3f1c9a70-5b2e-4d8f-9c61-7e0a4b5d2f83";
    assert_eq!(
        one(
            ".npmrc",
            &format!("//registry.npmjs.org/:_authToken={uuid}\n")
        )
        .1,
        Sure::Likely
    );
}

#[test]
fn private_keys() {
    let key = fake::ssh(1, false);
    let found = &find("id_ed25519", key.as_bytes())[0];
    assert_eq!(
        (found.kind, found.sure, found.locked, found.line),
        (Kind::Ssh, Sure::Certain, false, 1)
    );
    assert_eq!(key[found.range.clone()], *key.trim_end());
    assert_eq!(found.shown, "-----BEGIN OPENSSH PRIVATE KEY-----");
    assert!(find("id_ed25519", fake::ssh(1, true).as_bytes())[0].locked);

    let key = fake::private_key(1);
    assert_eq!(one("server.pem", &key).0, Kind::PrivateKey);
    // As in the file that Google gives to a service.
    let line = format!(
        "{{\"private_key\": \"{}\", \"b\": 1}}",
        key.replace('\n', "\\n")
    );
    let found = &find("account.json", line.as_bytes())[0];
    assert_eq!((found.kind, found.sure), (Kind::PrivateKey, Sure::Certain));
    assert!(line[found.range.clone()].ends_with("END PRIVATE KEY-----"));
    // In a program, line by line.
    let program: String = key
        .lines()
        .map(|line| format!("    \"{line}\\n\" +\n"))
        .collect();
    assert_eq!(one("src/a.go", &program).1, Sure::Certain);
    // With a passphrase.
    let (first, rest) = key.split_once('\n').unwrap();
    let locked = format!("{first}\nProc-Type: 4,ENCRYPTED\nDEK-Info: AES-128-CBC,0102\n\n{rest}");
    assert!(find("server.pem", locked.as_bytes())[0].locked);
    // Programs look for them, and tests have some.
    nothing("src/a.rs", "text.contains(\"-----BEGIN PRIVATE KEY-----\")");
    nothing("tests/data/server.pem", &key);
    nothing(
        "src/a.rs",
        &format!("#[cfg(test)]\nmod tests {{\n    const KEY: &str = \"{key}\";\n}}"),
    );
    nothing("src/a.rs", &format!("const TEST_KEY: &str = \"{key}\";"));
    // In the settings of Kubernetes.
    let public = key.replace("PRIVATE", "PUBLIC");
    nothing("server.pub", &public);
}

#[test]
fn examples_are_no_keys() {
    let id = ["AKIA", "IOSFODNN7", "EXAMPLE"].concat();
    let secret = ["wJalrXUtnFEMI/K7MDENG/", "bPxRfiCYEXAMPLEKEY"].concat();
    for text in [
        format!("aws_access_key_id = {id}\naws_secret_access_key = {secret}"),
        "password = \"changeme\"".into(),
        "password = \"xxxxxxxxxxxxxxxxxxxx\"".into(),
        "token = \"<your token here>\"".into(),
        "token = \"${GITHUB_TOKEN}\"".into(),
        "api_key = \"0123456789abcdef0123456789abcdef\"".into(),
        "secret = \"AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA\"".into(),
        format!("token = \"{}{}\"", ["gh", "p_"].concat(), "x".repeat(36)),
        format!(
            "token = \"{}{}\"",
            ["gh", "p_"].concat(),
            "1234567890".repeat(4)
        ),
        "password: ${{ secrets.DB_PASSWORD }}".into(),
        "password = \"/run/secrets/db-password-2024-A1b2\"".into(),
        "token_url = \"https://a.org/x9Kd83jHs72Kdm39\"".into(),
        "password = \"SCRAM-SHA-256$4096:7dkf93KdkfLsk2$kdJf83jd0sKq\"".into(),
        "hashedPassword = \"$6$gb7edn7ixjvvz9gt$tuixegp3rfvxhlep\"".into(),
        "secret_name = \"x9Kd83jHs72Kdm39sKw0\"".into(),
    ] {
        for name in ["config.toml", "src/a.rs", "a.yml"] {
            nothing(name, &text);
        }
    }
    // A lock file is full of checksums.
    nothing(
        "package-lock.json",
        &format!("\"token\": \"{}\"", letters(1, BASE64, 86)),
    );
}

#[test]
fn lines_and_columns_are_those_of_an_editor() {
    let text = format!("one\nzwei ä\n  tökén(\"{}\")\n", fake::github(3));
    let found = &find("a.txt", text.as_bytes())[0];
    assert_eq!((found.line, found.column), (3, 10));
}

#[test]
fn files_that_are_no_text_have_nothing() {
    let mut file = b"\0\0ELF".to_vec();
    file.extend(fake::github(1).bytes());
    assert!(find("a.out", &file).is_empty());
}

#[test]
fn the_name_that_is_shown_has_nothing_invisible() {
    let text = format!(
        "\u{202e}pass\u{200b}\x1b[2Jword = \"{}\"",
        letters(1, WORD, 30)
    );
    for key in find("a.rs", text.as_bytes()) {
        assert!(
            key.shown.bytes().all(|b| b.is_ascii_graphic() || b == b' '),
            "{:?}",
            key.shown
        );
    }
}

#[test]
fn any_bytes_are_fine() {
    let whole = [
        fake::ssh(1, false),
        format!("password = \"{}\"\ntoken: &str = '", letters(1, WORD, 30)),
        format!(
            "https://a:{}@b.c PuTTY-User-Key-File-2: a\nEncryption: none\nPrivate-MAC: 0f\n",
            letters(2, WORD, 30)
        ),
        "Bearer LS0tLS1CRUdJTiBQUklWQVRFIEtFWS0tLS0tCk1JSUV2 <secret>x".into(),
    ];
    for text in &whole {
        for name in ["a.rs", ".env", ".netrc", ".pgpass", "a.json"] {
            for cut in 0..text.len() {
                find(name, &text.as_bytes()[..cut]);
                find(name, &text.as_bytes()[cut..]);
                let mut changed = text.clone().into_bytes();
                for byte in [0xff, b'\\', b'"', b'\n', b'-', b'='] {
                    changed[cut] = byte;
                    find(name, &changed);
                }
            }
        }
    }
}

/// Files that somebody has made to be slow. A mistake here takes minutes, and not a little longer.
#[test]
fn time_grows_with_the_size_only() {
    for part in [
        "key",
        "-----BEGIN PRIVATE KEY-----",
        "-----BEGIN PRIVATE KEY-----\nQUJD\n",
        "LS0tLS1CRUdJTi",
        "LS0tLS1CRUdJTi ",
        "PuTTY-User-Key-File-",
        "PuTTY-User-Key-File-\n",
        "://",
        "a://b:",
        "AIza",
        ".AIza",
        "password=",
        "password='",
        "Bearer ",
        "token: ",
        "#",
        "#[cfg(test)]\n",
        "\\n",
        "ghs_.",
        "passwordpasswordpassword_-",
    ] {
        let text = part.repeat(1_000_000 / part.len());
        let start = std::time::Instant::now();
        find("a.rs", text.as_bytes());
        find(".env", text.as_bytes());
        assert!(
            start.elapsed().as_secs() < 20,
            "{part:?} took {:?}",
            start.elapsed()
        );
    }
}

#[test]
fn what_is_remembered_stays_and_gives_nothing_away() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("deep/allowed");
    let (one, two) = (fake::github(1), fake::cargo(2));
    let mut list = Remembered::open(&path).unwrap();
    assert!(!list.has(one.as_bytes()));
    list.add([one.as_bytes()]).unwrap();
    // Another program has it open since before.
    let mut late = Remembered::open(&path).unwrap();
    list.add([two.as_bytes()]).unwrap();
    late.add([&b"three"[..]]).unwrap();
    let list = Remembered::open(&path).unwrap();
    assert!(
        list.has(one.as_bytes())
            && list.has(two.as_bytes())
            && list.has(b"three")
            && !list.has(b"four")
    );
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(!text.contains(&one[..8]) && !text.contains(&two[..8]));
    let mode =
        std::os::unix::fs::PermissionsExt::mode(&std::fs::metadata(&path).unwrap().permissions());
    assert_eq!(mode & 0o777, 0o600);
    // Damaged is as good as empty.
    std::fs::write(&path, "\u{0}nonsense").unwrap();
    assert!(!Remembered::open(&path).unwrap().has(one.as_bytes()));
    assert_eq!(letters(1, LOWER, 5), letters(1, LOWER, 5));
}
