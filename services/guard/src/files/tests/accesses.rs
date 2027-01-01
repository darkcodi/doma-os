use super::*;
use crate::files::audit::Batch;
use doma_protected::{Access, AllowedBy};

#[tokio::test]
async fn use_is_private_and_never_a_refusal_or_a_grant() {
    let Tried { computer, .. } = Tried::new(&[".config/gh"]).await;
    let gh = "/nix/store/example-gh/bin/.gh-wrapped";
    let mut all = fake::claude(4000);
    all.push(Made {
        pid: 5001,
        parent: fake::CLAUDE + 1,
        file: gh,
        words: &["gh", "argument-that-must-not-be-logged"],
        ..Made::default()
    });
    let reader = Reader::new(fake::proc(computer.folder.path(), &all), vec![]);
    let tried = Tried::start(computer, reader).await;
    let token = tried.number(".config/gh").unwrap();
    let mut open = note(token, 5001, &tried.home(".config/gh/hosts.yml"));
    open.program = gh.into();
    open.processes[0].name = "gh".into();
    let mut batch = Batch::default();
    let access = Access {
        note: open.clone(),
        by: AllowedBy::Program,
    };
    batch.add(vec![access; 50], 0);
    let mut next = open.clone();
    next.processes[0].since += 1;
    // The program is gone and its PID has been reused. Only the kernel still knows the agent.
    next.processes.extend(["bash", "codex"].map(|name| Process {
        id: 9001,
        name: name.into(),
        ..Process::default()
    }));
    let mut other = next.clone();
    other.file = tried.home(".config/gh/other\nname");
    let mut change = next.clone();
    change.what = Hook::Change;
    batch.add(
        vec![next.clone(), other, change]
            .into_iter()
            .map(|note| Access {
                note,
                by: AllowedBy::Process,
            })
            .collect(),
        0,
    );
    batch.add(
        vec![Access {
            note: next,
            by: AllowedBy::Program,
        }],
        0,
    );
    batch.write(&tried.files);
    let guard = &tried.files.guard;
    let entries = guard.log.read(Some(Kind::File)).unwrap();
    assert_eq!(entries.len(), 5);
    assert!(
        entries
            .iter()
            .all(|line| line.answer == Answer::Allowed && line.private)
    );
    assert!(
        entries
            .iter()
            .all(|line| line.program == "gh" && line.item == "github-token")
    );
    assert!(!Answer::Allowed.is_yes());
    assert!(
        !serde_json::to_string(&entries)
            .unwrap()
            .contains("argument-that-must-not-be-logged")
    );
    assert_eq!(entries[4].by.name, "Claude Code");
    assert_eq!(entries[4].times, 50);
    assert_eq!(entries[4].what, "~/.config/gh/hosts.yml");
    assert_eq!(entries[0].by.name, "Codex");
    assert_eq!(entries[0].by.line, "codex › bash › gh");
    assert!(
        entries
            .iter()
            .any(|line| line.what == "~/.config/gh/other name")
    );
    assert!(
        entries
            .iter()
            .any(|line| line.used.contains("change this file"))
    );
    assert!(entries.iter().any(|line| line.used.contains("on the list")));
    assert!(guard.log.read(Some(Kind::Key)).unwrap().is_empty());
    assert!(guard.log.for_reader(None, false).unwrap().is_empty());
    assert!(
        guard
            .log
            .for_reader(Some(Kind::File), false)
            .unwrap()
            .is_empty()
    );
    assert!(tried.files.refused().is_empty());
    assert!(guard.grants.list().is_empty());
    assert!(tried.files.world().refusals.list().is_empty());

    tried.files.heard(vec![open]).await;
    let entries = guard.log.for_reader(Some(Kind::File), false).unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].answer, Answer::NotAllowed);
    assert_eq!(tried.files.refused().len(), 1);
    let entries = guard.log.read(Some(Kind::File)).unwrap();
    assert_eq!(entries.len(), 6);
    assert_eq!(entries[0].answer, Answer::NotAllowed);
}

#[tokio::test]
async fn a_full_ring_is_visible_but_never_a_permission() {
    let tried = Tried::new(&[".ssh"]).await;
    let mut batch = Batch::default();
    batch.add(vec![], 12);
    batch.write(&tried.files);
    let entries = tried.files.guard.log.read(Some(Kind::File)).unwrap();
    assert_eq!(entries.len(), 1);
    assert!(entries[0].what.contains("12 allowed file operations"));
    assert_eq!(entries[0].answer, Answer::Other);
    assert!(entries[0].private);
    assert!(tried.files.refused().is_empty());
}
