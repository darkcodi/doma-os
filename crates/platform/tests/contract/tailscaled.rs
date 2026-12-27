//! A stand-in for tailscaled on a socket of its own. What it says and in which order was seen with the real one, version
//! 1.106.3, and Headscale. The network is the one of `FakeTailscale`.

use crate::bus::Bus;
use crate::mock::Mock;
use serde_json::{Value, json};
use std::collections::{BTreeMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use tempfile::TempDir;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::{mpsc, watch};
use tokio::task::JoinSet;

/// The login name of whoever may change something.
pub const ME: &str = "ana";
const LOST: &str = "fetch control key: Get \"https://controlplane.tailscale.com/key?v=152\": dial tcp: connection refused";

#[derive(Default)]
pub struct Room {
    backend: &'static str,
    key: bool,
    page: String,
    pub prefs: Value,
    this: Value,
    others: BTreeMap<String, Value>,
    /// Whether new computers wait for an admin, and whether one has allowed this one as an exit node.
    pub approval: bool,
    exit_allowed: bool,
    lost: bool,
    /// It has a key and doesn't use it any more, since a sign-out that didn't reach the server.
    half_out: bool,
    files: BTreeMap<String, Vec<u8>>,
    pub sent: Vec<(String, String)>,
    pub next: VecDeque<Next>,
    /// Requests that change something, and those for the whole status.
    pub calls: usize,
    pub asked: usize,
    watchers: Vec<mpsc::UnboundedSender<String>>,
    pages: usize,
    /// What the profile says about incoming connections.
    pub shields: bool,
}

pub enum Next {
    Deny,
    Never,
    Wait(watch::Receiver<()>),
}

fn device(id: u16, name: &str, os: &str, user: u16) -> Value {
    json!({
        "ID": format!("n-{name}"), "NodeID": id, "HostName": name, "DNSName": format!("{name}.olive-heron.ts.net."),
        "OS": os, "UserID": user, "TailscaleIPs": [format!("100.92.14.{id}"), format!("fd7a:115c:a1e0::{id}")],
        "LastSeen": "0001-01-01T00:00:00Z", "Online": true, "ExitNodeOption": false,
        "TaildropTarget": if user == 7 { 1 } else { 9 },
    })
}

fn fresh_prefs() -> Value {
    json!({
        "ControlURL": "", "ExitNodeID": "", "ExitNodeIP": "", "ExitNodeAllowLANAccess": false, "CorpDNS": true,
        "WantRunning": false, "LoggedOut": true, "ShieldsUp": false, "AdvertiseRoutes": null,
    })
}

impl Room {
    fn new() -> Room {
        let mut others = BTreeMap::new();
        for (id, name, os, user) in [
            (2, "desktop", "linux", 7),
            (3, "macbook", "macOS", 7),
            (4, "pixel", "android", 7),
            (5, "harbor", "linux", 99),
            (6, "attic", "windows", 8),
        ] {
            others.insert(format!("n-{name}"), device(id, name, os, user));
        }
        let harbor = others.get_mut("n-harbor").unwrap();
        harbor["Tags"] = json!(["tag:server"]);
        harbor["ExitNodeOption"] = true.into();
        let attic = others.get_mut("n-attic").unwrap();
        attic["Online"] = false.into();
        attic["LastSeen"] = "2026-12-20T18:40:00Z".into();
        // One that somebody else has shared with whoever is here. It is never shown.
        let mut guest = device(9, "guest", "linux", 8);
        guest["ShareeNode"] = true.into();
        others.insert("n-guest".into(), guest);
        let mut room = Room {
            backend: "Running",
            key: true,
            others,
            prefs: fresh_prefs(),
            ..Room::default()
        };
        room.is_in();
        room.operator();
        room
    }

    /// Everything that is there with a sign-in.
    fn is_in(&mut self) {
        self.this = device(1, "thinkpad", "linux", 7);
        self.this["KeyExpiry"] = "2027-05-14T09:30:00Z".into();
        self.prefs["LoggedOut"] = false.into();
        self.prefs["WantRunning"] = true.into();
        self.key = true;
        self.page.clear();
    }

    fn operator(&mut self) {
        self.prefs["OperatorUser"] = ME.into();
        self.prefs["ShieldsUp"] = self.shields.into();
    }

    fn status(&self) -> Value {
        let peers = self
            .others
            .iter()
            .map(|(id, other)| (format!("nodekey:{id}"), other.clone()));
        let inside = self.this["UserID"] == 7;
        let none = Value::Null;
        json!({
            "Version": "1.106.3", "BackendState": self.backend, "HaveNodeKey": self.key, "AuthURL": self.page,
            "Self": if inside { self.this.clone() } else { json!({"HostName": "thinkpad", "DNSName": "", "UserID": 0}) },
            "CurrentTailnet": if inside { json!({"Name": "example.org", "MagicDNSEnabled": true}) } else { none.clone() },
            "Peer": if inside { Value::Object(peers.collect()) } else { none },
            "User": {
                "7": {"ID": 7, "LoginName": "ana@example.org", "DisplayName": "Ana Costa"},
                "99": {"ID": 99, "LoginName": "tagged-devices", "DisplayName": "Tagged Devices"},
            },
        })
    }

    fn warnings(&self) -> Value {
        match self.lost && !self.key {
            true => json!({"Warnings": {"login-state": {
                "Severity": "medium", "Text": "You are logged out.", "Args": {"error": LOST}}}}),
            false => json!({"Warnings": null}),
        }
    }

    pub fn say(&mut self, message: Value) {
        let line = format!("{message}\n");
        self.watchers
            .retain(|watcher| watcher.send(line.clone()).is_ok());
    }

    fn turn(&mut self, backend: &'static str) {
        self.backend = backend;
        let number = match backend {
            "NoState" => 0,
            "NeedsLogin" => 2,
            "NeedsMachineAuth" => 3,
            "Stopped" => 4,
            "Starting" => 5,
            _ => 6,
        };
        self.say(json!({"Version": "1.106.3", "Prefs": null, "State": number}));
    }

    fn tell_prefs(&mut self) {
        let prefs = self.prefs.clone();
        self.say(json!({"State": null, "Prefs": prefs}));
    }

    fn page(&mut self) {
        self.pages += 1;
        self.page = match self.prefs["ControlURL"].as_str() {
            None | Some("") => format!("https://login.tailscale.com/a/{}", self.pages),
            Some(server) => format!("{server}/register/{}", self.pages),
        };
        let page = self.page.clone();
        self.say(json!({"BrowseToURL": page}));
    }

    pub fn signs_in(&mut self) {
        self.is_in();
        self.say(json!({"LoginFinished": {}}));
        self.tell_prefs();
        match self.approval {
            true => self.turn("NeedsMachineAuth"),
            false => {
                self.turn("Starting");
                self.turn("Running");
            }
        }
    }

    pub fn approve(&mut self) {
        self.exit_allowed = true;
        self.offers();
        if self.backend == "NeedsMachineAuth" {
            self.turn("Starting");
            self.turn("Running");
        }
    }

    /// The server decides this, and tells it a moment later.
    fn offers(&mut self) {
        let offers = !self.prefs["AdvertiseRoutes"]
            .as_array()
            .is_none_or(Vec::is_empty);
        self.this["ExitNodeOption"] = (offers && self.exit_allowed).into();
        let this = json!({"ID": 1, "AllowedIPs": self.this["ExitNodeOption"]});
        self.say(json!({"SelfChange": this, "PeersChanged": []}));
    }

    pub fn expire(&mut self) {
        self.turn("NeedsLogin");
    }

    pub fn server(&mut self, there: bool) {
        self.lost = !there;
        let warnings = self.warnings();
        self.say(json!({"Health": warnings}));
        // It goes on trying by itself.
        if there
            && self.backend == "NeedsLogin"
            && self.pages > 0
            && self.prefs["LoggedOut"] == true
        {
            self.page();
        }
    }

    pub fn online(&mut self, id: &str, on: bool) {
        let other = self.others.get_mut(id).unwrap();
        other["Online"] = on.into();
        other["LastSeen"] = match on {
            true => "0001-01-01T00:00:00Z".into(),
            false => "2026-12-26T12:00:00Z".into(),
        };
        if other["UserID"] == 7 {
            other["TaildropTarget"] = if on { 1 } else { 5 }.into();
        }
        let node = json!({"ID": other["NodeID"], "StableID": id, "Online": on});
        self.say(json!({"PeersChanged": [node]}));
    }

    pub fn arrives(&mut self, name: &str, content: &[u8]) {
        self.files.insert(name.into(), content.into());
        self.say(json!({"FilesWaiting": {}, "IncomingFiles": []}));
    }

    fn edit(&mut self, body: &Value) -> Result<(), &'static str> {
        let body = body.as_object().unwrap();
        let before = self.prefs.clone();
        for (name, value) in body {
            if let Some(name) = name.strip_suffix("Set") {
                assert!(body.contains_key(name), "{name} is only half there");
                assert_eq!(value, true);
            } else {
                assert_eq!(body.get(&format!("{name}Set")), Some(&Value::Bool(true)));
                self.prefs[name] = value.clone();
            }
        }
        let offers = self.prefs["AdvertiseRoutes"]
            .as_array()
            .is_some_and(|a| !a.is_empty());
        if offers && self.prefs["ExitNodeID"] != "" {
            self.prefs = before;
            return Err("Cannot advertise an exit node and use an exit node at the same time.");
        }
        self.tell_prefs();
        match (
            before["WantRunning"] == true,
            self.prefs["WantRunning"] == true,
        ) {
            (true, false) => self.turn("Stopped"),
            (false, true) => {
                self.turn("Starting");
                self.turn("Running");
            }
            _ => {}
        }
        self.offers();
        Ok(())
    }

    fn log_out(&mut self) -> Result<(), &'static str> {
        if !self.key {
            return Ok(());
        }
        self.prefs["WantRunning"] = false.into();
        self.prefs["LoggedOut"] = true.into();
        if self.half_out {
            return Err("no nodekey to log out");
        }
        if self.lost {
            self.half_out = true;
            self.turn("Stopped");
            self.tell_prefs();
            return Err(LOST);
        }
        self.key = false;
        self.this = Value::Null;
        // Everything is forgotten, also who may change something.
        self.prefs = fresh_prefs();
        self.turn("Stopped");
        self.turn("NoState");
        self.tell_prefs();
        self.turn("NeedsLogin");
        Ok(())
    }
}

