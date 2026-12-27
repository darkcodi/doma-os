//! Repositories over SSH, with a stand-in for `ssh`: it notes how it was called and runs the command right here.
//! In a program of its own, because the environment belongs to all tests of a program.

mod common;

use common::*;
use doma_snapshot::{Options, resolve_with};
use std::os::unix::fs::PermissionsExt;

#[test]
fn a_private_repository_opens_with_the_key_doma_made() {
    let place = Place::new();
    let profile = place.profile("amber");
    let commit_id = {
        place.repository("amber");
        git(&profile, &["rev-parse", "HEAD"])
    };
    let noted = place.path("noted");
    let script = place.write(
        "bin/ssh",
        format!(
            "#!/bin/sh\nprintf '%s\\n' \"$@\" >>'{0}'\nenv >>'{0}'\nfor last; do :; done\nexec sh -c \"$last\"\n",
            noted.display()
        ),
    );
    std::fs::set_permissions(script, PermissionsExt::from_mode(0o755)).unwrap();
    // A home folder with a name that a shell would take apart.
    let key = place.write("it's home/.ssh/doma_ed25519", "a key");
    // What the owner has set for Git counts neither here nor there.
    place.write(
        "it's home/.gitconfig",
        "[url \"https://doma.invalid/\"]\n\tinsteadOf = ssh://\n",
    );
    let path = format!(
        "{}:{}",
        place.path("bin").display(),
        std::env::var("PATH").unwrap()
    );
    // SAFETY: This is the only test in the program, and it hasn't started any threads yet.
    unsafe {
        std::env::set_var("PATH", path);
        std::env::set_var("HOME", place.path("it's home"));
        std::env::set_var("PRIVATE_TOKEN", "nobody's business");
    }

    let expected = place.resolve(&folder(&profile)).unwrap().id;
    for url in [
        format!("ssh://git@host.example{}", profile.display()),
        format!("git@host.example:{}", profile.display()),
    ] {
        let source = doma_snapshot::parse_source(&format!("{url}#main")).unwrap();
        let snapshot = place.resolve(&source).unwrap();
        assert_eq!(snapshot.id, expected);
        assert_eq!(snapshot.revision.as_deref(), Some(commit_id.as_str()));
    }
    let text = std::fs::read_to_string(&noted).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    let follows = |option: &str, value: &str| lines.windows(2).any(|w| w == [option, value]);
    assert!(follows("-i", key.to_str().unwrap()), "{text}");
    // Nobody is there to answer a question, and the host gets nothing it could use.
    for option in [
        "BatchMode=yes",
        "StrictHostKeyChecking=accept-new",
        "ForwardAgent=no",
        "ClearAllForwardings=yes",
    ] {
        assert!(follows("-o", option), "{option}");
    }
    assert!(lines.contains(&"git@host.example"));
    assert!(!text.contains("PRIVATE_TOKEN"));

    // Another key from Control Panel.
    std::fs::remove_file(&noted).unwrap();
    let other = place.write("other key", "a key");
    let options = Options {
        ssh_key: Some(&other),
        ..Options::default()
    };
    let source = repository(format!("ssh://git@host.example{}", profile.display()), None);
    resolve_with(&source, &place.store(), &options).unwrap();
    let text = std::fs::read_to_string(&noted).unwrap();
    assert!(text.contains(other.to_str().unwrap()) && !text.contains("doma_ed25519"));

    // What ssh says arrives in plain words.
    let script =
        "#!/bin/sh\necho 'git@host.example: Permission denied (publickey).' >&2\nexit 255\n";
    place.write("bin/ssh", script);
    assert_eq!(
        place.resolve(&source).unwrap_err().to_string(),
        "host.example didn't accept this computer's SSH key. Add the key to your account there, or check the address."
    );
}
