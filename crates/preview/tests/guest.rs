//! A real machine with a real kernel in it. Its system is a single script, `guest/init.sh`, put together from programs
//! of the computer that runs this test.
//!
//! It needs KVM, QEMU, virtiofsd, bubblewrap, passt, and a readable kernel with its modules. Where one of them is
//! missing, the test says so and passes. With `DOMA_TEST_GUEST=1` it fails instead. Some distributions put the display
//! on a socket into a package of its own, such as `qemu-ui-dbus`.

use doma_preview::*;
use doma_profile::FileRule;
use std::collections::BTreeSet;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::{PermissionsExt, symlink};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

const SOON: Duration = Duration::from_secs(60);
const PROGRAMS: &[&str] = &[
    "bash", "cat", "grep", "head", "insmod", "ls", "mkdir", "mount", "setpriv", "sleep", "stat",
    "wc",
];
const MODULES: &[&str] = &[
    "virtiofs",
    "virtio_net",
    "virtio-gpu",
    "virtio_snd",
    "pvpanic-mmio",
];

/// What is in the files that the preview may read, and in those it may not. `guest/init.sh` looks for both.
const OPEN: &str = "shown-to-everyone\n";
const PRIVATE: &str = "kept-to-yourself\n";

/// The output of a program, or why there is none.
fn output(program: &str, arguments: &[&str]) -> Result<String, String> {
    let finished = Command::new(program)
        .args(arguments)
        .output()
        .map_err(|error| format!("{program}: {error}"))?;
    match finished.status.success() {
        true => Ok(String::from_utf8_lossy(&finished.stdout).into_owned()),
        false => Err(format!("{program} {arguments:?} failed")),
    }
}

/// Adds the file of a kernel module, after those of the modules it needs.
fn add_module(name: &str, files: &mut Vec<String>) -> Result<(), String> {
    let ask = |what| {
        output("modinfo", &["-F", what, name])
            .or_else(|_| output("/usr/sbin/modinfo", &["-F", what, name]))
    };
    for needed in ask("depends")?
        .trim()
        .split(',')
        .filter(|name| !name.is_empty())
    {
        add_module(needed, files)?;
    }
    let file = ask("filename")?.trim().to_owned();
    if file.starts_with('/') && !files.contains(&file) {
        files.push(file);
    }
    Ok(())
}

/// Puts the system together in this folder, as Nix would.
fn build(system: &Path) -> Result<(), String> {
    let failed = |error: std::io::Error| error.to_string();
    let release = output("uname", &["-r"])?;
    let kernel = Path::new("/lib/modules")
        .join(release.trim())
        .join("vmlinuz");
    std::fs::File::open(&kernel).map_err(|error| format!("{}: {error}", kernel.display()))?;

    let root = tempfile::tempdir().map_err(failed)?;
    let root = root.path();
    for folder in ["bin", "lib64", "proc", "sys", "dev", "modules"] {
        std::fs::create_dir(root.join(folder)).map_err(failed)?;
    }
    let mut libraries = BTreeSet::new();
    for name in PROGRAMS {
        let path = output("sh", &["-c", &format!("command -v {name}")])?;
        let path = std::fs::canonicalize(path.trim()).map_err(failed)?;
        std::fs::copy(&path, root.join("bin").join(name)).map_err(failed)?;
        let needs = output("ldd", &[&path.to_string_lossy()])?;
        let needs = needs
            .split_whitespace()
            .filter(|word| word.starts_with('/'));
        libraries.extend(needs.map(PathBuf::from));
    }
    for library in libraries {
        let name = library.file_name().unwrap_or_default();
        std::fs::copy(&library, root.join("lib64").join(name)).map_err(failed)?;
    }
    let mut modules = Vec::new();
    for module in MODULES {
        add_module(module, &mut modules)?;
    }
    for (number, module) in modules.iter().enumerate() {
        let to = root.join(format!("modules/{number:03}.ko"));
        let unpack = match module.rsplit('.').next() {
            Some("xz") => "xz -dc",
            Some("zst") => "zstd -dc",
            _ => "cat",
        };
        output(
            "sh",
            &["-c", &format!("{unpack} '{module}' > '{}'", to.display())],
        )?;
    }
    let init = root.join("init");
    std::fs::write(&init, include_str!("guest/init.sh")).map_err(failed)?;
    std::fs::set_permissions(&init, std::fs::Permissions::from_mode(0o755)).map_err(failed)?;
    let pack = format!(
        "cd '{}' && find . | cpio -o -H newc --quiet > '{}'",
        root.display(),
        system.join("initrd").display()
    );
    output("sh", &["-c", &pack])?;

    symlink(kernel, system.join("kernel")).map_err(failed)?;
    std::fs::write(system.join("init"), "").map_err(failed)?;
    std::fs::write(system.join("kernel-params"), "loglevel=4").map_err(failed)?;
    Ok(())
}

