//! A computer with Doma Keys: a folder, a made-up guard on a bus of its own, and something that holds files as systemd does. Whoever starts
//! the service again is a new start of the program, and with [`Pc::restarts`] of the whole computer.

// Each test uses its own part.
#![allow(dead_code)]

use doma_guard::Guard;
use doma_guard::fake::Fake as MadeUpGuard;
use doma_keys::fake::asker;
use doma_keys::{
    AddOn, Asker, Core, Event, Feed, NewEntry, Refusal, Reply, Request, Role, Secret, door,
};
use doma_keys_service::guard::Asks;
use doma_keys_service::service::{Service, Setup, Times};
use doma_keys_service::shelf::Shelf;
use rustix::net::{RecvAncillaryBuffer, RecvAncillaryMessage, RecvFlags};
use std::collections::BTreeMap;
use std::fs;
use std::io::IoSliceMut;
use std::mem::MaybeUninit;
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixDatagram;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

#[path = "../../../../crates/fakes/tests/common/ends.rs"]
mod ends;
use ends::{Bus, Temporary};

/// What nobody may ever find anywhere but in the answer to a question.
pub const SECRET: &str = "correct-horse-battery";

type Held = Arc<Mutex<BTreeMap<String, OwnedFd>>>;

pub struct Pc {
    /// Its name for the owner's other computers.
    pub name: &'static str,
    pub folder: Temporary,
    pub guard: MadeUpGuard,
    pub times: Times,
    pub closes_with_screen: bool,
    pub add_on: AddOn,
    pub add_on_mark: &'static str,
    pub held: Held,
    boot: u32,
    asks: (tokio::runtime::Handle, Guard),
    _end: tokio::sync::oneshot::Sender<()>,
    message_bus: Bus,
}

/// Holds what the service hands over, by its name.
fn hold_as_systemd_does(socket: UnixDatagram, held: Held) {
    loop {
        let mut line = [0; 256];
        let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(1))];
        let mut along = RecvAncillaryBuffer::new(&mut space);
        let got = rustix::net::recvmsg(
            &socket,
            &mut [IoSliceMut::new(&mut line)],
            &mut along,
            RecvFlags::CMSG_CLOEXEC,
        );
        let Ok(got) = got else { return };
        let text = std::str::from_utf8(&line[..got.bytes]).unwrap();
        let name = text.lines().find_map(|line| line.strip_prefix("FDNAME="));
        let mut held = held.lock().unwrap();
        for message in along.drain() {
            if let RecvAncillaryMessage::ScmRights(files) = message {
                held.extend(files.map(|file| (name.unwrap().to_owned(), file)));
            }
        }
        if text.starts_with("FDSTOREREMOVE=1") {
            held.remove(name.unwrap());
        }
    }
}

