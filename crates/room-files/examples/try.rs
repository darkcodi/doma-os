//! Runs a command that sees its home folder through a gate, without a room around it.
//!
//!   try HOME OWN SECONDS ANSWER [PATH=MAY]... -- PROGRAM [ARGS]...
//!
//! HOME is a folder that stands in for the owner's, OWN the app's own. After SECONDS, every question gets the ANSWER, `no`, `read` or
//! `change`, and it counts from then on. A PATH that has an answer already is like `~/Documents=change`. Each question is printed.

use doma_permissions::{App, Asking, Everywhere, FileRule, Gate, May, Request, Verdict};
use doma_room_files::Folders;
use rustix::thread::UnshareFlags;
use std::ffi::CStr;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

struct Owner {
    app: Arc<Mutex<App>>,
    seconds: u64,
    may: May,
    begin: Instant,
}

impl Gate for Owner {
    fn look(&self, request: &Request) -> Verdict {
        let app = self.app.lock().unwrap();
        app.verdict(&Everywhere::default(), request)
    }

    fn ask(&self, request: Request) -> Asking {
        let (app, seconds, may) = (self.app.clone(), self.seconds, self.may);
        eprintln!("[{:6.2}] {request:?}", self.begin.elapsed().as_secs_f32());
        Box::pin(async move {
            tokio::time::sleep(Duration::from_secs(seconds)).await;
            let Request::File {
                path,
                is_folder,
                change,
            } = &request
            else {
                return Verdict::No;
            };
            let mut app = app.lock().unwrap();
            app.files.push(rule(path, may, *is_folder));
            match may {
                May::ReadAndChange => Verdict::Yes,
                May::Read if !change => Verdict::Yes,
                _ => Verdict::No,
            }
        })
    }

    fn closed_inside(&self, folder: &str) -> Option<bool> {
        let app = self.app.lock().unwrap();
        Some(app.has_closed_inside(&Everywhere::default(), folder))
    }
}

fn rule(path: &str, may: May, is_folder: bool) -> FileRule {
    FileRule {
        path: path.into(),
        may,
        is_folder,
        last_used: None,
        until_closed: false,
    }
}

fn may(word: &str) -> May {
    match word {
        "read" => May::Read,
        "change" => May::ReadAndChange,
        "empty" => May::EmptyFolder,
        _ => May::No,
    }
}

fn main() -> std::io::Result<()> {
    let all: Vec<String> = std::env::args().skip(1).collect();
    let end = all.iter().position(|a| a == "--").expect("no --");
    let (options, command) = (&all[..end], &all[end + 1..]);
    let [home, own, seconds, answer, rules @ ..] = options else {
        panic!("too little");
    };
    let mut app = App::default();
    for line in rules {
        let (path, word) = line.split_once('=').expect("no =");
        app.files.push(rule(path, may(word), true));
    }

    // Before there is a second thread.
    let (uid, gid) = (rustix::process::getuid(), rustix::process::getgid());
    // SAFETY: nothing here depends on the namespaces, and this is the only thread.
    unsafe { rustix::thread::unshare_unsafe(UnshareFlags::NEWUSER | UnshareFlags::NEWNS)? };
    std::fs::write("/proc/self/setgroups", "deny")?;
    std::fs::write("/proc/self/uid_map", format!("{uid} {uid} 1"))?;
    std::fs::write("/proc/self/gid_map", format!("{gid} {gid} 1"))?;
    let none: Option<&CStr> = None;
    let private =
        rustix::mount::MountPropagationFlags::PRIVATE | rustix::mount::MountPropagationFlags::REC;
    rustix::mount::mount_change("/", private)?;

    let home = PathBuf::from(home).canonicalize()?;
    let at = Path::new(own).join("../at");
    std::fs::create_dir_all(&at)?;
    let folders = Folders {
        home: home.clone(),
        own: own.into(),
        others: vec![],
    };
    let gate = Arc::new(Owner {
        app: Arc::new(Mutex::new(app)),
        seconds: seconds.parse().expect("no number"),
        may: may(answer),
        begin: Instant::now(),
    });
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let handle = runtime.handle().clone();
    std::thread::spawn(move || runtime.block_on(std::future::pending::<()>()));
    let _inside = handle.enter();
    let fuse = doma_room_files::mount(&at)?;
    let _served = doma_room_files::serve(fuse, folders.clone(), gate, Everywhere::default())?;
    for (from, to) in folders.places(&at) {
        rustix::mount::mount(from, to, "", rustix::mount::MountFlags::BIND, none)?;
    }
    let status = Command::new(&command[0])
        .args(&command[1..])
        .env("HOME", &home)
        .env("XDG_CONFIG_HOME", home.join(".config"))
        .env("XDG_CACHE_HOME", home.join(".cache"))
        .env("XDG_DATA_HOME", home.join(".local/share"))
        .current_dir(&home)
        .status()?;
    println!("{status}");
    Ok(())
}
