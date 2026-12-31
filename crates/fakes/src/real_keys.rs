//! The real service of Doma Keys on a virtual screen, with an empty folder and the real guard beside it. Only what systemd and root do is
//! missing: the user of its own, the shelf for the key, and the password from PAM. That one is `amber`, and `keys-wish sign-in` brings
//! another one or the same again. Who a part of Doma is, its name says here.

use crate::screen::Screen;
use doma_keys::door::{self, Peer};
use doma_keys::{Asker, Core, Role, State, fake};
use doma_keys_service::guard::Asks;
use doma_keys_service::service::{Service, Setup, Times};
use doma_keys_service::shelf::Shelf;
use doma_keys_service::{apps, firefox, lock, ssh};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixListener;
use std::sync::Arc;

pub const PASSWORD: &str = "amber";

/// The guard finds out who has started a program. Whether it is a part of Doma goes by the file in a system, and a screen has none.
fn asker(service: &Service, peer: &Peer) -> Asker {
    let process = peer.process();
    let who = service.who(process.clone()).map(|asker| asker.who);
    let asker = Asker::of(who.unwrap_or_default(), Some(process));
    match fake::role_of(peer.pid()) {
        Role::Program => asker,
        role => Asker { role, ..asker },
    }
}

fn sign_in(service: &Arc<Service>, password: &str) -> Result<(), String> {
    let trying = service.begins();
    match service.signed_in(trying, password.as_bytes()) {
        State::Open => Ok(()),
        state => Err(format!("Doma Keys is {state:?} after this password.")),
    }
}

pub async fn serve(screen: &Screen) -> Result<(), String> {
    let sockets = door::folder().ok_or("Doma Keys has no folder for its sockets.")?;
    let state = screen.state.join("keys-of-the-service");
    let odd = |e: std::io::Error| format!("Doma Keys can't start: {e}.");
    std::fs::create_dir_all(sockets.join("firefox")).map_err(odd)?;
    std::fs::create_dir_all(&state).map_err(odd)?;
    let listen = |name: &str| {
        let socket = sockets.join(name);
        // Of one that has ended.
        let _ = std::fs::remove_file(&socket);
        UnixListener::bind(socket).map_err(odd)
    };
    let setup = Setup {
        owner: screen.user.clone(),
        owner_id: rustix::process::getuid().as_raw(),
        computer: "PC".into(),
        boot: screen.name.clone(),
        folder: state,
        closes_with_screen: true,
        add_on: doma_keys::AddOn::Unknown,
        add_on_mark: String::new(),
        times: Times::default(),
    };
    let guard = Asks::new(tokio::runtime::Handle::current());
    let made = Service::new(setup, guard, Shelf::of_systemd(), Vec::new());
    let (service, buses) = made.map_err(odd)?;
    tokio::spawn(lock::watch_permissions(service.clone()));
    tokio::spawn(lock::watch_sessions(service.clone(), buses));

    let (at_ssh, at_firefox, wishes) = (listen("ssh")?, listen("firefox/socket")?, listen("wish")?);
    // The desktop hears of it by this one, so it is the last.
    let owner = listen("owner")?;
    let own = service.clone();
    let serves = move |what: Box<dyn FnOnce(Arc<Service>) -> std::io::Result<()> + Send>| {
        let service = own.clone();
        std::thread::spawn(move || {
            if let Err(error) = what(service) {
                eprintln!("A part of Doma Keys has ended: {error}");
            }
        });
    };
    serves(Box::new(move |service| ssh::serve(at_ssh, service)));
    serves(Box::new(move |service| firefox::serve(at_firefox, service)));
    serves(Box::new(|service| apps::serve(service)));
    serves(Box::new(move |service| {
        let asks = service.clone();
        door::serve(owner, service, move |peer| Some(asker(&asks, peer)))
    }));

    let first = service.clone();
    let signed_in = tokio::task::spawn_blocking(move || sign_in(&first, PASSWORD));
    signed_in.await.map_err(|e| e.to_string())??;
    // Threads of the service ask the guard on this runtime, so it has to go on.
    let ends = tokio::task::spawn_blocking(move || {
        for wish in wishes.incoming().flatten() {
            let mut words = String::new();
            let _ = BufReader::new(&wish).read_line(&mut words);
            let words: Vec<&str> = words.split_whitespace().collect();
            let answer = match words[..] {
                ["sign-in", password] => sign_in(&service, password).err(),
                ["is", state] => {
                    let now = service.status().state;
                    let is_it = format!("{now:?}").eq_ignore_ascii_case(state);
                    (!is_it).then(|| format!("It is {now:?}."))
                }
                _ => Some("The real one can hear: sign-in PASSWORD, or is open".into()),
            };
            let _ = (&wish).write_all(answer.unwrap_or_default().as_bytes());
        }
    });
    ends.await.map_err(|e| e.to_string())
}