impl Pc {
    pub fn new() -> Pc {
        let folder = Temporary::new();
        let config = format!(
            r#"<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <type>session</type>
  <listen>unix:path={}/bus</listen>
  <auth>EXTERNAL</auth>
  <policy context="default">
    <allow send_destination="*" eavesdrop="true"/>
    <allow eavesdrop="true"/>
    <allow own="*"/>
  </policy>
</busconfig>"#,
            folder.path().display()
        );
        fs::write(folder.path().join("bus.conf"), config).unwrap();
        fs::create_dir(folder.path().join("keys")).unwrap();
        let bus = Bus::start(&folder.path().join("bus.conf"), |_| {});
        let guard = MadeUpGuard::default();
        let (end, ends) = tokio::sync::oneshot::channel::<()>();
        let (send, asks) = mpsc::channel();
        let (serving, address) = (guard.clone(), bus.address.clone());
        std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            runtime.block_on(async {
                let _serving = serving.serve(&address).await.unwrap();
                let bus = zbus::connection::Builder::address(address.as_str());
                let guard = Guard::on(&bus.build().await.unwrap()).await.unwrap();
                send.send((tokio::runtime::Handle::current(), guard))
                    .unwrap();
                let _ = ends.await;
            });
            // As in the real program: threads of a service can still be asking the guard.
            std::mem::forget(runtime);
        });
        let held = Held::default();
        let socket = UnixDatagram::bind(folder.path().join("notify")).unwrap();
        std::thread::spawn({
            let held = held.clone();
            move || hold_as_systemd_does(socket, held)
        });
        Pc {
            name: "pc",
            asks: asks.recv().unwrap(),
            folder,
            guard,
            held,
            closes_with_screen: true,
            add_on: AddOn::There,
            add_on_mark: "",
            times: Times {
                drafts: Duration::from_millis(100),
                desk: Duration::from_millis(100),
                wrong: Duration::from_millis(1),
                ..Times::default()
            },
            boot: 0,
            _end: end,
            message_bus: bus,
        }
    }

    pub fn address(&self) -> String {
        self.message_bus.address.clone()
    }

    /// The bus that is the one of the system here.
    pub fn bus(&self) -> zbus::Connection {
        self.asks.1.proxy().inner().connection().clone()
    }

    pub fn waits<T>(&self, what: impl Future<Output = T>) -> T {
        self.asks.0.block_on(what)
    }

    /// Lets this go on beside the test.
    pub fn spawn(&self, what: impl Future<Output = ()> + Send + 'static) {
        self.asks.0.spawn(what);
    }

    /// The owner clicks on **Take back** in the window of the guard.
    pub fn takes_back(&self, id: u64) {
        let taken = self.asks.1.take_back(id);
        self.asks.0.block_on(taken).unwrap();
    }

    pub fn path(&self, name: &str) -> PathBuf {
        self.folder.path().join("keys").join(name)
    }

    /// The service starts, and gets what was held for it.
    pub fn service(&self) -> Arc<Service> {
        // All that was said before has arrived once this has.
        let held = self.names_held();
        let mut kept = Vec::new();
        for name in held {
            let file = self.held.lock().unwrap()[&name].try_clone().unwrap();
            kept.push((name, file));
        }
        let setup = Setup {
            owner: "sam".into(),
            owner_id: rustix::process::getuid().as_raw(),
            computer: self.name.into(),
            boot: self.boot.to_string(),
            folder: self.folder.path().join("keys"),
            closes_with_screen: self.closes_with_screen,
            add_on: self.add_on,
            add_on_mark: self.add_on_mark.into(),
            times: self.times,
        };
        let (runtime, guard) = self.asks.clone();
        let shelf = Shelf::at(self.folder.path().join("notify"));
        let (service, _) = Service::new(setup, Asks::of(runtime, guard), shelf, kept).unwrap();
        service
    }

    pub fn names_held(&self) -> Vec<String> {
        let shelf = Shelf::at(self.folder.path().join("notify"));
        shelf.put("done", b"");
        loop {
            let mut held = self.held.lock().unwrap();
            if held.remove("done").is_some() {
                return held.keys().cloned().collect();
            }
            drop(held);
            std::thread::yield_now();
        }
    }

    /// The memory is gone, and the next service knows that it is another start.
    pub fn restarts(&mut self) -> Arc<Service> {
        self.boot += 1;
        self.names_held();
        self.held.lock().unwrap().clear();
        self.service()
    }

    /// Everything that is on the disk, and in the log of the guard.
    pub fn never_shows(&self, secret: &str) {
        self.is_never_on_the_disk(secret);
        let said = format!("{:?}{:?}", self.guard.logged(), self.guard.asked());
        assert!(!said.contains(secret), "{said}");
    }

    pub fn is_never_on_the_disk(&self, secret: &str) {
        let mut folders = vec![self.folder.path().to_owned()];
        while let Some(folder) = folders.pop() {
            for file in fs::read_dir(folder).unwrap() {
                let path = file.unwrap().path();
                match path.symlink_metadata().unwrap().file_type() {
                    kind if kind.is_dir() => folders.push(path),
                    kind if kind.is_file() => {
                        let bytes = fs::read(&path).unwrap();
                        let has = bytes
                            .windows(secret.len())
                            .any(|part| part == secret.as_bytes());
                        assert!(!has, "{}", path.display());
                    }
                    _ => {}
                }
            }
        }
    }
}

/// Somebody in this role. The process is this one.
pub fn who(role: Role) -> Asker {
    let own = doma_who::hold(std::process::id() as i32).unwrap();
    Asker {
        process: Some(Arc::new(own)),
        ..asker(role)
    }
}

pub fn ask(service: &Service, role: Role, request: Request) -> Result<Reply, Refusal> {
    door::answer(service, &who(role), request)
}

pub fn sign_in(service: &Arc<Service>, password: &str) -> doma_keys::State {
    let trying = service.begins();
    service.signed_in(trying, password.as_bytes())
}

pub fn login(password: &str) -> NewEntry {
    NewEntry::login("Shop", "https://shop.example", "sam", Secret::new(password))
}

pub fn token(title: &str, from: &str, value: &str) -> NewEntry {
    NewEntry::token(title, from, "ghcr.io", Secret::new(value))
}

pub fn put_in(service: &Service, entry: NewEntry) -> doma_keys::Id {
    let keep = Request::Keep {
        entry,
        replaces: false,
    };
    match ask(service, Role::Window, keep) {
        Ok(Reply::Kept(kept)) => kept.id,
        other => panic!("{other:?}"),
    }
}

pub fn show(service: &Service, id: &doma_keys::Id, field: &str) -> Result<String, Refusal> {
    let show = Request::Show {
        id: id.clone(),
        field: field.into(),
        since: None,
        why: doma_keys::Reason::Show,
    };
    match ask(service, Role::Window, show)? {
        Reply::Secret(secret) => Ok(secret.reveal().into()),
        other => panic!("{other:?}"),
    }
}

/// The next event of this sort.
pub fn waits_for(feed: &Feed, fits: impl Fn(&Event) -> bool) -> Event {
    loop {
        let event = feed.next().expect("the service still talks");
        if fits(&event) {
            return event;
        }
    }
}

pub fn is_state(state: doma_keys::State) -> impl Fn(&Event) -> bool {
    move |event| matches!(event, Event::Status(status) if status.state == state)
}

/// What the service lends to others, with its real type.
pub fn core(service: &Arc<Service>) -> &dyn Core {
    &**service
}
