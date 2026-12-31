//! Two whole computers: the real profile service carries what the real service of Doma Keys seals, over a repository with real Git.

// Both harnesses have the same bus and folders.
#![allow(clippy::duplicate_mod)]

mod common;
#[path = "../../keys/tests/common/mod.rs"]
mod keys;

use common::{Computer, PROFILE, git, in_time};
use doma_keys::{Feed, Reply, Request, Role, Secret, Travel, Why};
use doma_keys_service::service::Service;
use keys::{Pc, ask, core, login, put_in, show, sign_in, who};
use std::os::unix::net::UnixListener;
use std::path::Path;
use std::sync::Arc;

const SECRET: &str = keys::SECRET;

struct Both {
    computer: Computer,
    pc: Pc,
    keys: Arc<Service>,
    feed: Arc<Feed>,
}

/// The service of Doma Keys waits for the guard, and that isn't possible in the thread of a test that has tokio in it.
fn apart<T: Send>(work: impl FnOnce() -> T + Send) -> T {
    std::thread::scope(|threads| threads.spawn(work).join().unwrap())
}

fn words() -> Secret {
    Secret::new("abandon ".repeat(23) + "art")
}

impl Both {
    /// `address`: that of the owner's repository.
    async fn new(name: &'static str, address: Option<&Path>) -> Both {
        let (pc, keys) = apart(|| {
            let mut pc = Pc::new();
            pc.name = name;
            let keys = pc.service();
            sign_in(&keys, "amber");
            (pc, keys)
        });
        let mut computer = Computer::empty().await;
        let place = computer.outside("keys");
        std::fs::create_dir(&place).unwrap();
        // Whoever connects there is the profile service. Finding that out is the job of the guard, and has tests of its own.
        let socket = UnixListener::bind(place.join("owner")).unwrap();
        let serves: Arc<dyn doma_keys::Core> = keys.clone();
        std::thread::spawn(move || {
            doma_keys::door::serve(socket, serves, |_| Some(who(Role::Carrier)))
        });
        computer.keys = Some(place);
        let git =
            address.map(|address| format!("\n[git]\nprivate = \"file://{}\"\n", address.display()));
        let text = format!("{PROFILE}{}", git.unwrap_or_default());
        computer.write(".config/doma/doma.toml", text);
        let feed = core(&keys).watch();
        computer.start().await;
        Both {
            computer,
            pc,
            keys,
            feed,
        }
    }

    fn window(&self, request: Request) -> Reply {
        apart(|| ask(&self.keys, Role::Window, request).unwrap())
    }

    fn put_in(&self, password: &str) -> doma_keys::Id {
        apart(|| put_in(&self.keys, login(password)))
    }

    /// Waits until Doma Keys says this.
    async fn until(&self, fits: impl Fn(&Travel) -> bool + Send + 'static) {
        let (feed, keys) = (self.feed.clone(), self.keys.clone());
        let waits = tokio::task::spawn_blocking(move || {
            while !fits(&keys.status().travel) {
                feed.next().expect("the service still talks");
            }
        });
        in_time(waits).await.unwrap();
    }

    async fn is_together(&self) {
        let together = |travel: &Travel| {
            matches!(
                travel,
                Travel::Together {
                    last: Some(_),
                    waits: false
                }
            )
        };
        self.until(together).await;
    }

    fn titles(&self) -> Vec<String> {
        let rows = core(&self.keys).rows().into_iter();
        let mut titles: Vec<String> = rows.map(|row| row.title).collect();
        titles.sort();
        titles
    }
}

fn repository(folder: &Path) -> std::path::PathBuf {
    git(folder, &["init", "--quiet", "--bare", "keys.git"]);
    folder.join("keys.git")
}

