//! What tailscaled says, as a [`TailscaleState`].
//!
//! Its version comes with nixpkgs and not with Doma, and none of this is promised by anybody. So everything that is missing or
//! odd reads as nothing, and an adapter shows less instead of failing.

use super::{Computer, Device, Exit, Offer, Person, Sort, Status, TailscaleState, sort};
use crate::text;
use jiff::Timestamp;
use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::net::IpAddr;

/// Tailscale's own servers. The second one is what people type.
const OWN: [&str; 2] = [
    "https://controlplane.tailscale.com",
    "https://login.tailscale.com",
];

/// The routes of an exit node: everything there is.
pub(super) const EVERYTHING: [&str; 2] = ["0.0.0.0/0", "::/0"];

/// Everything known so far, from the stream of changes and from asking.
#[derive(Debug, Default)]
pub(super) struct Seen {
    /// The whole answer to `status`.
    pub status: Value,
    pub prefs: Value,
    /// Warnings by their code.
    warnings: Map<String, Value>,
    /// People by their ID. Those of devices that came later are only in the stream.
    people: BTreeMap<String, Value>,
    /// The last version of each device that counts here.
    nodes: BTreeMap<String, Value>,
}

impl Seen {
    /// Takes a message of the stream. Returns whether to ask for the status and the settings, in this order. Messages can be
    /// older than the status, and settings from before a sign-out would make no sense beside one from after it.
    ///
    /// Asking can cause messages by itself, and so does a server that sends the same thing again and again. So only what is
    /// different counts.
    pub fn hear(&mut self, mut message: Value) -> bool {
        let mut ask = false;
        let mut part = |name: &str| match message.get_mut(name).map(Value::take) {
            None | Some(Value::Null) => None,
            part => part,
        };
        if let Some(Value::Object(people)) = part("UserProfiles") {
            self.people.extend(people);
        }
        let prefs = part("Prefs");
        ask |= prefs.as_ref().is_some_and(|prefs| *prefs != self.prefs);
        if let Some(mut health) = part("Health") {
            self.warnings = match health.get_mut("Warnings").map(Value::take) {
                Some(Value::Object(warnings)) => warnings,
                _ => Map::new(),
            };
        }
        let this = part("SelfChange").map(|node| ("this".to_owned(), node));
        let others = match part("PeersChanged") {
            Some(Value::Array(others)) => others,
            _ => Vec::new(),
        };
        let others = others
            .into_iter()
            .map(|node| (node["ID"].to_string(), node));
        for (id, node) in this.into_iter().chain(others) {
            let node = what_counts(&node);
            ask |= self.nodes.get(&id) != Some(&node);
            self.nodes.insert(id, node);
        }
        if let Some(Value::Array(gone)) = part("PeersRemoved") {
            for id in gone {
                self.nodes.remove(&id.to_string());
                ask = true;
            }
        }
        for name in ["State", "LoginFinished", "BrowseToURL"] {
            ask |= part(name).is_some();
        }
        if let Some(status) = part("InitialStatus") {
            // This is the first message, and it has everything.
            self.status = status;
            self.prefs = prefs.unwrap_or_default();
            return false;
        }
        ask
    }

    /// The last error of a sign-in, in the words of tailscaled.
    pub fn trouble(&self) -> Option<&str> {
        let warning = self.warnings.get("login-state")?;
        text(&warning["Args"]["error"])
    }

    /// The people whose devices are here, and about whom nothing is known. tailscaled leaves some out of its status.
    pub fn strangers(&self) -> Vec<String> {
        let Value::Object(others) = &self.status["Peer"] else {
            return Vec::new();
        };
        let ids = others.values().filter_map(|other| other["UserID"].as_u64());
        let ids: BTreeSet<String> = ids.filter(|id| *id != 0).map(|id| id.to_string()).collect();
        let known =
            |id: &String| self.status["User"][id].is_object() || self.people.contains_key(id);
        ids.into_iter().filter(|id| !known(id)).collect()
    }

    /// Also if there is nothing to know, so that nobody asks again.
    pub fn know(&mut self, id: String, person: Value) {
        self.people.insert(id, person);
    }

    fn person(&self, id: &Value) -> Option<Person> {
        let id = id.as_u64().filter(|id| *id != 0)?.to_string();
        let found = &self.status["User"][&id];
        let found = if found.is_object() {
            found
        } else {
            self.people.get(&id)?
        };
        let login = shown(&found["LoginName"]);
        let name = Some(shown(&found["DisplayName"])).filter(|name| !name.is_empty());
        let name = name.unwrap_or_else(|| login.clone());
        (!name.is_empty()).then_some(Person { name, login })
    }

