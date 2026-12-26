//! What Doma asks the world outside, against a server and a repository on this computer. And once against the real ones:
//!
//! ```sh
//! DOMA_TEST_NIX=/path/to/nix cargo test -p doma-updates --test world -- --ignored --nocapture
//! ```

#![cfg(feature = "updates")]

use doma_updates::catalog::make::{Listings, Maker};
use doma_updates::updates::world::Latest;
use doma_updates::updates::{Error, Fixes, Internet, Quiet, World};
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::Path;
use std::process::Command;

const REVISION: &str = "a70507a5bf7d2cf17e49402ec3da4471a4d2867d";

/// The way GitHub writes it, with a title that wants to look like something else. It breaks off in the third entry.
const COMMITS: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<feed xmlns="http://www.w3.org/2005/Atom" xmlns:media="http://search.yahoo.com/mrss/" xml:lang="en-US">
  <id>tag:github.com,2008:/mira/doma/commits/next</id>
  <title>Recent Commits to doma:next</title>
  <updated>2026-12-26T10:09:49Z</updated>
  <entry>
    <id>tag:github.com,2008:Grit::Commit/9f6a9fc1ecfbcbfc77330354af8e42afe7428e1d</id>
    <link type="text/html" rel="alternate" href="https://github.com/mira/doma/commit/9f6a9fc1ecfbcbfc77330354af8e42afe7428e1d"/>
    <title>
        Ask on a screen of Doma&#39;s own
    </title>
    <updated>2026-12-26T11:09:49+01:00</updated>
    <author>
      <name>mira</name>
      <uri>https://github.com/mira</uri>
    </author>
    <content type="html">
      &lt;pre&gt;Ask on a screen of Doma&amp;#39;s own&lt;/pre&gt;
    </content>
  </entry>
  <entry>
    <id>tag:github.com,2008:Grit::Commit/1f61fcd128c0583c083b0d26c808a93f845d1f13</id>
    <title>Harm&#x202e;less&#10;&lt;b&gt;1.0&lt;/b&gt;&#27;[2K</title>
    <updated>yesterday</updated>
  </entry>
  <entry>
    <id>tag:github.com,2008:Grit::Commit/5e9dad6"#;

/// `{"version":"2","packages":{}}` in one uncompressed part, the way brotli allows it.
fn packed(text: &str) -> Vec<u8> {
    let bits: u32 = ((text.len() as u32 - 1) << 4) | (1 << 20);
    let mut packed = bits.to_le_bytes()[..3].to_vec();
    packed.extend(text.as_bytes());
    packed.push(0x03);
    packed
}

/// Answers like `channels.nixos.org` and the store behind it, until the test ends.
fn server() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let here = format!("http://{}", listener.local_addr().unwrap());
    let place = format!("{here}/nixos/26.11/nixos-26.11.3468.a70507a5bf7d");
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut lines = BufReader::new(stream.try_clone().unwrap()).lines();
            let request = lines.next().unwrap().unwrap();
            while lines.next().is_some_and(|line| !line.unwrap().is_empty()) {}
            let path = request.split(' ').nth(1).unwrap();
            let (status, header, body): (&str, String, Vec<u8>) = match path {
                "/nixos-26.11/git-revision" => (
                    "302 Found",
                    format!("Location: {place}/git-revision\r\n"),
                    vec![],
                ),
                "/nixos/26.11/nixos-26.11.3468.a70507a5bf7d/git-revision" => {
                    ("200 OK", String::new(), REVISION.into())
                }
                "/nixos/26.11/nixos-26.11.3468.a70507a5bf7d/packages.json.br" => {
                    let list = packed(r#"{"packages":{"a":{"version":"1"}},"version":"2"}"#);
                    ("200 OK", "Content-Encoding: br\r\n".into(), list)
                }
                "/nixos-1/git-revision" => ("200 OK", String::new(), b"<html>".to_vec()),
                "/nixos-2/git-revision" => ("500 Oops", String::new(), vec![]),
                "/?prefix=nixos/26.11/&delimiter=/&marker=" => {
                    let list = "<IsTruncated>true</IsTruncated><Contents><Key>nixos/26.11/nixos-26.11.1.0123456789ab</Key></Contents>";
                    ("200 OK", String::new(), list.into())
                }
                "/?prefix=nixos/26.11/&delimiter=/&marker=nixos/26.11/nixos-26.11.1.0123456789ab" =>
                {
                    let list = "<IsTruncated>false</IsTruncated><Contents><Key>nixos/26.11/nixos-26.11.3468.a70507a5bf7d</Key></Contents>";
                    ("200 OK", String::new(), list.into())
                }
                "/mira/doma/commits/big/%C3%A4%23.atom" => {
                    ("200 OK", String::new(), COMMITS.as_bytes().into())
                }
                _ => ("404 Not Found", String::new(), vec![]),
            };
            let head = format!(
                "HTTP/1.1 {status}\r\n{header}Content-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = stream
                .write_all(head.as_bytes())
                .and_then(|()| stream.write_all(&body));
        }
    });
    here
}

