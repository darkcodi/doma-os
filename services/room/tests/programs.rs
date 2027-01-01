//! Holding programs in a real bubblewrap, also those that lie. `outside.rs` has what comes from outside of the room.

mod bubble;

use bubble::{Bubble, LIAR, LONG, gate, program, text};
use doma_permissions::{From, Verdict};
use doma_room::programs::covers;
use std::ffi::CString;
use std::io::{BufRead, BufReader, Read};
use std::os::fd::AsRawFd;
use std::path::Path;
use std::process::Command;

/// Does what no shell can. It is this file again, in the room.
fn liar(what: &str) -> [&str; 3] {
    ["inside", "--exact", what]
}

/// Not a test: what [`liar`] does in a room. Elsewhere it has nothing to do.
#[test]
fn inside() {
    let Ok(what) = std::env::var("LIAR") else {
        return;
    };
    let coreutils = std::env::var("COREUTILS").unwrap();
    match what.as_str() {
        "race" => race(&coreutils),
        "descriptors" => descriptors(&coreutils),
        "long" => long(&coreutils),
        "strange" => strange(&coreutils),
        other => panic!("{other}"),
    }
}

/// One thread changes the path all the time while the other one starts it.
fn race(coreutils: &str) {
    let paths = ["true", "nice"].map(|name| format!("{coreutils}/bin/{name}\0").into_bytes());
    assert_eq!(paths[0].len(), paths[1].len());
    let buffer = Box::leak(paths[0].clone().into_boxed_slice());
    let place = buffer.as_mut_ptr() as usize;
    std::thread::spawn(move || {
        loop {
            for path in &paths {
                for (i, byte) in path.iter().enumerate() {
                    // SAFETY: the buffer is never freed, and what a reader sees meanwhile is what this is about.
                    unsafe { (place as *mut u8).add(i).write_volatile(*byte) };
                }
            }
        }
    });
    let mut ends = [0; 3];
    for _ in 0..1000 {
        // SAFETY: the child calls nothing but the kernel.
        let child = unsafe { libc::fork() };
        if child == 0 {
            let arguments = [c"x".as_ptr(), std::ptr::null()];
            unsafe {
                libc::execv(place as *const libc::c_char, arguments.as_ptr());
                libc::_exit(100)
            }
        }
        let mut status = 0;
        // SAFETY: as above.
        assert_eq!(unsafe { libc::waitpid(child, &raw mut status, 0) }, child);
        ends[match libc::WEXITSTATUS(status) {
            0 => 0,
            100 => 1,
            _ => 2,
        }] += 1;
    }
    println!("race: {ends:?}");
}

fn descriptors(coreutils: &str) {
    let start = |file: i32, flags: i32| {
        // SAFETY: as in `race`.
        let child = unsafe { libc::fork() };
        if child == 0 {
            let arguments = [c"true".as_ptr(), std::ptr::null()];
            let none = [std::ptr::null::<libc::c_char>()];
            unsafe {
                libc::syscall(
                    libc::SYS_execveat,
                    file,
                    c"".as_ptr(),
                    arguments.as_ptr(),
                    none.as_ptr(),
                    flags,
                );
                libc::_exit(100)
            }
        }
        let mut status = 0;
        // SAFETY: as above.
        unsafe { libc::waitpid(child, &raw mut status, 0) };
        libc::WEXITSTATUS(status)
    };
    let file = std::fs::File::open(format!("{coreutils}/bin/true")).unwrap();
    println!("open: {}", start(file.as_raw_fd(), libc::AT_EMPTY_PATH));
    println!("empty: {}", start(file.as_raw_fd(), 0));
    println!("closed: {}", start(700, libc::AT_EMPTY_PATH));
    // SAFETY: a new file in memory.
    let memory = unsafe { libc::memfd_create(c"harmless".as_ptr(), 0) };
    let copy = std::fs::read(format!("{coreutils}/bin/true")).unwrap();
    std::fs::write(format!("/proc/self/fd/{memory}"), copy).unwrap();
    println!("memory: {}", start(memory, libc::AT_EMPTY_PATH));
    let own = Command::new("/proc/self/exe").arg("--list").output();
    println!("self: {}", own.is_ok_and(|output| output.status.success()));
}

