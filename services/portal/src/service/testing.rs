//! Private bus for portal lifetime tests.
use std::{fs, path::Path, time::Duration};

#[path = "../../../../crates/fakes/tests/common/ends.rs"]
mod ends;

pub(super) async fn soon<T>(wait: impl Future<Output = T>) -> T {
    tokio::time::timeout(Duration::from_secs(10), wait)
        .await
        .expect("the watch did not respond")
}

pub(super) fn bus(dir: &Path) -> ends::Bus {
    let config = dir.join("bus.conf");
    fs::write(&config, format!(
        "<busconfig><type>session</type><listen>unix:path={}/bus</listen><policy context=\"default\">\
         <allow send_destination=\"*\" eavesdrop=\"true\"/><allow eavesdrop=\"true\"/>\
         <allow own=\"*\"/></policy></busconfig>", dir.display(),
    )).unwrap();
    ends::Bus::start(&config, |_| {})
}

pub(super) async fn connect(bus: &ends::Bus) -> zbus::Connection {
    zbus::connection::Builder::address(bus.address.as_str())
        .build()
        .await
        .unwrap()
}
