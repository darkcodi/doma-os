//! Firefox's lock, its end, and when somebody looks. The clock of these tests stands still while something happens, and goes on at once when nothing
//! does, so a minute takes no time.

use super::made_up::{self, Process};
use super::*;
use crate::firefox::folder::Folder;
use crate::firefox::follow;
use crate::firefox::lock::{self, State, take, take_if_free};
use std::time::Duration;
use tokio::sync::mpsc;
use tokio::time::timeout;

/// Nothing here takes this long.
const DEADLINE: Duration = Duration::from_secs(300);

fn folder(files: &Files) -> Folder {
    Folder::home(&files.0).unwrap()
}

fn state(computer: &Computer) -> State {
    let folder = folder(&computer.files());
    let state = computer.firefox.process.state(&folder, made_up::NAME, None);
    state.unwrap()
}

/// So that nothing of it counts as new.
fn is_long_ago(files: &Files) {
    for file in fs::read_dir(&files.0).unwrap().flatten() {
        let file = fs::File::options().append(true).open(file.path()).unwrap();
        let changed = file.metadata().unwrap().modified().unwrap();
        file.set_modified(changed - Duration::from_secs(60))
            .unwrap();
    }
}

#[test]
fn nobody_gets_the_lock_of_a_firefox() {
    let computer = Computer::with_firefox();
    let files = computer.files();
    let process = Process::start(&files);
    let open = folder(&files);
    assert!(take(&open).unwrap().is_none());
    assert!(matches!(state(&computer), State::Runs));
    files.quits();
    process.ends();
    assert!(state(&computer).is_closed());
    let start = lock::start(&open).unwrap();
    let own = take(&open).unwrap().unwrap();
    assert!(take(&open).unwrap().is_none(), "Doma has it already");
    assert!(!own.is_old());
    drop(own);
    assert!(take(&open).unwrap().is_some());
    assert_eq!(lock::start(&open).unwrap(), start, "Doma is no Firefox");
}

#[test]
fn a_lock_that_doma_has_made_is_no_start() {
    let computer = Computer::with_firefox();
    let files = computer.files();
    fs::remove_file(files.path(lock::LOCK)).unwrap();
    let open = folder(&files);
    assert_eq!(lock::start(&open).unwrap(), None);
    drop(take(&open).unwrap().unwrap());
    assert_eq!(lock::start(&open).unwrap(), None);
    assert!(state(&computer).is_closed());
    files.starts();
    assert!(lock::start(&open).unwrap().is_some());
}

#[test]
fn a_crash_is_only_over_with_the_process() {
    let computer = Computer::with_firefox();
    let files = computer.files();
    let mut process = Process::start(&files);
    assert!(matches!(state(&computer), State::Runs));
    process.lets_go();
    let State::Ending(start, Some(_)) = state(&computer) else {
        panic!("{:?}", state(&computer));
    };
    assert_eq!(Some(start), lock::start(&folder(&files)).unwrap());
    // Whatever it said about its end was about the one before.
    assert!(files.text("sessionCheckpoints.json").contains("after"));
    process.ends();
    assert!(state(&computer).is_closed());
}

#[test]
fn a_crash_that_nobody_has_seen_is_over_after_a_moment() {
    let computer = Computer::with_firefox();
    let files = computer.files();
    files.starts();
    assert!(matches!(state(&computer), State::Ending(_, None)));
    is_long_ago(&files);
    assert!(state(&computer).is_closed());
    // It has written this and was started again since, so it isn't about this end.
    files.quits();
    is_long_ago(&files);
    files.starts();
    files.quits();
    let said = files.path("sessionCheckpoints.json");
    let said = fs::File::options().append(true).open(said).unwrap();
    let before = std::time::SystemTime::now() - Duration::from_secs(600);
    said.set_modified(before).unwrap();
    assert!(matches!(state(&computer), State::Ending(_, None)));
}

/// What the watch wants, one after the other. Each look is done by the test program itself.
fn watch(computer: &Arc<Computer>) -> mpsc::UnboundedReceiver<Why> {
    let (tell, looks) = mpsc::unbounded_channel();
    let (firefox, computer) = (Arc::clone(&computer.firefox), Arc::clone(computer));
    tokio::spawn(async move {
        let look = move |why| {
            let (tell, computer) = (tell.clone(), Arc::clone(&computer));
            async move {
                let look = move || {
                    if why == Why::End {
                        // Since somebody has heard of it, and not only since the look.
                        let lock = take_if_free(&folder(&computer.files())).unwrap();
                        assert!(lock.is_none(), "another could be faster");
                    }
                    drop(computer.try_look(why).unwrap());
                };
                tokio::task::spawn_blocking(look).await.unwrap();
                let _ = tell.send(why);
            }
        };
        follow(firefox, look).await.unwrap();
    });
    looks
}

async fn next(looks: &mut mpsc::UnboundedReceiver<Why>) -> Why {
    let next = timeout(DEADLINE, looks.recv()).await;
    next.expect("somebody looks").unwrap()
}

/// For an hour, if nothing happens.
async fn is_silent(looks: &mut mpsc::UnboundedReceiver<Why>) {
    let hour = Duration::from_secs(3600);
    assert!(timeout(hour, looks.recv()).await.is_err());
}