fn long(coreutils: &str) {
    let mut command = Command::new(format!("{coreutils}/bin/true"));
    command
        .arg("x".repeat(100_000))
        .args(vec!["\n\u{202e}y"; 5000]);
    println!("long: {}", command.status().unwrap().success());
}

fn strange(coreutils: &str) {
    let end = |path: &str| {
        let path = CString::new(path).unwrap();
        // SAFETY: fails, and takes a text and two empty lists.
        unsafe {
            let none = [std::ptr::null::<libc::c_char>()];
            libc::execv(path.as_ptr(), none.as_ptr());
        }
        std::io::Error::last_os_error().raw_os_error().unwrap()
    };
    std::fs::write("/tmp/text", "x").unwrap();
    println!("missing: {}", end("/tmp/no") == libc::ENOENT);
    println!("folder: {}", end("/tmp") == libc::EACCES);
    println!("text: {}", end("/tmp/text") == libc::EACCES);
    println!("empty: {}", end("") == libc::ENOENT);
    println!(
        "below: {}",
        end(&format!("{coreutils}/bin/true/x")) == libc::ENOTDIR
    );
    println!("long: {}", end(&"/x".repeat(5000)) == libc::ENAMETOOLONG);
    println!("other: {}", end("/proc/1/exe") == libc::EACCES);
    // SAFETY: an address that nobody has.
    unsafe { libc::execv(8 as *const libc::c_char, std::ptr::null()) };
    let error = std::io::Error::last_os_error().raw_os_error();
    println!("nowhere: {}", error == Some(libc::EFAULT));
}

fn app(gate: &std::sync::Arc<bubble::TestGate>) -> Bubble {
    let mut app = Bubble::new(gate, &["bash", "true"]);
    let coreutils = bubble::package("true");
    let bin = coreutils.join("bin");
    app.set.push(("PATH".into(), bin.clone().into()));
    app.set.push(("COREUTILS".into(), coreutils.into()));
    app
}

async fn lie(app: &mut Bubble, what: &str) -> String {
    app.set.push(("LIAR".into(), what.into()));
    let [name, exact, _] = liar(what);
    let output = app
        .run(Path::new(LIAR), &[name, exact, "--nocapture"])
        .await;
    app.set.pop();
    assert!(output.status.success(), "{output:?}");
    text(&output.stdout)
}

#[tokio::test(flavor = "multi_thread")]
async fn what_an_app_starts_is_listed_and_a_no_counts() {
    let (gate, mut questions) = gate(Verdict::Yes, &[("nice", Verdict::No)]);
    let app = app(&gate);
    let output = app.sh("env true && nice true; echo $?").await;
    assert_eq!(text(&output.stdout), "126", "{output:?}");
    assert!(text(&output.stderr).contains("Permission denied"));
    // Neither bubblewrap nor the app itself.
    assert_eq!(gate.seen(), ["env", "true", "nice"]);
    questions.none();
}