fn put(folder: &Path, path: &str, text: &str) {
    let path = folder.join(path);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

/// What a preview is given on most computers would be too much for a test.
fn options() -> Options {
    Options {
        display: Display::None,
        graphics: Graphics::Software,
        sound: false,
        memory: 1024,
        processors: 2,
        screen: true,
        patience: SOON,
        ..Options::default()
    }
}

/// A running machine, once the system in it has written its report.
fn start(
    folder: &Path,
    places: &Places,
    options: Options,
) -> (Preview, Receiver<News>, UnixStream) {
    let (home, store) = (folder.join("home"), folder.join("store"));
    let rule = |include, encrypted| FileRule { include, encrypted };
    let rules = [
        ("~/film".to_owned(), rule(true, false)),
        ("~/film/deal.pdf".to_owned(), rule(false, false)),
        ("~/film/credentials".to_owned(), rule(true, true)),
    ];
    let system = store.join("aaa-system");
    let request = Request {
        snapshot: "sha256-1".into(),
        title: "A test".into(),
        system: System::new(&system, [system.clone(), store.join("bbb-tool")]).unwrap(),
        home: &home,
        yours: Yours::look(&home, &rules.into(), &[]).unwrap(),
        seen: Vec::new(),
        author: None,
        options,
    };
    let (news, inbox) = channel();
    let preview = Preview::start(places, &Programs::default(), request, move |event| {
        _ = news.send(event);
    })
    .unwrap();
    let port = UnixStream::connect(preview.screen().unwrap()).unwrap();
    port.set_read_timeout(Some(SOON)).unwrap();
    let mut line = String::new();
    BufReader::new(&port).read_line(&mut line).unwrap();
    assert_eq!(line.trim(), "ready");
    (preview, inbox, port)
}

fn end(inbox: &Receiver<News>) -> Ended {
    match inbox.recv_timeout(SOON).unwrap() {
        News::Ended(ended) => ended,
        other => panic!("{other:?}"),
    }
}

/// One machine after the other, because each takes a lot of memory.
#[test]
fn a_real_machine() {
    let folder = tempfile::Builder::new().prefix("p").tempdir().unwrap();
    let folder = &folder.path().canonicalize().unwrap();
    let store = folder.join("store");
    std::fs::create_dir_all(store.join("aaa-system")).unwrap();
    let programs = Programs::default();
    let there = [
        &programs.qemu,
        &programs.virtiofsd,
        &programs.bwrap,
        &programs.passt,
    ]
    .iter()
    .try_for_each(|program| {
        let asked = Command::new(program)
            .arg("--version")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        asked
            .map(drop)
            .map_err(|error| format!("{}: {error}", program.display()))
    });
    let kvm = std::fs::File::options()
        .read(true)
        .write(true)
        .open("/dev/kvm");
    let ready = there
        .and(kvm.map(drop).map_err(|error| format!("/dev/kvm: {error}")))
        .and_then(|()| build(&store.join("aaa-system")));
    if let Err(why) = ready {
        assert!(std::env::var_os("DOMA_TEST_GUEST").is_none(), "{why}");
        eprintln!("NOT TESTED: a real machine can't run here. {why}");
        return;
    }

    // What the owner has, included and not.
    put(&store, "bbb-tool/tool", OPEN);
    put(&store, "ccc-project/source.rs", PRIVATE);
    let home = folder.join("home");
    put(&home, "film/script.txt", OPEN);
    put(&home, "film/deal.pdf", PRIVATE);
    put(&home, "film/credentials", PRIVATE);
    put(&home, "film/.git/objects/contract", PRIVATE);
    put(&home, "unlisted.txt", PRIVATE);
    put(&home, ".ssh/id_ed25519", PRIVATE);
    put(&home, ".local/state/doma/key", PRIVATE);
    symlink("../.ssh/id_ed25519", home.join("film/link")).unwrap();
    let places = Places::new(&folder.join("state"), &folder.join("run"));

    // Look at it from the inside, then press the power button.
    let (preview, _, _port) = start(folder, &places, options());
    let kept = preview.kept().clone();
    let report = std::fs::read_to_string(kept.home().join("report")).unwrap();
    println!("{report}");
    let says = |line: &str| assert!(report.lines().any(|l| l == line), "{line} in\n{report}");
    says("store: aaa-system, bbb-tool");
    says("store belongs to: 0:0");
    says("home belongs to: 1000:100");
    says("private: ");
    says("open: 2");
    says("graphics: 1440x900");
    says("network: eth0, lo");
    assert!(report.contains("VirtIO SoundCard"), "{report}");
    for port in ["com.redhat.spice.0", "os.doma.screen"] {
        assert!(report.contains(port), "{port} in\n{report}");
    }
    assert!(!report.contains("writable"), "{report}");
    let ended = preview.close();
    assert_eq!(ended.how, End::Closed, "{}", ended.said);

    // Everything that was made inside is here, and belongs to the owner.
    let made = kept.made_or_changed().unwrap();
    let paths: Vec<&str> = made.iter().map(|made| made.path.as_str()).collect();
    let expected = [
        "~/Pictures/sketch.png",
        "~/Your files/film/script.txt",
        "~/report",
        "~/root.txt",
    ];
    assert_eq!(paths, expected);
    let taken = kept.take(&home, &paths).unwrap();
    let is_now: Vec<&str> = taken.iter().map(|taken| taken.is_now.as_str()).collect();
    assert_eq!(
        is_now[..2],
        ["~/Pictures/sketch.png", "~/film/script (from preview).txt"]
    );
    let read = |path: &str| std::fs::read_to_string(home.join(path)).unwrap();
    assert_eq!(read("film/script.txt"), OPEN);
    assert_eq!(
        read("film/script (from preview).txt"),
        format!("{OPEN}second draft\n")
    );
    assert_eq!(read("root.txt"), "from root\n");
    kept.discard().unwrap();
    assert_eq!(std::fs::read_dir(&places.previews).unwrap().count(), 0);

    // Somebody turns it off from inside.
    let (preview, inbox, mut port) = start(folder, &places, options());
    writeln!(port, "off").unwrap();
    let ended = end(&inbox);
    assert_eq!(ended.how, End::TurnedOff, "{}", ended.said);
    let kept = preview.kept().clone();
    drop(preview);
    kept.discard().unwrap();

    // Its kernel gives up. The files are still there, for whoever comes next.
    let (preview, inbox, mut port) = start(folder, &places, options());
    writeln!(port, "panic").unwrap();
    let ended = end(&inbox);
    let sentence = "The system in the preview has stopped working.";
    assert_eq!(ended.how, End::Crashed(sentence.into()), "{}", ended.said);
    assert!(ended.said.contains("Kernel panic"), "{}", ended.said);
    drop(preview);
    let found = leftovers(&places).unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].made_or_changed().unwrap().len(), 4);
    drop(found);

    // As the owner gets it: with the graphics card and sound of this computer, and a window that connects.
    let displays = output(&programs.qemu.to_string_lossy(), &["-display", "help"]).unwrap();
    if !displays.lines().any(|line| line == "dbus") {
        assert!(std::env::var_os("DOMA_TEST_GUEST").is_none(), "{displays}");
        eprintln!("NOT TESTED: this QEMU can't show anything on a socket.");
        return;
    }
    let everything = Options {
        display: Display::Socket,
        graphics: Graphics::Auto,
        sound: true,
        ..options()
    };
    let (preview, _, _port) = start(folder, &places, everything);
    println!("{:?}", preview.facts());
    let window = UnixStream::connect(preview.display().unwrap()).unwrap();
    window.set_read_timeout(Some(SOON)).unwrap();
    let me = rustix::process::getuid().as_raw().to_string();
    let me: String = me.bytes().map(|digit| format!("{digit:02x}")).collect();
    (&window)
        .write_all(format!("\0AUTH EXTERNAL {me}\r\n").as_bytes())
        .unwrap();
    let mut answer = String::new();
    BufReader::new(&window).read_line(&mut answer).unwrap();
    assert!(answer.starts_with("OK "), "{answer}");
    let ended = preview.close();
    assert_eq!(ended.how, End::Closed, "{}", ended.said);
}
