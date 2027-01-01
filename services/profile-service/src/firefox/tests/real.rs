//! Looks at a real Firefox, one look for each start of this test. Somebody else starts that Firefox and clicks in it, **in a sandbox with a home folder
//! of its own,** because all of that needs a program that stays outside of this repository.
//!
//! `DOMA_TRIED_COMPUTER` is a folder with `home` in it, which is the home folder of that Firefox, and nothing in there may be a link. Without it, this
//! is no test. `DOMA_TRIED_ANSWER` is `yes` or `no`, for whatever a look asks. `DOMA_TRIED_IS_OPEN`: Firefox runs.

use super::*;

#[test]
#[ignore = "It needs a real Firefox in a sandbox."]
fn one_look_at_a_real_firefox() {
    let root = PathBuf::from(std::env::var("DOMA_TRIED_COMPUTER").expect("a folder"));
    testing::read_here("firefox::tests::itself");
    let mut computer = Computer::at(Arc::new(tempfile::tempdir().unwrap()), root);
    if !computer.root.join("store").exists() {
        computer.installs("sw");
        fs::create_dir_all(computer.profile_folder()).unwrap();
    }
    computer.commits();
    let is_open = std::env::var_os("DOMA_TRIED_IS_OPEN").is_some();
    let before = [SETTINGS, BOOKMARKS].map(|name| computer.text(name));
    // An open one is looked at as after each of its writes.
    let mut looked = match is_open {
        true => computer.try_look(Why::News).unwrap(),
        false => computer.look(),
    };
    println!("says {:?}", looked.says);
    if let Some(question) = looked.question.clone() {
        for line in question.lines(&looked.memory, &|_| None) {
            println!("asks {line}");
        }
        let answer = match std::env::var("DOMA_TRIED_ANSWER").as_deref() {
            Ok("yes") => Answer::Yes,
            Ok("no") => Answer::No,
            _ => Answer::Nobody,
        };
        looked = computer.answers(&question, answer);
        println!("says {:?}", looked.says);
    }
    let now = [SETTINGS, BOOKMARKS].map(|name| computer.text(name));
    println!("changed {}, moved {}", before != now, looked.has_moved);
    // One look is enough. Only a Firefox that Doma has just made is still a new one.
    if !is_open {
        computer.look();
        computer.is_quiet();
    }
    assert_eq!(leftovers(&computer.root), Vec::<PathBuf>::new());
}
