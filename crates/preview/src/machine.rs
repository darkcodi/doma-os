//! The command lines of the machine and its helpers. Nothing in here starts anything.
//!
//! Descriptors stand in place of paths wherever that works. Then nobody else can connect, and nothing has to be
//! waited for: a socket is there before the program that serves it.

use crate::system::System;
use std::ffi::{OsStr, OsString};
use std::os::fd::RawFd;
use std::path::{Path, PathBuf};

/// The virtiofs tag of the store.
pub const STORE_TAG: &str = "doma-store";
/// The virtiofs tag of the home folder.
pub const HOME_TAG: &str = "doma-home";

/// The number of the account inside, as in every Doma, and that of the group `users`.
const ACCOUNT: (u32, u32) = (1000, 100);
/// All of them. The last number means "none" to the kernel.
const EVERYONE: u32 = u32::MAX;

/// Where the desktop is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Display {
    /// On a socket, for a window of Doma's own. QEMU speaks its D-Bus display there, straight to whoever connects.
    #[default]
    Socket,
    /// In a window of QEMU's own, for development on another desktop.
    Window,
    /// Nowhere, for tests.
    None,
}

/// What draws the desktop.
///
/// With a card, QEMU hands every picture to the window as a buffer on that card (`ScanoutDMABUF`), and never as pixels.
/// A window that can't show those shows nothing at all.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Graphics {
    /// The first graphics card there is. If it can't be used, everything is drawn in software.
    Auto,
    /// This one, such as `/dev/dri/renderD129`. If it can't be used, everything is drawn in software, too.
    Card(PathBuf),
    /// Slower, and every window can show it. The default until the window of System Properties can take buffers from a card.
    #[default]
    Software,
}

/// Everything QEMU has to be told.
#[derive(Debug, Clone)]
pub(crate) struct Machine<'a> {
    pub title: &'a str,
    pub kernel: PathBuf,
    pub initrd: PathBuf,
    pub kernel_line: String,
    /// In MiB.
    pub memory: u64,
    pub processors: u32,
    pub size: (u32, u32),
    pub display: Display,
    /// The card that draws, or `None` for software.
    pub card: Option<PathBuf>,
    pub sound: bool,
    pub control: RawFd,
    /// Takes what the kernel says.
    pub console: RawFd,
    pub store: RawFd,
    pub home: RawFd,
    pub network: Option<RawFd>,
    /// Reaches the controls of the desktop inside, for tests.
    pub screen: Option<RawFd>,
}

/// QEMU takes a comma for the end of a value. Two of them stand for one.
fn escaped(value: &str) -> String {
    value.replace(',', ",,")
}

impl Machine<'_> {
    pub fn arguments(&self) -> Vec<OsString> {
        let mut line = Line::default();
        // The process has a name of its own, so that nobody wonders which machine that is.
        let title: String = self.title.chars().filter(|c| !c.is_control()).collect();
        line.option(
            "-name",
            format!("guest={},process=doma-preview", escaped(&title)),
        );
        // Nothing comes from a file on this computer, and no device is there that isn't named here.
        line.flag("-no-user-config");
        line.flag("-nodefaults");
        line.option(
            "-machine",
            match cfg!(target_arch = "aarch64") {
                true => "virt,gic-version=max,accel=kvm:tcg,memory-backend=memory",
                false => "q35,vmport=off,i8042=off,accel=kvm:tcg,memory-backend=memory",
            },
        );
        line.option("-cpu", "max");
        line.option("-smp", self.processors.to_string());
        line.option("-m", format!("{}M", self.memory));
        // virtiofsd reads and writes straight into the memory of the machine.
        line.option(
            "-object",
            format!(
                "memory-backend-memfd,id=memory,size={}M,share=on",
                self.memory
            ),
        );
        line.option("-sandbox", "on,obsolete=deny,elevateprivileges=deny");

        line.option("-kernel", &self.kernel);
        line.option("-initrd", &self.initrd);
        line.option("-append", &self.kernel_line);
        line.socket("console", self.console);
        line.option("-serial", "chardev:console");
        // Tells when the kernel inside gives up. More kernels know the older one.
        line.option(
            "-device",
            match cfg!(target_arch = "aarch64") {
                true => "pvpanic-pci",
                false => "pvpanic",
            },
        );
        line.option("-device", "virtio-rng-pci");

        for (name, tag, socket) in [
            ("store", STORE_TAG, self.store),
            ("home", HOME_TAG, self.home),
        ] {
            line.socket(name, socket);
            line.option(
                "-device",
                format!("vhost-user-fs-pci,chardev={name},tag={tag}"),
            );
        }

        if let Some(network) = self.network {
            line.option(
                "-netdev",
                format!("stream,id=network,server=off,addr.type=fd,addr.str={network}"),
            );
            line.option("-device", "virtio-net-pci,netdev=network");
        }

        line.option(
            "-audiodev",
            match self.sound {
                true => "pipewire,id=sound,out.stream-name=Preview,in.stream-name=Preview",
                false => "none,id=sound",
            },
        );
        line.option("-device", "virtio-sound-pci,audiodev=sound");

        let gl = match self.card {
            Some(_) => "on",
            None => "off",
        };
        let device = match self.card {
            Some(_) => "virtio-gpu-gl-pci",
            None => "virtio-gpu-pci",
        };
        let (width, height) = self.size;
        line.option("-device", format!("{device},xres={width},yres={height}"));
        let card = self
            .card
            .as_deref()
            .map(|card| escaped(&card.to_string_lossy()));
        let card = card
            .map(|card| format!(",rendernode={card}"))
            .unwrap_or_default();
        line.option(
            "-display",
            match self.display {
                Display::Socket => format!("dbus,p2p=yes,gl={gl}{card}"),
                Display::Window => {
                    format!("gtk,gl={gl},clipboard=on,show-tabs=off,show-menubar=off")
                }
                Display::None if self.card.is_some() => format!("egl-headless{card}"),
                Display::None => "none".into(),
            },
        );
        line.option("-device", "virtio-keyboard-pci");
        line.option("-device", "virtio-tablet-pci");
        // Empty until the owner chooses a device.
        line.option("-device", "qemu-xhci,id=usb");

        line.option("-device", "virtio-serial-pci");
        line.option(
            "-chardev",
            "qemu-vdagent,id=clipboard,name=vdagent,clipboard=on,mouse=off",
        );
        line.option(
            "-device",
            "virtserialport,chardev=clipboard,name=com.redhat.spice.0",
        );
        if let Some(screen) = self.screen {
            line.option(
                "-chardev",
                format!("socket,id=screen,fd={screen},server=on,wait=off"),
            );
            line.option(
                "-device",
                "virtserialport,chardev=screen,name=os.doma.screen",
            );
        }

        line.socket("control", self.control);
        line.option("-object", "monitor-qmp,id=control,chardev=control");
        line.0
    }
}