#[tokio::test(start_paused = true)]
async fn clicks_are_one_look_and_at_rest_there_is_none() {
    let computer = Arc::new(Computer::settled());
    let files = computer.files();
    let process = Process::start(&files);
    let mut looks = watch(&computer);
    assert_eq!(next(&mut looks).await, Why::Asked);
    is_silent(&mut looks).await;
    files.sets(PAGE, Some("3"));
    files.makes_container(6, "Work");
    files.sets("browser.uidensity", Some("2"));
    assert_eq!(next(&mut looks).await, Why::News);
    assert_eq!(computer.says().len(), 3);
    is_silent(&mut looks).await;
    // Neither other files nor the same content say anything.
    files.put("times.json", b"{}");
    files.put("places.sqlite-wal", b"");
    is_silent(&mut looks).await;
    // Bookmarks are only read at the end.
    files.has_bookmarks(&toolbar(&["doma"]), 5);
    is_silent(&mut looks).await;
    assert!(computer.says_bookmarks().is_empty());
    files.quits();
    process.ends();
    assert_eq!(next(&mut looks).await, Why::End);
    assert_eq!(titles(&computer.says_bookmarks()), ["doma"]);
    is_silent(&mut looks).await;
}

#[tokio::test(start_paused = true)]
async fn an_end_is_looked_at_once_and_writing_makes_no_other_one() {
    let computer = Arc::new(Computer::settled());
    let files = computer.files();
    let process = Process::start(&files);
    let mut looks = watch(&computer);
    next(&mut looks).await;
    computer.wishes(page(), Some(Value::Number(3)));
    computer.wishes(Key::MenuBar, Some(Value::Flag(false)));
    files.quits();
    process.ends();
    assert_eq!(next(&mut looks).await, Why::End);
    assert!(files.has_line("browser.startup.page\", 3"));
    // Doma's own lock and its files make the same events.
    is_silent(&mut looks).await;
    let process = Process::start(&files);
    files.quits();
    process.ends();
    assert_eq!(next(&mut looks).await, Why::End, "the same watch hears it");
    is_silent(&mut looks).await;
}

/// Something else has the writer, such as Git. A Firefox that starts meanwhile gets its lock.
#[tokio::test(start_paused = true)]
async fn nobody_waits_for_a_look_that_cannot_begin() {
    let computer = Arc::new(Computer::settled());
    let files = computer.files();
    let process = Process::start(&files);
    let (tell, mut told) = mpsc::unbounded_channel();
    let (firefox, of) = (Arc::clone(&computer.firefox), Arc::clone(&computer));
    tokio::spawn(follow(firefox, move |why| {
        let (tell, of) = (tell.clone(), Arc::clone(&of));
        async move {
            let is_free = || take_if_free(&folder(&of.files())).unwrap().is_some();
            let before = is_free();
            tokio::time::sleep(Duration::from_secs(5)).await;
            tell.send((why, before, is_free())).unwrap();
        }
    }));
    let first = timeout(DEADLINE, told.recv()).await.unwrap();
    assert_eq!(first, Some((Why::Asked, false, false)), "it runs");
    files.quits();
    process.ends();
    let second = timeout(DEADLINE, told.recv()).await.unwrap();
    assert_eq!(second, Some((Why::End, false, true)));
}

/// It lets go of its lock, and writes once more after that.
#[tokio::test(start_paused = true)]
async fn what_a_firefox_writes_after_a_crash_is_not_lost() {
    let computer = Arc::new(Computer::settled());
    let files = computer.files();
    let mut process = Process::start(&files);
    let mut looks = watch(&computer);
    next(&mut looks).await;
    computer.wishes(page(), Some(Value::Number(3)));
    process.lets_go();
    files.sets("browser.uidensity", Some("2"));
    process.ends();
    let mut why = next(&mut looks).await;
    if why == Why::News {
        why = next(&mut looks).await;
    }
    assert_eq!(why, Why::End);
    assert!(files.has_line("browser.startup.page\", 3"));
    assert!(files.has_line("browser.uidensity\", 2"));
    computer.is_even();
}

/// It opens its lock and closes it again as long as Doma has it. That is an event, too, and no end.
#[tokio::test(start_paused = true)]
async fn a_firefox_that_has_just_begun_has_not_ended() {
    let computer = Arc::new(Computer::settled());
    let files = computer.files();
    let mut looks = watch(&computer);
    assert_eq!(next(&mut looks).await, Why::Asked);
    is_silent(&mut looks).await;
    let own = take(&folder(&files)).unwrap();
    files.starts();
    drop(own);
    // This one gets it, and the event is still from before.
    let process = Process::start(&files);
    is_silent(&mut looks).await;
    files.quits();
    process.ends();
    assert_eq!(next(&mut looks).await, Why::End);
    is_silent(&mut looks).await;
}

#[tokio::test(start_paused = true)]
async fn a_firefox_that_comes_later_is_found() {
    let computer = Arc::new(Computer::new());
    let mut looks = watch(&computer);
    assert_eq!(next(&mut looks).await, Why::Asked);
    is_silent(&mut looks).await;
    let files = Files::make(&computer.place());
    assert_eq!(next(&mut looks).await, Why::News);
    while timeout(Duration::from_secs(60), looks.recv()).await.is_ok() {}
    let process = Process::start(&files);
    files.sets(PAGE, Some("3"));
    files.quits();
    process.ends();
    while next(&mut looks).await != Why::End {}
    assert!(computer.says().contains_key(&page()));
}
