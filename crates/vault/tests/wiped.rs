//! Nothing of an import stays behind in memory that is given back, and nothing of it is on the disk.

use doma_keys::{NewEntry, Secret, field};
use doma_vault::{InMemory, Vault};
use std::alloc::{GlobalAlloc, Layout, System};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

const VALUE: &str = "made-up/value/that/nobody/else/has/0123456789";

static LOOKS: AtomicBool = AtomicBool::new(false);
static FOUND: AtomicUsize = AtomicUsize::new(0);

struct Looks;

// SAFETY: it only passes on to the usual one, and reads memory that still belongs to whoever gives it back.
unsafe impl GlobalAlloc for Looks {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: the same call. With zeros, so that everything in there may be read later.
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn dealloc(&self, place: *mut u8, layout: Layout) {
        if LOOKS.load(Ordering::SeqCst) {
            // SAFETY: it is whole and has been written since `alloc`.
            let bytes = unsafe { std::slice::from_raw_parts(place, layout.size()) };
            if bytes
                .windows(20)
                .any(|part| part == &VALUE.as_bytes()[..20])
            {
                FOUND.fetch_add(1, Ordering::SeqCst);
            }
        }
        // SAFETY: the same call.
        unsafe { System.dealloc(place, layout) }
    }
}

#[global_allocator]
static MEMORY: Looks = Looks;

fn is_in(folder: &Path) -> bool {
    std::fs::read_dir(folder).unwrap().flatten().any(|file| {
        let path = file.path();
        match path.is_dir() {
            true => is_in(&path),
            false => {
                let text = std::fs::read(&path).unwrap();
                text.windows(20).any(|part| part == &VALUE.as_bytes()[..20])
            }
        }
    })
}

#[test]
#[ignore = "until the vault counts before it writes JSON, which package 7 brings"]
fn nothing_of_an_import_or_a_table_stays() {
    let folder = tempfile::tempdir().unwrap();
    let own = Arc::new(InMemory::default());
    let mut vault = Vault::new(&folder.path().join("set"), own, "pc").unwrap();
    let file = |more: &str| -> Vec<NewEntry> {
        let login = |number: usize| {
            let site = format!("https://s{number}.example");
            let mut login =
                NewEntry::login("s", &site, "sam", Secret::new(format!("{VALUE}{more}")))
                    .with(field::FROM, &format!("1password:{number}"));
            let earlier = Secret::new(format!("{VALUE}, earlier"));
            login.earlier = vec![(field::PASSWORD.into(), earlier, jiff::Timestamp::UNIX_EPOCH)];
            login
        };
        (0..30).map(login).collect()
    };
    let (first, second) = (file(""), file(", changed"));
    LOOKS.store(true, Ordering::SeqCst);
    vault.import(&first, 1_798_000_000_000).unwrap();
    drop(first);
    vault.import(&second, 1_798_000_000_001).unwrap();
    drop(second);
    let (table, _) = vault.as_table();
    assert!(table.contains(VALUE));
    drop(table);
    drop(vault);
    LOOKS.store(false, Ordering::SeqCst);
    assert_eq!(FOUND.load(Ordering::SeqCst), 0);
    assert!(!is_in(folder.path()));

    // It finds one that nobody has wiped.
    LOOKS.store(true, Ordering::SeqCst);
    drop(String::from(VALUE));
    LOOKS.store(false, Ordering::SeqCst);
    assert_eq!(FOUND.load(Ordering::SeqCst), 1);
}