fn internet(folder: &Path) -> Internet {
    Internet::new("git".into(), "/nowhere/nix".into(), folder.into())
}

#[test]
fn the_newest_version_of_a_channel_and_what_is_in_it() {
    let folder = tempfile::tempdir().unwrap();
    let mut world = internet(folder.path());
    world.channels = server();
    world.releases = world.channels.clone();
    let release = world.newest("nixos-26.11").unwrap();
    assert_eq!(release.revision, REVISION);
    assert!(
        release
            .place
            .ends_with("/nixos/26.11/nixos-26.11.3468.a70507a5bf7d")
    );
    let mut packages = Vec::new();
    world
        .packages(&release, &mut |package| packages.push(package), &Quiet)
        .unwrap();
    assert_eq!((packages.len(), packages[0].version.as_str()), (1, "1"));

    // An earlier one is found by its commit, on the second page.
    assert_eq!(
        world.earlier("nixos-26.11", REVISION).unwrap(),
        Some(release.clone())
    );
    assert_eq!(
        world.earlier("nixos-26.11", &REVISION[..12]).unwrap(),
        Some(release)
    );
    let other = format!("a70507a5bf7d{}", "0".repeat(28));
    assert_eq!(
        world.earlier("nixos-26.11", &other).unwrap(),
        None,
        "the same beginning only"
    );
    assert_eq!(world.earlier("nixos-26.11", &"b".repeat(40)).unwrap(), None);

    assert!(matches!(world.newest("nixos-1"), Err(Error::Failed(_))));
    assert!(matches!(world.newest("nixos-2"), Err(Error::Offline(_))));
    let gone = world.newest("nixos-20.03").unwrap_err().to_string();
    assert!(gone.contains("no channel nixos-20.03 any more"), "{gone}");
    world.channels = "http://127.0.0.1:1".into();
    let silent = world.newest("nixos-26.11").unwrap_err();
    assert!(
        matches!(&silent, Error::Offline(text) if text.contains("doesn't answer")),
        "{silent}"
    );
}

#[test]
fn the_latest_commits_of_a_branch_on_github() {
    let folder = tempfile::tempdir().unwrap();
    let mut world = internet(folder.path());
    world.github = server();
    let fork = "https://github.com/mira/doma";
    let commits = world.latest(fork, Latest::Commits("big/ä#")).unwrap();
    assert_eq!(commits.len(), 2);
    assert_eq!(commits[0].name, "9f6a9fc1ecfbcbfc77330354af8e42afe7428e1d");
    assert_eq!(commits[0].title, "Ask on a screen of Doma's own");
    assert_eq!(commits[0].time.as_deref(), Some("2026-12-26T10:09:49Z"));
    assert_eq!(commits[1].title, "Harmless <b>1.0</b>[2K");
    assert_eq!(commits[1].time, None);
    // A branch that isn't there, and a host that has no such feed.
    assert_eq!(world.latest(fork, Latest::Commits("x")).unwrap(), []);
    world.github = "http://127.0.0.1:1".into();
    let elsewhere = "https://codeberg.org/mira/doma";
    assert_eq!(world.latest(elsewhere, Latest::Tags).unwrap(), []);
    let silent = world.latest(fork, Latest::Tags);
    assert!(matches!(silent, Err(Error::Offline(_))));
}