    pub fn state(&self) -> TailscaleState {
        let this = &self.status["Self"];
        let network = &self.status["CurrentTailnet"];
        let status = self.status();
        let (name, full_name) = names(this);
        let address = address(this);
        let mut devices = Vec::new();
        if let Value::Object(others) = &self.status["Peer"] {
            devices = others.values().filter_map(|o| self.device(o)).collect();
        }
        sort(&mut devices);

        // By its address, if somebody chose it like that in a terminal and tailscaled hasn't found it yet.
        let id = text(&self.prefs["ExitNodeID"]).or_else(|| text(&self.prefs["ExitNodeIP"]));
        let exit = id.map(|id| {
            let device = devices.iter().find(|device| {
                device.id == id || device.address.is_some_and(|ip| ip.to_string() == id)
            });
            Exit {
                id: device.map_or(id, |device| &device.id).to_owned(),
                name: device.map_or_else(|| text::shown(id.as_bytes()), |d| d.name.clone()),
                works: status == Status::On && device.is_some_and(|d| d.online && d.exit),
            }
        });
        let offers = routes(&self.prefs).any(|route| EVERYTHING.contains(&route));
        let on = status == Status::On;
        TailscaleState {
            available: true,
            unreachable: self.unreachable() && !matches!(status, Status::SigningIn { .. }),
            server: self.server(),
            network: text(&network["Name"]).map(|name| text::shown(name.as_bytes())),
            person: self.person(&this["UserID"]),
            computer: (!full_name.is_empty() || address.is_some()).then(|| Computer {
                name,
                full_name,
                address,
                until: time(&this["KeyExpiry"]),
            }),
            names: network["MagicDNSEnabled"] == true && self.prefs["CorpDNS"] == true,
            devices: if on { devices } else { Vec::new() },
            exit,
            local_network: self.prefs["ExitNodeAllowLANAccess"] == true,
            offer: match (offers, this["ExitNodeOption"] == true) {
                (false, _) => Offer::No,
                (true, false) => Offer::Waiting,
                (true, true) => Offer::Yes,
            },
            incoming: self.prefs["ShieldsUp"] != true,
            problems: self.problems(),
            status,
        }
    }

    fn status(&self) -> Status {
        match self.status["BackendState"].as_str() {
            Some("NeedsLogin") => match text(&self.status["AuthURL"]) {
                // It comes from the server and goes to the browser, so it may be nothing else.
                Some(page) if page.starts_with("https://") || page.starts_with("http://") => {
                    Status::SigningIn { page: page.into() }
                }
                // It keeps the key after a sign-out that didn't reach the server, too.
                _ if self.status["HaveNodeKey"] == true && self.prefs["LoggedOut"] != true => {
                    Status::Expired
                }
                _ => Status::SignedOut,
            },
            Some("NeedsMachineAuth") => Status::Approval,
            Some("Stopped") => Status::Off,
            Some("Running") => Status::On,
            _ => Status::Connecting,
        }
    }

    /// `None` for Tailscale's own.
    fn server(&self) -> Option<String> {
        server(text(&self.prefs["ControlURL"])?)
    }

    fn unreachable(&self) -> bool {
        let lost = ["not-in-map-poll", "map-response-timeout", "network-status"];
        self.trouble().is_some_and(no_connection)
            || lost.iter().any(|code| self.warnings.contains_key(*code))
    }

    fn problems(&self) -> Vec<String> {
        let refused = self.trouble().filter(|why| !no_connection(why));
        let known = [
            // The status says these.
            "login-state",
            "wantrunning-false",
            "warming-up",
            "not-in-map-poll",
            "map-response-timeout",
            "network-status",
            "node-removed",
            // Newer versions come with the system, and not with the command that this one names.
            "update-available",
            "security-update-available",
            "is-using-unstable-version",
        ];
        let others = self
            .warnings
            .iter()
            .filter(|(code, warning)| {
                !known.contains(&code.as_str()) && warning["Severity"] != "low"
            })
            .filter_map(|(_, warning)| text(&warning["Text"]));
        let mut problems: Vec<String> = refused
            .into_iter()
            .chain(others)
            .map(|problem| text::shown(problem.trim().as_bytes()))
            .collect();
        problems.sort();
        problems
    }