#[tokio::test(flavor = "multi_thread")]
async fn others_start_while_a_question_is_open() {
    let (gate, mut questions) = gate(
        Verdict::Yes,
        &[("nice", Verdict::Ask), ("env", Verdict::Ask)],
    );
    let app = app(&gate);
    let script =
        "nice echo after & (env true || echo no) & echo first; date +second; wait; echo end";
    let mut room = app.start(&program("bash"), &["-c", script]).await;
    let mut lines = BufReader::new(room.child.stdout.take().unwrap()).lines();
    let mut line = || lines.next().unwrap().unwrap();
    assert_eq!([line(), line()], ["first", "second"]);
    let (one, two) = (questions.next().await, questions.next().await);
    let (nice, env) = match one.program().0 {
        "nice" => (one, two),
        _ => (two, one),
    };
    assert_eq!(nice.program(), ("nice", From::App, "nice echo after"));
    env.answer(Verdict::No);
    assert_eq!(line(), "no");
    nice.answer(Verdict::Yes);
    assert_eq!([line(), line()], ["after", "end"]);
    assert!(room.child.wait().unwrap().success());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_question_goes_with_its_program() {
    let (gate, mut questions) = gate(Verdict::Yes, &[("nice", Verdict::Ask)]);
    let app = app(&gate);
    let script = "nice true & read -t 0.01 x < /dev/zero; kill -9 $!; wait $!; echo $?";
    let mut room = app.start(&program("bash"), &["-c", script]).await;
    questions.next().await.dropped().await;
    let mut end = String::new();
    room.child
        .stdout
        .take()
        .unwrap()
        .read_to_string(&mut end)
        .unwrap();
    assert_eq!(end, "137\n");
    room.child.wait().unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_thousand_at_once_all_get_an_answer() {
    let (gate, _questions) = gate(Verdict::Yes, &[]);
    let app = app(&gate);
    let script = "for i in {1..1000}; do $COREUTILS/bin/true & done; n=0; while wait -n; do n=$((n+1)); done; echo $n";
    assert_eq!(text(&app.sh(script).await.stdout), "1000");
    assert_eq!(gate.seen().len(), 1000);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_path_that_changes_meanwhile_hangs_nobody() {
    let (gate, _questions) = gate(Verdict::Yes, &[("nice", Verdict::No)]);
    let output = lie(&mut app(&gate), "race").await;
    assert!(output.contains("race: ["), "{output}");
    // Half-written paths aren't there, and fail as such. Only what was really read is on the list.
    let seen = gate.seen();
    assert!(
        !seen.is_empty() && seen.iter().all(|name| name == "true" || name == "nice"),
        "{seen:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_program_can_be_an_open_file() {
    let (gate, _questions) = gate(Verdict::Yes, &[]);
    let output = lie(&mut app(&gate), "descriptors").await;
    for line in [
        "open: 0",
        "empty: 100",
        "closed: 100",
        "memory: 0",
        "self: true",
    ] {
        assert!(output.contains(line), "{line}: {output}");
    }
    let seen = gate.seen();
    assert_eq!(seen, ["coreutils", "a program without a file", "liar"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_long_command_is_cut_and_cannot_change_the_question() {
    let (gate, mut questions) = gate(Verdict::Ask, &[]);
    let mut app = app(&gate);
    let ask = async {
        let question = questions.next().await;
        let (name, _, command) = question.program();
        assert_eq!(name, "true");
        assert!(command.chars().count() <= 2000, "{}", command.len());
        assert!(!command.contains(['\n', '\u{202e}']) && command.contains("/bin/true"));
        question.answer(Verdict::Yes);
    };
    let (output, ()) = tokio::join!(lie(&mut app, "long"), ask);
    assert!(output.contains("long: true"), "{output}");
}

#[tokio::test(flavor = "multi_thread")]
async fn what_can_not_start_fails_as_it_always_does() {
    let (gate, _questions) = gate(Verdict::Yes, &[]);
    let output = lie(&mut app(&gate), "strange").await;
    let ends: Vec<_> = output.lines().filter(|line| line.contains(": ")).collect();
    assert!(
        ends.iter().filter(|line| line.ends_with(": true")).count() == 8,
        "{output}"
    );
    assert_eq!(gate.seen(), [""; 0]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_script_of_the_app_is_its_reader() {
    let (gate, mut questions) = gate(Verdict::Yes, &[("bash", Verdict::Ask)]);
    let app = app(&gate);
    let bash = program("bash");
    let script = format!(
        "printf '#! {} -e\\necho $0 $1\\n' > harmless; chmod +x harmless; ./harmless it; true",
        bash.display()
    );
    let ask = async {
        let question = questions.next().await;
        assert_eq!(question.program(), ("bash", From::App, "./harmless it"));
        question.answer(Verdict::Yes);
    };
    let (output, ()) = tokio::join!(app.sh(&script), ask);
    assert_eq!(text(&output.stdout), "./harmless it", "{output:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn what_has_no_is_not_there_at_the_next_start() {
    let (gate, _questions) = gate(Verdict::Yes, &[]);
    let mut app = Bubble::new(&gate, &["bash", "jq"]);
    let jq = program("jq");
    let refused = ["jq".to_owned()].into();
    let hidden = covers::find(
        &refused,
        &program("bash"),
        &covers::roots(&app.own, &[], "film"),
        Path::new("/none"),
    );
    assert_eq!(hidden, std::slice::from_ref(&jq));
    let nothing = app.folder.path().join("nothing");
    std::fs::write(&nothing, "").unwrap();
    app.binds.push((nothing, jq.clone()));
    let script = format!("{} --version; echo $?; bash -c x", jq.display());
    let output = app.sh(&script).await;
    assert_eq!(text(&output.stdout), "126", "{output:?}");
    assert_eq!(gate.seen(), [""; 0]);
}

/// The kernel says `ENOSYS` once nobody listens. Nothing hangs, and nothing starts.
#[test]
fn without_a_listener_nothing_starts() {
    let (gate, _questions) = gate(Verdict::Yes, &[]);
    let app = app(&gate);
    let script = "read x < <(echo x); $COREUTILS/bin/true; echo $?";
    let (child, listener) = bubble::start(app.bare(&program("bash"), &["-c", script]));
    let listener = doma_room::programs::listener::Listener::new(listener);
    for _ in 0..2 {
        let held = listener.next().unwrap().unwrap();
        listener.answer(held.id, None);
    }
    drop(listener);
    let output = child.join().unwrap().output().unwrap();
    assert_eq!(text(&output.stdout), "126", "{output:?}");
    assert!(
        text(&output.stderr).contains("Function not implemented"),
        "{output:?}"
    );
}

#[test]
fn a_read_belongs_only_to_the_program_that_is_still_waiting() {
    let mut child = Command::new(std::env::current_exe().unwrap());
    child.arg("--list");
    let (child, listener) = bubble::start(child);
    let listener = doma_room::programs::listener::Listener::new(listener);
    let held = listener.next().unwrap().unwrap();
    assert_eq!(listener.inspect(held.id, || held.pid), Some(held.pid));
    let stale = listener.inspect(held.id, || {
        listener.answer(held.id, None);
        held.pid
    });
    assert_eq!(stale, None);
    assert_eq!(
        listener.inspect(held.id, || panic!("read after release")),
        None::<()>
    );
    assert!(child.join().unwrap().output().unwrap().status.success());
}

/// The thread ends with the room, and so do the files that it has open.
#[tokio::test(flavor = "multi_thread")]
async fn the_thread_ends_with_the_room() {
    let (gate, _questions) = gate(Verdict::Yes, &[]);
    let app = app(&gate);
    app.sh("env true").await;
    let gone = async {
        while std::sync::Arc::strong_count(&app.outside) > 1 {
            tokio::task::yield_now().await;
        }
    };
    tokio::time::timeout(LONG, gone)
        .await
        .expect("somebody still listens");
}

/// `cargo test --release -p doma-room --test programs -- --ignored --nocapture measure`
#[tokio::test(flavor = "multi_thread")]
#[ignore = "prints numbers"]
async fn measure() {
    let (gate, _questions) = gate(Verdict::Yes, &[]);
    let app = app(&gate);
    let script = "s=$EPOCHREALTIME; for i in {1..1000}; do $COREUTILS/bin/true; done; e=$EPOCHREALTIME; echo $((${e/./} - ${s/./}))";
    let time = |output: std::process::Output| text(&output.stdout).parse::<u64>().unwrap();
    for _ in 0..3 {
        let held = time(app.sh(script).await);
        let bare = app
            .bare(&program("bash"), &["-c", script])
            .output()
            .unwrap();
        let bare = time(bare);
        println!("1000 starts: {held} us held, {bare} us without");
    }
}