pub struct Daemon {
    _bus: Bus,
    folder: TempDir,
    room: Arc<Mutex<Room>>,
    serving: Mutex<Option<JoinSet<()>>>,
    pub systemd: Mock,
    pub connection: zbus::Connection,
}

impl Daemon {
    pub async fn start() -> Daemon {
        let bus = Bus::start();
        let room = Arc::new(Mutex::new(Room::new()));
        let again = Arc::clone(&room);
        // `tailscaled-set.service`, as `nix/modules/setup.nix` has it.
        let systemd = Mock::new("org.freedesktop.systemd1", None, move |call| {
            let room = Arc::clone(&again);
            async move {
                let body = call.message.body();
                let asked: (String, String) = body.deserialize().unwrap();
                assert_eq!(call.what, "Manager.RestartUnit");
                assert_eq!(asked, ("tailscaled-set.service".into(), "replace".into()));
                // systemd answers as soon as it has noted the job.
                let job = zbus::ObjectPath::try_from("/org/freedesktop/systemd1/job/7").unwrap();
                call.answer(&job).await;
                let mut room = room.lock().unwrap();
                room.operator();
                room.tell_prefs();
            }
        });
        systemd.start(&bus).await;
        let connection = bus.connect().await;
        let daemon = Daemon {
            _bus: bus,
            folder: tempfile::tempdir().unwrap(),
            room,
            serving: Mutex::default(),
            systemd,
            connection,
        };
        daemon.runs(true);
        daemon
    }