#[derive(Default)]
struct Line(Vec<OsString>);

impl Line {
    fn flag(&mut self, name: &str) {
        self.0.push(name.into());
    }

    fn option(&mut self, name: &str, value: impl AsRef<OsStr>) {
        self.0.push(name.into());
        self.0.push(value.as_ref().into());
    }

    fn socket(&mut self, name: &str, socket: RawFd) {
        self.option("-chardev", format!("socket,id={name},fd={socket}"));
    }
}

/// Whose files the other side sees, and as whom it writes: guest, host.
struct Owners {
    seen_as: (u32, u32),
    written_by: (u32, u32),
}

/// Hands over one folder, and nothing outside of it. `socket` listens already.
///
/// virtiofsd goes into a namespace of its own, in which that folder is all there is.
fn share(folder: &Path, socket: RawFd, owners: &Owners) -> Vec<OsString> {
    let mut line = Line::default();
    line.option("--shared-dir", folder);
    line.option("--fd", socket.to_string());
    line.option("--sandbox", "namespace");
    line.option("--log-level", "error");
    // Each store path is a mount of its own out here. Inside, thousands of them would only slow everything down.
    line.flag("--no-announce-submounts");
    for (name, seen_as, written_by) in [
        ("--translate-uid", owners.seen_as.0, owners.written_by.0),
        ("--translate-gid", owners.seen_as.1, owners.written_by.1),
    ] {
        line.option(name, format!("squash-host:0:{seen_as}:{EVERYONE}"));
        line.option(name, format!("squash-guest:0:{written_by}:{EVERYONE}"));
    }
    line.0
}

/// The arguments of virtiofsd for the home folder. `me` is whoever runs this.
pub(crate) fn share_home(folder: &Path, socket: RawFd, me: (u32, u32)) -> Vec<OsString> {
    let owners = Owners {
        seen_as: ACCOUNT,
        written_by: me,
    };
    share(folder, socket, &owners)
}

/// The arguments of bubblewrap for the store.
pub(crate) struct ShareStore {
    /// Makes a folder with only the paths that the system needs. These go through a descriptor, because there can be
    /// more than fit on a command line.
    pub folder: Vec<OsString>,
    /// Hands that folder over.
    pub command: Vec<OsString>,
}

pub(crate) fn share_store(
    system: &System,
    virtiofsd: &Path,
    socket: RawFd,
    me: (u32, u32),
) -> ShareStore {
    // In a place that is empty at first, whatever is there outside.
    let store = Path::new("/tmp/store");
    let mut folder = Line::default();
    for flag in [
        "--unshare-user",
        "--unshare-pid",
        "--unshare-net",
        "--unshare-ipc",
        "--die-with-parent",
    ] {
        folder.flag(flag);
    }
    // virtiofsd needs its own libraries to start. It leaves all of this behind before it answers the first request.
    folder.option("--ro-bind", "/");
    folder.flag("/");
    folder.option("--proc", "/proc");
    folder.option("--dev", "/dev");
    folder.option("--tmpfs", "/tmp");
    folder.option("--dir", store);
    for (path, name) in system.paths() {
        folder.option("--ro-bind", path);
        folder.0.push(store.join(name).into());
    }
    let mut command = vec!["--".into(), virtiofsd.into()];
    // Programs such as sudo refuse to start unless their files belong to root.
    let owners = Owners {
        seen_as: (0, 0),
        written_by: me,
    };
    command.extend(share(store, socket, &owners));
    command.push("--readonly".into());
    ShareStore {
        folder: folder.0,
        command,
    }
}

/// The arguments of passt, which connects the machine to the network that this computer is in.
pub(crate) fn network(socket: RawFd) -> Vec<OsString> {
    let mut line = Line::default();
    line.flag("--foreground");
    line.flag("--quiet");
    line.option("--fd", socket.to_string());
    // Your network, and not the programs on this computer that listen only to itself. The one that looks up names is
    // often one of these, so it gets an address.
    line.flag("--no-map-gw");
    line.option("--dns-forward", "169.254.1.1");
    line.0
}
