//! Which files only some programs may open, between the real profile service and a made-up guard on one bus.

mod common;

use common::{Computer, PROFILE, in_time};
use doma_guard::Answer;
use doma_guard::fake::Fake;
use doma_guard::files::{Files, Rules, Step};
use std::path::PathBuf;

const FILE: &str = ".config/doma/hosts/desktop/protected-files.toml";

struct Two {
    computer: Computer,
    guard: Fake,
    files: Files,
    serving: Option<zbus::Connection>,
}

impl Two {
    /// Changes wait for a click on **Commit**, so that they can be looked at.
    async fn new() -> Two {
        let computer = Computer::empty().await;
        let text = format!("{PROFILE}\n[changes]\nauto-commit = false\n");
        computer.write(".config/doma/doma.toml", text);
        computer.write(
            ".config/doma/hosts/desktop/hardware.toml",
            "platform = \"x86_64-linux\"\n",
        );
        computer.commit_by_hand();
        let guard = Fake::default();
        let serving = Some(guard.serve(computer.address()).await.unwrap());
        let files = Files::on(&computer.other().await).await.unwrap();
        Two {
            computer,
            guard,
            files,
            serving,
        }
    }

    async fn started() -> Two {
        let mut two = Two::new().await;
        two.computer.start().await;
        two.until(|two| two.guard.files.were_here() > 0).await;
        two
    }

    fn path(&self) -> PathBuf {
        self.computer.home(FILE)
    }

    fn text(&self) -> String {
        std::fs::read_to_string(self.path()).unwrap_or_default()
    }

    /// Something that no signal says. The guard and the service answer each other within milliseconds.
    async fn until(&self, is_so: impl Fn(&Two) -> bool) {
        in_time(async {
            while !is_so(self) {
                // Whoever has something to do does it first.
                self.files.state().await.unwrap();
            }
        })
        .await;
    }

    fn rules(&self) -> Rules {
        self.guard.files.rules()
    }

    fn protects_documents(&self) -> Step {
        Step::Add {
            folder: "~/Documents".into(),
            programs: ["libreoffice:*".into()].into(),
        }
    }
}

#[tokio::test]
async fn a_click_gets_into_the_profile_with_words() {
    let two = Two::started().await;
    assert!(!two.path().exists(), "nothing is different");
    two.files.change(&two.protects_documents()).await.unwrap();
    let status = two
        .computer
        .status_until(|status| !status.uncommitted.is_empty())
        .await;
    let words: Vec<&str> = status
        .uncommitted
        .iter()
        .map(|one| one.difference.text.as_str())
        .collect();
    assert_eq!(words, ["Protected files: protect ~/Documents"]);
    assert!(
        two.text()
            .contains("[\"~/Documents\"]\nallow = [\"libreoffice:*\"]")
    );
    // The guard has heard that the profile has it, so taking it back in there is a wish.
    two.until(|two| two.guard.files.steps().len() == 1).await;
    let back = Step::Open {
        thing: "~/Documents".into(),
    };
    two.files.change(&back).await.unwrap();
    two.computer
        .status_until(|status| status.uncommitted.is_empty())
        .await;
    assert!(!two.path().exists(), "a file that says nothing goes");
}

#[tokio::test]
async fn whoever_edits_the_file_gets_nothing_without_the_owner() {
    let two = Two::started().await;
    let open = "[ssh-keys]\nallow = [\"restic:bin/restic\"]\n[telegram]\nrefuse = [\"telegram-desktop:bin/Telegram\"]\n";
    two.guard.files.will_say(Answer::No);
    two.computer.write(FILE, open);
    // What is stricter counts at once, and the rest is gone from the file.
    two.until(|two| {
        let text = two.text();
        !text.contains("restic") && text.contains("[telegram]")
    })
    .await;
    assert!(
        !two.rules()
            .programs("ssh-keys")
            .contains(&"restic:bin/restic".into())
    );
    assert_eq!(two.rules().things.len(), 1);
    // This time the owner agrees.
    two.guard.files.will_say(Answer::Always);
    two.computer.write(FILE, open);
    two.until(|two| two.rules().things.contains_key("ssh-keys"))
        .await;
    two.until(|two| two.text().contains("restic:bin/restic"))
        .await;
    // Nobody answers, so the file stays as it is, and nothing counts.
    two.guard.files.will_say(Answer::Nobody);
    let off = format!("on = false\n{open}");
    two.computer.write(FILE, &off);
    two.computer
        .status_until(|status| {
            let mut all = status.uncommitted.iter();
            all.any(|one| one.difference.text.contains("protect no files any more"))
        })
        .await;
    assert!(two.rules().on);
    assert_eq!(two.text(), off);
}

#[tokio::test]
async fn what_changed_while_nobody_looked_goes_back() {
    let mut two = Two::started().await;
    two.files.change(&two.protects_documents()).await.unwrap();
    two.computer
        .status_until(|status| !status.uncommitted.is_empty())
        .await;
    let before = two.text();
    two.computer.stop().await;
    let here = two.guard.files.were_here();
    two.computer
        .write(FILE, "[ssh-keys]\nallow = [\"restic:bin/restic\"]\n");
    two.computer.start().await;
    two.until(|two| two.text() == before).await;
    assert!(two.guard.files.were_here() > here);
    assert!(!two.rules().things.contains_key("ssh-keys"));
    // Something that can't be read says nothing, and is replaced.
    two.computer.write(FILE, "[[[");
    two.until(|two| two.text() == before).await;
}

#[tokio::test]
async fn a_new_installation_asks_about_what_its_repository_opens() {
    let mut two = Two::new().await;
    two.computer
        .write(FILE, "[github-token]\nopen = true\n[\"~/Papers\"]\n");
    two.computer.commit_by_hand();
    two.guard.files.will_say(Answer::Always);
    two.computer.start().await;
    two.until(|two| !two.rules().protects("github-token")).await;
    assert!(two.rules().protects("~/Papers"));
}

/// A guard that comes later, or again, hears who may open everything.
#[tokio::test]
async fn the_service_works_without_a_guard_and_finds_a_new_one() {
    let mut two = Two::new().await;
    two.serving = None;
    two.computer.start().await;
    two.computer.setup().await;
    two.serving = Some(two.guard.serve(two.computer.address()).await.unwrap());
    two.until(|two| two.guard.files.were_here() == 1).await;
    two.serving = None;
    two.serving = Some(two.guard.serve(two.computer.address()).await.unwrap());
    two.until(|two| two.guard.files.were_here() == 2).await;
}