    fn device(&self, other: &Value) -> Option<Device> {
        // Somebody else's, who may only connect to this computer.
        if other["ShareeNode"] == true {
            return None;
        }
        let (name, full_name) = names(other);
        let tagged = other["Tags"]
            .as_array()
            .is_some_and(|tags| !tags.is_empty());
        let (sort, system) = system(&other["OS"]);
        let online = other["Online"] == true;
        Some(Device {
            id: text(&other["ID"])?.to_owned(),
            name,
            full_name,
            address: address(other),
            sort,
            system,
            online,
            seen: time(&other["LastSeen"]).filter(|_| !online),
            mine: !tagged && other["UserID"] == self.status["Self"]["UserID"],
            owner: match tagged {
                true => None,
                false => self.person(&other["UserID"]).map(|person| person.name),
            },
            exit: other["ExitNodeOption"] == true,
            files: online && other["TaildropTarget"] == 1,
        })
    }
}

/// The address of a server without its end, or `None` for Tailscale's own.
pub(super) fn server(address: &str) -> Option<String> {
    let address = address.trim_end_matches('/');
    (!OWN.contains(&address)).then(|| text::shown(address.as_bytes()))
}

/// Whether an error is about the way to the server. Go writes `Get "https://…": connection refused` for all of those. What the
/// server itself has said looks different.
pub(super) fn no_connection(why: &str) -> bool {
    ["Get \"", "Post \"", "dial tcp", "deadline exceeded"]
        .iter()
        .any(|part| why.contains(part))
}

/// The routes that this computer offers.
pub(super) fn routes(prefs: &Value) -> impl Iterator<Item = &str> {
    let all = prefs["AdvertiseRoutes"].as_array().into_iter().flatten();
    all.filter_map(Value::as_str)
}

/// `None` for an empty text, too.
pub(super) fn text(value: &Value) -> Option<&str> {
    value.as_str().filter(|text| !text.is_empty())
}

fn shown(value: &Value) -> String {
    text::shown(value.as_str().unwrap_or_default().as_bytes())
}

/// The short name and the whole one, which is empty if the network has none.
fn names(node: &Value) -> (String, String) {
    let full = shown(&node["DNSName"]);
    let full = full.trim_end_matches('.');
    match full.split_once('.') {
        Some((name, _)) => (name.into(), full.into()),
        None if full.is_empty() => (shown(&node["HostName"]), String::new()),
        None => (full.into(), String::new()),
    }
}

fn address(node: &Value) -> Option<IpAddr> {
    let all = node["TailscaleIPs"].as_array()?;
    let all = || all.iter().filter_map(|ip| ip.as_str()?.parse().ok());
    all().find(IpAddr::is_ipv4).or_else(|| all().next())
}

/// Go writes the year 1 where it knows nothing.
fn time(value: &Value) -> Option<Timestamp> {
    let time: Timestamp = value.as_str()?.parse().ok()?;
    (time > Timestamp::UNIX_EPOCH).then_some(time)
}

fn system(value: &Value) -> (Sort, String) {
    let name = shown(value);
    let (sort, known) = match name.to_ascii_lowercase().as_str() {
        "linux" => (Sort::Computer, "Linux"),
        "windows" => (Sort::Computer, "Windows"),
        "macos" => (Sort::Computer, "macOS"),
        "freebsd" => (Sort::Computer, "FreeBSD"),
        "openbsd" => (Sort::Computer, "OpenBSD"),
        "android" => (Sort::Phone, "Android"),
        "ios" => (Sort::Phone, "iOS"),
        "tvos" => (Sort::Other, "tvOS"),
        _ => (Sort::Other, name.as_str()),
    };
    (sort, known.to_owned())
}