    pub fn socket(&self) -> PathBuf {
        self.folder.path().join("tailscale/tailscaled.sock")
    }

    pub fn room(&self) -> MutexGuard<'_, Room> {
        self.room.lock().unwrap()
    }

    /// The folder comes and goes with it, as systemd does that.
    pub fn runs(&self, on: bool) {
        let socket = self.socket();
        let folder = socket.parent().unwrap();
        let mut serving = self.serving.lock().unwrap();
        *serving = None;
        self.room().watchers.clear();
        let _ = std::fs::remove_dir_all(folder);
        if on {
            std::fs::create_dir(folder).unwrap();
            *serving = Some(serve(&socket, &self.room));
        }
    }
}

fn serve(socket: &Path, room: &Arc<Mutex<Room>>) -> JoinSet<()> {
    let listener = UnixListener::bind(socket).unwrap();
    let room = Arc::clone(room);
    let mut serving = JoinSet::new();
    serving.spawn(async move {
        let mut clients = JoinSet::new();
        while let Ok((client, _)) = listener.accept().await {
            let room = Arc::clone(&room);
            clients.spawn(async move { _ = talk(client, room).await });
        }
    });
    serving
}

fn plain(part: &str) -> String {
    let mut bytes = Vec::new();
    let mut rest = part.bytes();
    while let Some(byte) = rest.next() {
        bytes.push(match byte {
            b'%' => {
                let code = [rest.next().unwrap(), rest.next().unwrap()];
                u8::from_str_radix(std::str::from_utf8(&code).unwrap(), 16).unwrap()
            }
            byte => byte,
        });
    }
    String::from_utf8(bytes).unwrap()
}

