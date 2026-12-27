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
use std::time::{Duration, Instant};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

const SOON: Duration = Duration::from_secs(60);
const PROGRAMS: &[&str] = &[
    "bash", "cat", "grep", "head", "insmod", "ls", "mkdir", "mount", "od", "setpriv", "sleep",
    "stat", "tail", "wc",
];
const MODULES: &[&str] = &[
    "virtiofs",
    "virtio_net",
    "virtio-gpu",
    "virtio_input",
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

/// A machine that has just been turned on.
fn turn_on(folder: &Path, places: &Places, options: Options) -> (Preview, Receiver<News>) {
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
    (preview, inbox)
}

/// A conversation with the system inside, one line at a time.
struct Port(BufReader<UnixStream>);

impl Port {
    fn says(&mut self, expected: &str) {
        let mut line = String::new();
        self.0.read_line(&mut line).unwrap();
        assert_eq!(line.trim(), expected);
    }

    fn tell(&mut self, order: &str) {
        writeln!(self.0.get_mut(), "{order}").unwrap();
    }
}

/// A running machine, once the system in it has written its report.
fn start(folder: &Path, places: &Places, options: Options) -> (Preview, Receiver<News>, Port) {
    let (preview, inbox) = turn_on(folder, places, options);
    let port = UnixStream::connect(preview.screen().unwrap()).unwrap();
    port.set_read_timeout(Some(SOON)).unwrap();
    let mut port = Port(BufReader::new(port));
    port.says("ready");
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

    // Somebody restarts it from inside, and turns it off then.
    let (preview, inbox, mut port) = start(folder, &places, options());
    port.tell("restart");
    port.says("ready");
    port.tell("off");
    let ended = end(&inbox);
    assert_eq!(ended.how, End::TurnedOff, "{}", ended.said);
    let kept = preview.kept().clone();
    drop(preview);
    kept.discard().unwrap();

    // Its kernel gives up. The files are still there, for whoever comes next.
    let (preview, inbox, mut port) = start(folder, &places, options());
    port.tell("panic");
    let ended = end(&inbox);
    let sentence = "The system in the preview has stopped working.";
    assert_eq!(ended.how, End::Crashed(sentence.into()), "{}", ended.said);
    assert!(ended.said.contains("Kernel panic"), "{}", ended.said);
    drop(preview);
    let found = leftovers(&places).unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].made_or_changed().unwrap().len(), 4);
    drop(found);

    // As the owner gets it: with the sound of this computer, and a window that connects.
    let displays = output(&programs.qemu.to_string_lossy(), &["-display", "help"]).unwrap();
    if !displays.lines().any(|line| line == "dbus") {
        assert!(std::env::var_os("DOMA_TEST_GUEST").is_none(), "{displays}");
        eprintln!("NOT TESTED: this QEMU can't show anything on a socket.");
        return;
    }
    let everything = Options {
        display: Display::Socket,
        graphics: Options::default().graphics,
        // Without optimization, it takes long to read a large picture.
        size: (640, 480),
        sound: true,
        ..options()
    };
    let (preview, _, mut port) = start(folder, &places, everything.clone());
    println!("{:?}", preview.facts());
    let tasks = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    tasks.block_on(async {
        let mut window = Window::open(preview.display().unwrap()).await;
        assert_eq!(window.next().await, Told::Picture(640, 480));
        window.wait_for(Told::Drawn).await;

        let _: () = window.ask("Console_0", "Keyboard", "Press", &30u32).await;
        port.says("key 30 1");
        let _: () = window.ask("Console_0", "Keyboard", "Release", &30u32).await;
        port.says("key 30 0");

        // Copied outside, pasted inside, and the other way round.
        let _: () = window.ask("Clipboard", "Clipboard", "Register", &()).await;
        // Once for this window, and once for the agent inside, which has to begin again.
        window.wait_for(Told::Counting).await;
        window.wait_for(Told::Counting).await;
        let copied = (0u32, 0u32, vec![TEXT]);
        let _: () = window.ask("Clipboard", "Clipboard", "Grab", &copied).await;
        port.says("pasted made outside");
        window.wait_for(Told::Copied(vec![TEXT.into()])).await;
        let wanted = (0u32, vec![TEXT]);
        let content: (String, Vec<u8>) = window
            .ask("Clipboard", "Clipboard", "Request", &wanted)
            .await;
        assert_eq!(content, (TEXT.into(), b"made inside".into()));
    });
    let ended = preview.close();
    assert_eq!(ended.how, End::Closed, "{}", ended.said);

    // With the graphics card, the window gets the picture as a buffer on that card. And somebody closes it before the
    // system inside has started.
    let (preview, _) = turn_on(
        folder,
        &places,
        Options {
            graphics: Graphics::Auto,
            ..everything
        },
    );
    println!("{:?}", preview.facts());
    if preview.facts().card.is_some() {
        tasks.block_on(async {
            let mut window = Window::open(preview.display().unwrap()).await;
            assert_eq!(window.next().await, Told::OnTheCard);
        });
    } else {
        eprintln!("NOT TESTED: there is no graphics card that QEMU can draw with.");
    }
    let began = Instant::now();
    let ended = preview.close();
    assert_eq!(ended.how, End::Closed, "{}", ended.said);
    assert!(began.elapsed() < SOON, "{}", ended.said);
}