#[tokio::test]
async fn the_entries_of_one_computer_come_to_the_other_one() {
    let shared = tempfile::tempdir().unwrap();
    let host = repository(shared.path());
    let pc = Both::new("pc", Some(&host)).await;
    let shop = pc.put_in(SECRET);
    pc.window(Request::Words { words: words() });
    pc.is_together().await;

    let laptop = Both::new("laptop", Some(&host)).await;
    laptop
        .until(|travel| matches!(travel, Travel::Found { .. }))
        .await;
    laptop.window(Request::Words { words: words() });
    laptop.is_together().await;
    assert_eq!(laptop.titles(), ["Shop"]);
    let shown = apart(|| show(&laptop.keys, &shop, "password").unwrap());
    assert_eq!(shown, SECRET);

    // The window of the PC opens, and the laptop is there.
    pc.window(Request::Look);
    let (feed, keys) = (pc.feed.clone(), pc.keys.clone());
    let waits = tokio::task::spawn_blocking(move || {
        loop {
            let Ok(Reply::Computers { list, .. }) = ask(&keys, Role::Window, Request::Computers)
            else {
                panic!("it is open");
            };
            if list.len() == 2 {
                break list;
            }
            feed.next().expect("the service still talks");
        }
    });
    let list = in_time(waits).await.unwrap();
    assert_eq!(list[0].name, "laptop");
    pc.is_together().await;

    // Nothing in the repository, in the profile or in a log says what it is.
    for both in [&pc, &laptop] {
        both.pc.never_shows(SECRET);
        assert!(
            both.computer
                .git(&["log", "--all", "--format=%s"])
                .is_empty()
        );
    }
    let all = git(&host, &["log", "--format=%an %s %b", "refs/doma/keys"]);
    assert!(
        all.lines().all(|line| line.trim() == "Doma Keys Keys"),
        "{all}"
    );
    assert_eq!(
        git(&host, &["branch", "--all"]),
        "",
        "nobody takes it for a profile"
    );
}

/// Somebody opens the window right after a change.
#[tokio::test]
async fn a_look_also_sends_what_is_new_here() {
    let shared = tempfile::tempdir().unwrap();
    let host = repository(shared.path());
    let pc = Both::new("pc", Some(&host)).await;
    pc.window(Request::Words { words: words() });
    pc.is_together().await;
    pc.put_in(SECRET);
    let waits = |travel: Travel| matches!(travel, Travel::Together { waits: true, .. });
    assert!(waits(pc.keys.status().travel));
    pc.window(Request::Look);
    pc.is_together().await;
    let sets = git(&host, &["rev-list", "--count", "refs/doma/keys"]);
    assert_eq!(sets.trim(), "2");
}

#[tokio::test]
async fn doma_keys_hears_why_nothing_leaves() {
    let alone = Both::new("pc", None).await;
    alone.window(Request::Words { words: words() });
    let only_here = |why| move |travel: &Travel| *travel == Travel::OnlyHere { why };
    alone.until(only_here(Why::NoRepository)).await;
    // The owner enters an address, and it goes there by itself.
    let shared = tempfile::tempdir().unwrap();
    let missing = shared.path().join("keys.git");
    let address = missing.display();
    let text = format!("{PROFILE}\n[git]\nprivate = \"file://{address}\"\n");
    alone.computer.write(".config/doma/doma.toml", text);
    alone.until(only_here(Why::MayNotSend)).await;
    let host = repository(shared.path());
    alone.window(Request::Look);
    alone.is_together().await;
    assert_eq!(
        git(&host, &["rev-list", "--count", "refs/doma/keys"]).trim(),
        "1"
    );
}

/// The service of Doma Keys is replaced, as after an update. The carrier finds the next one.
#[tokio::test]
async fn it_goes_on_without_doma_keys() {
    let mut computer = Computer::empty().await;
    computer.keys = Some(computer.outside("nobody"));
    computer.write(".config/doma/doma.toml", PROFILE);
    computer.start().await;
    let status = in_time(computer.proxy().await.status()).await;
    assert!(status.is_ok(), "{status:?}");
}