async fn talk(client: UnixStream, room: Arc<Mutex<Room>>) -> std::io::Result<()> {
    let mut client = BufReader::new(client);
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        if client.read_until(b'\n', &mut head).await? == 0 {
            return Ok(());
        }
    }
    let head = String::from_utf8(head).unwrap();
    let mut lines = head.lines();
    let first: Vec<&str> = lines.next().unwrap().split(' ').collect();
    let [method, path, "HTTP/1.0"] = first[..] else {
        panic!("{head}")
    };
    assert!(head.contains("\r\nHost: local-tailscaled.sock\r\n"));
    let length = lines.find_map(|line| line.strip_prefix("Content-Length: "));
    let mut body = vec![0; length.unwrap_or("0").parse().unwrap()];
    client.read_exact(&mut body).await?;
    let path = path.strip_prefix("/localapi/v0/").unwrap();

    let writes = method != "GET";
    let next = match writes {
        true => {
            let mut room = room.lock().unwrap();
            room.calls += 1;
            room.next.pop_front()
        }
        false => None,
    };
    let denied = match next {
        Some(Next::Never) => std::future::pending().await,
        Some(Next::Deny) => true,
        Some(Next::Wait(mut gate)) => {
            let _ = gate.changed().await;
            false
        }
        None => false,
    };
    if method == "GET" && path.starts_with("watch-ipn-bus?mask=") {
        return watch(client, room).await;
    }
    let mut hears = Vec::new();
    let (code, answer) = loop {
        let mut wait = {
            let mut room = room.lock().unwrap();
            let operator = room.prefs["OperatorUser"] == ME;
            let only = writes || path.starts_with("files/");
            if denied || (only && !operator) {
                break (403, b"access denied\n".to_vec());
            }
            match answer(&mut room, method, path, &body) {
                Some(answer) => break answer,
                None => {
                    // It is told about everything, and looks again.
                    let (tell, wait) = mpsc::unbounded_channel();
                    room.watchers.push(tell);
                    wait
                }
            }
        };
        tokio::select! {
            _ = wait.recv() => {}
            gone = client.read_buf(&mut hears) => return gone.map(|_| ()),
        }
    };
    let head = format!(
        "HTTP/1.0 {code} Whatever\r\nTailscale-Version: 1.106.3\r\ncontent-length: {}\r\n\r\n",
        answer.len()
    );
    client.write_all(head.as_bytes()).await?;
    client.write_all(&answer).await
}

