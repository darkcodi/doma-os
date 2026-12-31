//! A program that opens as many connections as it can. A socket at which nobody answers any more takes the whole service along, and after a few
//! times systemd doesn't start it again. Then nobody has their keys.
//!
//! It is a file of its own, because the limit belongs to the whole process.

use doma_key_programs::wire::Writer;
use doma_keys::fake::{Fake, asker};
use doma_keys::{Client, Core, Role, door};
use doma_keys_service::ssh;
use rustix::process::{Resource, getrlimit, setrlimit};
use std::io::{Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::sync::Arc;
use std::thread;
use std::time::Duration;

fn crowd(socket: &Path) {
    let mut all = Vec::new();
    // Until there is no number left for another file, here and in the service.
    while let Ok(stream) = UnixStream::connect(socket) {
        all.push(stream);
        assert!(all.len() < 1000);
    }
}

#[test]
fn a_crowd_at_the_door_ends_nothing() {
    let folder = tempfile::tempdir().unwrap();
    let core: Arc<dyn Core> = Arc::new(Fake::new());
    let (agent, owner) = (folder.path().join("ssh"), folder.path().join("owner"));
    let listener = UnixListener::bind(&agent).unwrap();
    let own = core.clone();
    thread::spawn(move || ssh::serve(listener, own));
    let listener = UnixListener::bind(&owner).unwrap();
    thread::spawn(move || door::serve(listener, core, |_| Some(asker(Role::Window))));
    let mut limit = getrlimit(Resource::Nofile);
    limit.current = Some(64);
    setrlimit(Resource::Nofile, limit).unwrap();

    for _ in 0..3 {
        crowd(&agent);
        let mut ssh = UnixStream::connect(&agent).expect("the agent has ended");
        ssh.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
        ssh.write_all(&Writer::default().string(&[11]).0).unwrap();
        let mut answer = [0; 5];
        ssh.read_exact(&mut answer).expect("the agent has ended");
        assert_eq!(answer[4], 12);
        crowd(&owner);
        let status = Client::at(&owner).unwrap().status().unwrap();
        assert!(status.is_open());
    }
}
