//! What `doma-vm` tells the first program in the machine.

use std::collections::BTreeMap;
use std::net::IpAddr;

use serde::{Deserialize, Serialize};

/// Where the first program finds this, as JSON.
pub const FILE: &str = "/doma-vm.json";
/// The name of the shared folder with everything the machine may read.
pub const SHARED: &str = "doma";
/// Each line of the first program on the console begins with this. The app can write there as well, but only for tests.
pub const SAYS: &str = "doma-vm-init: ";
/// The app is about to start.
pub const STARTS: &str = "the app starts";
/// The app has ended, with this number behind it.
pub const ENDED: &str = "the app has ended with ";
/// The owner of the app in the machine. Files of the computer belong to nobody in there.
pub const USER: u32 = 1000;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Inside {
    /// The parts of the kernel to load, in this order. Files of the parcel that the kernel starts with.
    pub modules: Vec<String>,
    /// The app and its arguments.
    pub command: Vec<String>,
    pub env: BTreeMap<String, String>,
    /// Shows the windows of the machine outside of it.
    pub proxy: String,
    /// The X server, for apps that need one.
    pub xwayland: Option<String>,
    /// The folder with `usr`, `lib64`, `etc` and the like, as programs from elsewhere expect them at the top.
    pub tree: String,
    /// The app is a package, so its `opt`, `etc` and the like belong to the top, too. Its `usr` is above that of the tree already.
    pub is_package: bool,
    /// More links to make, by where they are.
    pub links: BTreeMap<String, String>,
    /// How much its memory may hold of files, in MiB.
    pub files: u64,
    pub network: Option<Network>,
    /// Writes what the app says to the console of the machine.
    pub loud: bool,
}

/// The one cable of the machine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Network {
    /// The machine's own, how many digits of it are the network, and the gateway.
    pub addresses: Vec<(IpAddr, u8, IpAddr)>,
    /// The largest packet.
    pub mtu: u16,
}

/// How long something that the app has left behind may take to open a window. Some apps start another program and end at once.
pub const PATIENCE: std::time::Duration = std::time::Duration::from_secs(10);