const TEXT: &str = "text/plain;charset=utf-8";

/// What the machine says to its window.
#[derive(Debug, PartialEq)]
enum Told {
    /// A new picture of this size.
    Picture(u32, u32),
    /// Something on it isn't black.
    Drawn,
    OnTheCard,
    /// The clipboard counts from the start again. What was copied before that has to be announced again.
    Counting,
    /// Something was copied inside, in these formats.
    Copied(Vec<String>),
}

/// The smallest window that can show a preview. The real one is a part of System Properties.
struct Window {
    machine: zbus::Connection,
    _pictures: zbus::Connection,
    hears: UnboundedReceiver<Told>,
}

impl Window {
    async fn open(socket: &Path) -> Window {
        let (told, hears) = unbounded_channel();
        let peer = |stream| zbus::connection::Builder::unix_stream(stream).p2p();
        let machine = peer(UnixStream::connect(socket).unwrap())
            .serve_at("/org/qemu/Display1/Clipboard", Clipboard(told.clone()))
            .build()
            .await
            .unwrap();
        // The pictures come on a connection of their own.
        let (ours, theirs) = UnixStream::pair().unwrap();
        let pictures = peer(ours)
            .serve_at("/org/qemu/Display1/Listener", Listener(told))
            .build();
        let theirs = zbus::OwnedFd::from(std::os::fd::OwnedFd::from(theirs));
        let registered = machine.call_method(
            None::<&str>,
            "/org/qemu/Display1/Console_0",
            Some("org.qemu.Display1.Console"),
            "RegisterListener",
            &theirs,
        );
        let both = async { tokio::join!(pictures, registered) };
        let (pictures, registered) = tokio::time::timeout(SOON, both).await.unwrap();
        registered.unwrap();
        Window {
            machine,
            _pictures: pictures.unwrap(),
            hears,
        }
    }

    async fn next(&mut self) -> Told {
        let next = tokio::time::timeout(SOON, self.hears.recv()).await;
        next.unwrap().unwrap()
    }

    /// Pictures come all the time, because a cursor blinks.
    async fn wait_for(&mut self, what: Told) {
        let found = async { while self.next().await != what {} };
        tokio::time::timeout(SOON, found).await.unwrap();
    }

    async fn ask<T: for<'a> serde::Deserialize<'a> + zbus::zvariant::Type>(
        &self,
        path: &str,
        interface: &str,
        method: &str,
        body: &(impl serde::Serialize + zbus::zvariant::DynamicType),
    ) -> T {
        let answer = self.machine.call_method(
            None::<&str>,
            format!("/org/qemu/Display1/{path}"),
            Some(format!("org.qemu.Display1.{interface}")),
            method,
            body,
        );
        let answer = tokio::time::timeout(SOON, answer).await.unwrap();
        answer.unwrap().body().deserialize().unwrap()
    }
}

struct Listener(UnboundedSender<Told>);

impl Listener {
    fn look(&self, data: &[u8]) {
        // The fourth byte of a pixel says nothing.
        if data
            .as_chunks::<4>()
            .0
            .iter()
            .any(|pixel| pixel[..3] != [0; 3])
        {
            _ = self.0.send(Told::Drawn);
        }
    }
}

#[zbus::interface(name = "org.qemu.Display1.Listener")]
impl Listener {
    fn scanout(&self, width: u32, height: u32, _stride: u32, _format: u32, data: Vec<u8>) {
        _ = self.0.send(Told::Picture(width, height));
        self.look(&data);
    }

    #[allow(clippy::too_many_arguments)]
    fn update(
        &self,
        _x: i32,
        _y: i32,
        _width: i32,
        _height: i32,
        _stride: u32,
        _format: u32,
        data: Vec<u8>,
    ) {
        self.look(&data);
    }

    #[allow(clippy::too_many_arguments)]
    #[zbus(name = "ScanoutDMABUF")]
    fn scanout_dmabuf(
        &self,
        _buffer: zbus::OwnedFd,
        _width: u32,
        _height: u32,
        _stride: u32,
        _fourcc: u32,
        _modifier: u64,
        _y0_top: bool,
    ) {
        _ = self.0.send(Told::OnTheCard);
    }

    #[zbus(name = "UpdateDMABUF")]
    fn update_dmabuf(&self, _x: i32, _y: i32, _width: i32, _height: i32) {}

    fn disable(&self) {}

    fn mouse_set(&self, _x: i32, _y: i32, _on: i32) {}

    fn cursor_define(&self, _width: i32, _height: i32, _hot_x: i32, _hot_y: i32, _data: Vec<u8>) {}
}

/// The clipboard of the owner, with a text in it.
struct Clipboard(UnboundedSender<Told>);

#[zbus::interface(name = "org.qemu.Display1.Clipboard")]
impl Clipboard {
    fn register(&self) {
        _ = self.0.send(Told::Counting);
    }

    fn unregister(&self) {}

    fn grab(&self, _selection: u32, _serial: u32, formats: Vec<String>) {
        _ = self.0.send(Told::Copied(formats));
    }

    fn release(&self, _selection: u32) {}

    fn request(&self, _selection: u32, _formats: Vec<String>) -> (String, Vec<u8>) {
        (TEXT.into(), b"made outside".into())
    }
}
