//! The real one, with a made-up profile service and a made-up guard. Whether the guard believes a window, the tests in `services/guard` say.

use super::*;
use doma_guard::proof::{Connection, HELLO, YES};
use std::io::{BufRead, BufReader};
use std::os::unix::net::UnixListener;
use std::sync::Mutex;
use zbus::message::Header;

#[path = "../../../../crates/fakes/tests/common/ends.rs"]
mod ends;
use ends::{Bus, Temporary};

const WORDS: &str = "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon \
                     abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon art";

/// The names of the connections that somebody has proven to the guard.
type Proven = Arc<Mutex<Vec<String>>>;

/// Asks the owner about everybody who hasn't proven who they are, as the real one does about a window that it can't look into.
struct Service {
    access: Access,
    proven: Proven,
}

impl Service {
    fn knows(&self, header: &Header<'_>) -> Result<(), doma_bus::Error> {
        let sender = header.sender().unwrap().to_string();
        match self.proven.lock().unwrap().contains(&sender) {
            true => Ok(()),
            false => Err(doma_bus::Error::Denied(
                "The owner would be asked now.".into(),
            )),
        }
    }
}

#[zbus::interface(name = "os.doma.Profile1")]
impl Service {
    fn access(&self) -> String {
        serde_json::to_string(&self.access).unwrap()
    }

    fn secrets(&self) -> String {
        "{}".into()
    }

    fn setup(&self) -> String {
        "{}".into()
    }

    fn set_recovery_key(
        &self,
        #[zbus(header)] header: Header<'_>,
        _words: zbus::OwnedFd,
    ) -> Result<(), doma_bus::Error> {
        self.knows(&header)
    }

    fn recover(
        &self,
        #[zbus(header)] header: Header<'_>,
        _words: zbus::OwnedFd,
    ) -> Result<(), doma_bus::Error> {
        self.knows(&header)
    }
}

/// Believes everybody, and writes down whom.
fn guard(listener: UnixListener, proven: Proven) {
    for stream in listener.incoming() {
        let mut stream = stream.unwrap();
        writeln!(stream, "{HELLO}").unwrap();
        let mut lines = BufReader::new(stream.try_clone().unwrap()).lines();
        let own: Connection = serde_json::from_str(&lines.next().unwrap().unwrap()).unwrap();
        writeln!(stream, "7").unwrap();
        assert_eq!(lines.next().unwrap().unwrap(), "7");
        proven.lock().unwrap().push(own.name);
        writeln!(stream, "{YES}").unwrap();
    }
}

/// The owner has said yes to the words in the window of the guard. Nobody asks a second time, about a program that nobody knows.
#[tokio::test]
async fn the_words_get_into_the_profile_without_another_question() {
    let folder = Temporary::new();
    let config = folder.path().join("bus.conf");
    let text = format!(
        "<busconfig><listen>unix:dir={}</listen><policy context=\"default\"><allow send_destination=\"*\"/>\
         <allow receive_sender=\"*\"/><allow own=\"*\"/></policy></busconfig>",
        folder.path().display()
    );
    std::fs::write(&config, text).unwrap();
    let bus = Bus::start(&config, |_| {});
    let proven = Proven::default();
    let socket = folder.path().join("proof.sock");
    let listener = UnixListener::bind(&socket).unwrap();
    let writes = proven.clone();
    std::thread::spawn(move || guard(listener, writes));
    let here = Arc::new(Here {
        bus: Some(bus.address.clone()),
        guard: socket,
    });
    for (access, took) in [
        (Access::NotSetUp, Took::First),
        (Access::NotAllowed, Took::LetIn),
    ] {
        let service = Service {
            access,
            proven: proven.clone(),
        };
        let _service = zbus::connection::Builder::address(bus.address.as_str())
            .serve_at(doma_bus::PROFILE.path, service)
            .name(doma_bus::PROFILE.bus)
            .build()
            .await
            .unwrap();
        let here = here.clone();
        let done = tokio::task::spawn_blocking(move || here.take(WORDS)).await;
        assert_eq!(done.unwrap(), Ok(took));
    }
}