/// The parts of a device that make a difference here. In a large network, others change all the time.
fn what_counts(node: &Value) -> Value {
    let parts = [
        "StableID",
        "Name",
        "User",
        "KeyExpiry",
        "Addresses",
        "AllowedIPs",
        "Tags",
        "Online",
        "MachineAuthorized",
        "Expired",
        "CapMap",
    ];
    let about = &node["Hostinfo"];
    let parts = parts.iter().map(|part| node[*part].clone());
    // Without the service `peerapi4`, a device takes no files.
    let more = ["OS", "Services", "ShareeNode"].map(|part| about[part].clone());
    parts.chain(more).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// As tailscaled 1.106.3 says it.
    fn connected() -> Seen {
        let mut seen = Seen::default();
        let first = json!({
            "State": 6,
            "Prefs": {"ControlURL": "https://hs.example.org/", "CorpDNS": true, "ExitNodeID": "2", "ShieldsUp": true,
                "AdvertiseRoutes": null},
            "Health": {"Warnings": null},
            "InitialStatus": {
                "BackendState": "Running", "HaveNodeKey": true, "AuthURL": "",
                "Self": {"ID": "1", "HostName": "localhost", "DNSName": "wren.olive.example.", "OS": "linux", "UserID": 1,
                    "TailscaleIPs": ["fd7a:115c:a1e0::1", "100.64.0.1"], "Online": true, "ExitNodeOption": false},
                "CurrentTailnet": {"Name": "olive.example", "MagicDNSEnabled": true},
                "Peer": {"nodekey:52": {"ID": "2", "HostName": "x", "DNSName": "tern.olive.example.", "OS": "linux",
                    "UserID": 2, "TailscaleIPs": ["100.64.0.2"], "LastSeen": "0001-01-01T00:00:00Z", "Online": true,
                    "ExitNodeOption": true, "TaildropTarget": 9}},
                "User": {"1": {"ID": 1, "LoginName": "ada", "DisplayName": "Ada Example"}}
            }
        });
        assert!(!seen.hear(first));
        seen
    }

    #[test]
    fn reads_what_tailscaled_says() {
        let mut seen = connected();
        // The owner of a device that joined later is only in the stream.
        assert_eq!(seen.state().devices[0].owner, None);
        let bo = json!({"UserProfiles": {"2": {"ID": 2, "LoginName": "bo", "DisplayName": ""}}});
        assert!(!seen.hear(bo));
        let now = seen.state();
        assert_eq!(now.status, Status::On);
        assert_eq!(now.server.as_deref(), Some("https://hs.example.org"));
        assert!(now.names && !now.incoming && !now.unreachable);
        let computer = now.computer.unwrap();
        assert_eq!((computer.name.as_str(), computer.until), ("wren", None));
        assert_eq!(computer.address, Some([100, 64, 0, 1].into()));
        let tern = &now.devices[0];
        assert_eq!(
            (tern.name.as_str(), tern.system.as_str()),
            ("tern", "Linux")
        );
        assert_eq!((tern.owner.as_deref(), tern.mine), (Some("bo"), false));
        assert_eq!((tern.seen, tern.files, tern.exit), (None, false, true));
        let exit = now.exit.unwrap();
        assert_eq!((exit.name.as_str(), exit.works), ("tern", true));
    }

    #[test]
    fn asks_only_about_something_new() {
        let mut seen = connected();
        let node = |online: bool, port: u16| {
            json!({"PeersChanged": [{"ID": 2, "StableID": "2", "Online": online,
                "Endpoints": [format!("192.0.2.1:{port}")]}]})
        };
        assert!(seen.hear(node(true, 1)));
        assert!(!seen.hear(node(true, 2)));
        assert!(seen.hear(node(false, 2)));
        assert!(!seen.hear(json!({"Engine": {"RBytes": 5}, "State": null})));
        assert!(!seen.hear(json!({"PeersChanged": [], "UserProfiles": {}})));
        assert!(seen.hear(json!({"PeersRemoved": [2]})));
        assert!(seen.hear(json!({"State": 4})));
    }

    #[test]
    fn tells_a_server_that_is_gone_from_one_that_says_no() {
        let mut seen = connected();
        let says = |error: &str| {
            json!({"Health": {"Warnings": {
                "login-state": {"Severity": "medium", "Text": "You are logged out.", "Args": {"error": error}},
                "warming-up": {"Severity": "low", "Text": "Please wait."},
                "no-derp-home": {"Severity": "medium", "Text": "No relay."}}}})
        };
        seen.hear(says(
            "fetch control key: Get \"http://127.0.0.1:8080/key?v=152\": dial tcp: connection refused",
        ));
        assert!(seen.state().unreachable);
        assert_eq!(seen.state().problems, ["No relay."]);
        seen.hear(says("invalid key"));
        assert!(!seen.state().unreachable);
        assert_eq!(seen.state().problems, ["No relay.", "invalid key"]);
    }

    #[test]
    fn shows_less_when_something_is_odd() {
        let mut seen = Seen::default();
        seen.hear(json!({"Prefs": 7, "Health": [], "PeersChanged": {}, "InitialStatus": {
            "BackendState": "NeedsLogin", "AuthURL": "file:///etc/passwd", "Self": null, "Peer": [1], "User": "x"}}));
        let now = seen.state();
        assert_eq!(now.status, Status::SignedOut);
        assert!(now.computer.is_none() && now.devices.is_empty() && now.incoming);
    }
}
