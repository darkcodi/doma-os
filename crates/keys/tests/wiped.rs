//! A value leaves no copy behind in memory that is given back, on neither side of the socket.

use doma_keys::fake::Fake;
use doma_keys::{Client, NewEntry, Reason, Role, Secret, field};
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

/// The value, and the same in Base64 with a part that every position in a longer text has.
const VALUE: &str = "made-up/value/that/nobody/else/has/0123456789";
const IN_BASE64: &str = "bWFkZS11cC92YWx1ZS90aGF0L25vYm9keS9lbHNl";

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
            let has = |what: &str| bytes.windows(20).any(|part| part == &what.as_bytes()[..20]);
            if has(VALUE) || has(IN_BASE64) {
                FOUND.fetch_add(1, Ordering::SeqCst);
            }
        }
        // SAFETY: the same call.
        unsafe { System.dealloc(place, layout) }
    }
}

#[global_allocator]
static MEMORY: Looks = Looks;

#[test]
fn nothing_of_a_value_stays_in_memory_that_is_given_back() {
    let keys = Fake::new();
    let id = keys.add(NewEntry::login(
        "npm",
        "npmjs.com",
        "sam",
        Secret::new(VALUE),
    ));
    let folder = tempfile::tempdir().unwrap();
    let socket = folder.path().join("owner");
    keys.serve(&socket, Role::Window).unwrap();
    let mut window = Client::at(&socket).unwrap();
    window.status().unwrap();

    LOOKS.store(true, Ordering::SeqCst);
    let shown = window.show(&id, field::PASSWORD, Reason::Show).unwrap();
    assert!(shown.reveal() == VALUE);
    drop(shown);
    let new = NewEntry::token("t", "from:t", "example.org", Secret::new(VALUE));
    window.keep(new, false).unwrap();
    // The other side has let go of its message once it answers the next one.
    window.status().unwrap();
    LOOKS.store(false, Ordering::SeqCst);
    assert_eq!(FOUND.load(Ordering::SeqCst), 0);

    // It finds one that nobody has wiped.
    LOOKS.store(true, Ordering::SeqCst);
    drop(String::from(VALUE));
    LOOKS.store(false, Ordering::SeqCst);
    assert_eq!(FOUND.load(Ordering::SeqCst), 1);
}