fn git(folder: &Path, words: &[&str]) -> String {
    let output = Command::new("git")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .arg("-C")
        .arg(folder)
        .args([
            "-c",
            "user.name=Ada",
            "-c",
            "user.email=ada@example.org",
            "-c",
            "init.defaultBranch=main",
        ])
        .args(words)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{words:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

#[test]
fn what_people_wrote_between_two_versions() {
    let folder = tempfile::tempdir().unwrap();
    let there = folder.path().join("nixpkgs");
    std::fs::create_dir(&there).unwrap();
    git(&there, &["init", "--quiet"]);
    git(&there, &["config", "uploadpack.allowFilter", "true"]);
    let commit = |message: &str| {
        git(
            &there,
            &["commit", "--quiet", "--allow-empty", "-m", message],
        );
        git(&there, &["rev-parse", "HEAD"])
    };
    commit("curl: 8.16.0 -> 8.17.0\n\nCVE-2026-0001");
    let from = commit("hello: init");
    commit("curl: 8.17.0 -> 8.18.0\n\nCVE-2026-0002 and\n\nCVE-2026-0003");
    let to = commit("vlc: 3 -> 4");
    let mut world = internet(folder.path());
    world.nixpkgs = there.display().to_string();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap();
    let messages = world
        .messages(&from, &to, now.as_secs() as i64, &Quiet)
        .unwrap();
    assert_eq!(messages.len(), 2, "{messages:?}");
    let fixes = Fixes::read(messages.iter().map(String::as_str));
    assert_eq!(fixes.of("curl", "8.18.0").unwrap().holes.len(), 2);

    assert!(world.messages("--upload-pack=x", &to, 0, &Quiet).is_err());
    git(&there, &["branch", "an-earlier-name"]);
    let branches = world.branches(&world.nixpkgs, &Quiet).unwrap();
    assert!(branches.contains(&("refs/heads/main".into(), to.clone())));
    assert!(branches.contains(&("HEAD".into(), to)));
    assert_eq!(
        branches[0].0, "refs/heads/main",
        "it counts if nobody names one"
    );
    let missing = world.branches("/nowhere/at/all", &Quiet).unwrap_err();
    assert!(matches!(missing, Error::Missing(_)), "{missing}");
    let silent = world
        .branches("http://127.0.0.1:1/a/b", &Quiet)
        .unwrap_err();
    assert!(matches!(silent, Error::Offline(_)), "{silent}");
    // Nothing is left behind.
    assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 1);
}

/// Needs a network. Downloads about 25 MB.
#[test]
#[ignore = "asks the real servers"]
fn the_real_world() {
    let folder = tempfile::tempdir().unwrap();
    let mut world = internet(folder.path());
    if let Some(nix) = std::env::var_os("DOMA_TEST_NIX") {
        world.nix = nix.into();
    }
    let before = std::time::Instant::now();
    let newest = world.newest("nixos-26.11").unwrap();
    println!("{newest:?} after {:.1?}", before.elapsed());
    let old = "d33083e70a19ddc785e800fe616d5458c4651efb";
    let earlier = world.earlier("nixos-26.11", old).unwrap().unwrap();
    println!("{earlier:?} after {:.1?}", before.elapsed());
    let mut maker = Maker::new(Listings::new()).unwrap();
    let mut count = 0;
    let mut take = |package| {
        count += 1;
        maker.add(package);
    };
    world.packages(&newest, &mut take, &Quiet).unwrap();
    assert!(count > 100_000);
    maker.finish(&newest.revision, 1).unwrap();
    println!(
        "a catalog of {count} packages after {:.1?}",
        before.elapsed()
    );
    let own = doma_profile::OFFICIAL_REPOSITORY;
    let commits = world.latest(own, Latest::Commits("main")).unwrap();
    assert!(commits.len() > 1 && commits.iter().all(|commit| commit.time.is_some()));
    let messages = world
        .messages(old, &newest.revision, 1_797_400_000, &Quiet)
        .unwrap();
    let fixes = Fixes::read(messages.iter().map(String::as_str));
    println!(
        "{} messages after {:.1?}, fixes for {:?}",
        messages.len(),
        before.elapsed(),
        fixes.names().collect::<Vec<_>>()
    );
    assert!(!fixes.is_empty());
    if std::env::var_os("DOMA_TEST_NIX").is_some() {
        let original = serde_json::json!({"owner": "NixOS", "ref": "nixos-26.11", "repo": "nixpkgs", "type": "github"});
        let pinned = world
            .pin(&original, Some(&newest), &newest.revision, &Quiet)
            .unwrap();
        println!("{pinned:?} after {:.1?}", before.elapsed());
        assert_eq!(pinned.locked["rev"], newest.revision.as_str());
        let missing = world
            .pin(&original, None, &"0".repeat(40), &Quiet)
            .unwrap_err();
        println!("{missing}");
    }
}