async fn watch(mut client: BufReader<UnixStream>, room: Arc<Mutex<Room>>) -> std::io::Result<()> {
    let (tell, mut messages) = mpsc::unbounded_channel();
    let first = {
        let mut room = room.lock().unwrap();
        room.watchers.push(tell);
        json!({"State": 6, "Prefs": room.prefs, "InitialStatus": room.status(), "Health": room.warnings()})
    };
    let head = "HTTP/1.0 200 OK\r\nContent-Type: application/json\r\n\r\n";
    client
        .write_all(format!("{head}{first}\n").as_bytes())
        .await?;
    let mut hears = Vec::new();
    loop {
        tokio::select! {
            message = messages.recv() => match message {
                Some(message) => {
                    // In two pieces, as they can arrive on a busy computer.
                    let (first, second) = message.split_at(message.len() / 2);
                    client.write_all(first.as_bytes()).await?;
                    client.flush().await?;
                    client.write_all(second.as_bytes()).await?;
                }
                None => return Ok(()),
            },
            _ = client.read_buf(&mut hears) => return Ok(()),
        }
    }
}

/// `None` for something that has no answer yet.
fn answer(room: &mut Room, method: &str, path: &str, body: &[u8]) -> Option<(u16, Vec<u8>)> {
    let sent = || serde_json::from_slice::<Value>(body).unwrap();
    let done = |answer: Result<(), &str>, code| match answer {
        Ok(()) => (204, Vec::new()),
        Err(why) => (code, format!("{why}\n").into_bytes()),
    };
    let parts: Vec<&str> = path.split('/').collect();
    Some(match (method, &parts[..]) {
        ("GET", ["status"]) => {
            room.asked += 1;
            (200, room.status().to_string().into_bytes())
        }
        // The real one leaves out whoever came later.
        ("GET", ["user-profile?id=8"]) => {
            let mira = json!({"ID": 8, "LoginName": "mira.org", "DisplayName": "Mira Lind"});
            (200, mira.to_string().into_bytes())
        }
        ("GET", ["prefs"]) => (200, room.prefs.to_string().into_bytes()),
        ("PATCH", ["prefs"]) => match room.edit(&sent()) {
            Ok(()) => (200, room.prefs.to_string().into_bytes()),
            Err(why) => (400, json!({ "Error": why }).to_string().into_bytes()),
        },
        ("POST", ["start"]) => {
            room.half_out = false;
            room.page.clear();
            // All of it is replaced.
            if let Some(prefs) = sent().get("UpdatePrefs") {
                room.prefs = prefs.clone();
            }
            room.tell_prefs();
            if room.key && room.prefs["WantRunning"] == true {
                room.turn("Starting");
                room.turn("Running");
            }
            (204, Vec::new())
        }
        ("POST", ["login-interactive"]) => {
            // It says so in any case, and tries it afterwards.
            match (room.lost, room.page.is_empty()) {
                (true, _) => {
                    room.pages += 1;
                    let warnings = room.warnings();
                    room.say(json!({"Health": warnings}));
                }
                (false, true) => room.page(),
                (false, false) => {
                    let page = room.page.clone();
                    room.say(json!({"BrowseToURL": page}));
                }
            }
            (204, Vec::new())
        }
        ("POST", ["logout"]) => done(room.log_out(), 500),
        ("PUT", ["file-put", id, name]) => {
            room.sent.push((plain(id), plain(name)));
            (200, b"{}\n".to_vec())
        }
        ("GET", ["files", query]) if query.is_empty() || query.starts_with("?waitsec=") => {
            if room.files.is_empty() && !query.is_empty() {
                return None;
            }
            let all = room.files.iter();
            let all: Vec<Value> = all
                .map(|(name, content)| json!({"Name": name, "Size": content.len()}))
                .collect();
            (200, json!(all).to_string().into_bytes())
        }
        ("GET", ["files", name]) => (200, room.files[&plain(name)].clone()),
        ("DELETE", ["files", name]) => {
            assert!(room.files.remove(&plain(name)).is_some());
            (204, Vec::new())
        }
        other => panic!("nobody told the stand-in about {other:?}"),
    })
}
