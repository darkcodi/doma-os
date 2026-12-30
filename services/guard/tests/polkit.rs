//! What the guard says to polkit, with a made-up polkit and logind. `vm-guard` has the real ones.

mod common;

use common::{Computer, soon};
use doma_guard::Answer;
use doma_guard_service::polkit;
use std::collections::HashMap;
use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};
use zbus::{OwnedObjectPath, OwnedVariant, Variant};

type Subject = (String, HashMap<String, OwnedVariant>);

/// Remembers who has registered, and which questions were answered with a yes.
struct Polkit {
    registered: UnboundedSender<(String, String)>,
    agreed: UnboundedSender<(u32, String)>,
}

#[zbus::interface(name = "org.freedesktop.PolicyKit1.Authority")]
impl Polkit {
    #[allow(clippy::type_complexity)]
    fn enumerate_actions(
        &self,
        _locale: &str,
    ) -> Vec<(
        String,
        String,
        String,
        String,
        String,
        String,
        u32,
        u32,
        u32,
        HashMap<String, String>,
    )> {
        let action = |id: &str, active| {
            let no = String::new;
            (
                id.into(),
                no(),
                no(),
                no(),
                no(),
                no(),
                2,
                2,
                active,
                HashMap::new(),
            )
        };
        vec![action("os.example.free", 5), action("os.example.root", 4)]
    }

    fn register_authentication_agent(
        &self,
        #[zbus(header)] header: zbus::message::Header<'_>,
        subject: Subject,
        _locale: &str,
        path: &str,
    ) {
        let session = String::try_from(subject.1["session-id"].try_clone().unwrap()).unwrap();
        assert_eq!((&*subject.0, &*session), ("unix-session", "3"));
        let _ = self
            .registered
            .send((header.sender().unwrap().to_string(), path.into()));
    }

    fn authentication_agent_response2(&self, user: u32, cookie: &str, identity: Subject) {
        assert_eq!(identity.0, "unix-user");
        let _ = self.agreed.send((user, cookie.into()));
    }
}

struct Logind;

#[zbus::interface(name = "org.freedesktop.login1.Manager")]
impl Logind {
    fn list_sessions(&self) -> Vec<(String, u32, String, String, OwnedObjectPath)> {
        let me = rustix::process::getuid().as_raw();
        let path = OwnedObjectPath::try_from("/session").unwrap();
        vec![
            ("3".into(), me, "sam".into(), "seat0".into(), path.clone()),
            ("4".into(), me + 1, "greeter".into(), "seat0".into(), path),
        ]
    }

    #[zbus(signal)]
    async fn session_removed(
        emitter: &zbus::object_server::SignalEmitter<'_>,
        id: String,
        path: OwnedObjectPath,
    ) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn session_new(
        emitter: &zbus::object_server::SignalEmitter<'_>,
        id: String,
        path: OwnedObjectPath,
    ) -> zbus::Result<()>;
}

async fn connect(computer: &Computer) -> zbus::Connection {
    let builder = zbus::connection::Builder::address(computer.address.as_str());
    builder.build().await.unwrap()
}

/// Asks the agent as polkit does.
async fn begins(
    bus: &zbus::Connection,
    agent: &(String, String),
    cookie: &str,
) -> zbus::Result<()> {
    let me = rustix::process::getuid().as_raw();
    let pid = std::process::id().to_string();
    let details = HashMap::from([("polkit.subject-pid", pid.as_str()), ("unit", "x.service")]);
    let identities = vec![("unix-user", HashMap::from([("uid", Variant::from(me))]))];
    let question = (
        "os.example.root",
        "Manage services",
        "",
        details,
        cookie,
        identities,
    );
    let interface = Some("org.freedesktop.PolicyKit1.AuthenticationAgent");
    let (name, path) = (agent.0.as_str(), agent.1.as_str());
    let answer = bus.call_method(
        Some(name),
        path,
        interface,
        "BeginAuthentication",
        &question,
    );
    answer.await.map(drop)
}

#[tokio::test]
async fn a_click_answers_polkit() {
    let mut computer = Computer::new(&[common::NOT_YET]).await;
    let (registered, mut agents) = unbounded_channel();
    let (agreed, mut yes) = unbounded_channel();
    let builder = zbus::connection::Builder::address(computer.address.as_str());
    let bus = builder
        .serve_at(
            "/org/freedesktop/PolicyKit1/Authority",
            Polkit { registered, agreed },
        )
        .serve_at("/org/freedesktop/login1", Logind)
        .name("org.freedesktop.login1")
        .name("org.freedesktop.PolicyKit1")
        .build()
        .await
        .unwrap();
    let socket = computer.path("polkit.sock");
    computer
        .start(&["--polkit", socket.to_str().unwrap()])
        .await;
    let agent = soon("an agent", agents.recv()).await.unwrap();

    for (click, agrees) in [("once", true), ("no", false)] {
        let (own, to) = (bus.clone(), agent.clone());
        let asking = tokio::spawn(async move { begins(&own, &to, click).await });
        let (kind, shown) = computer.shows().await;
        assert_eq!(kind, "root");
        let facts = shown["question"]["facts"].to_string();
        assert!(
            facts.contains("Manage services") && facts.contains("x.service"),
            "{facts}"
        );
        computer.clicks(click);
        assert_eq!(soon("an answer", asking).await.unwrap().is_ok(), agrees);
        let answered = yes.try_recv().ok();
        assert_eq!(
            answered,
            agrees.then(|| (rustix::process::getuid().as_raw(), click.to_owned()))
        );
    }

    // Any program can call the agent, and could show one thing for another.
    let stranger = connect(&computer).await;
    let refused = begins(&stranger, &agent, "3").await.unwrap_err();
    assert!(
        refused.to_string().contains("Only polkit asks here"),
        "{refused}"
    );

    // The rule: what everybody may do stays as it is, and the rest needs a click. A test isn't what somebody types.
    let ask = |action: &'static str, pid: u32| {
        let socket = socket.clone();
        let work = move || polkit::ask(&socket, action, pid as i32).unwrap();
        tokio::task::spawn_blocking(work)
    };
    let me = std::process::id();
    assert_eq!(ask("os.example.free", me).await.unwrap(), "");
    assert_eq!(ask("os.example.root", me).await.unwrap(), "auth_admin");
    assert_eq!(
        ask("org.freedesktop.NetworkManager.network-control", me)
            .await
            .unwrap(),
        ""
    );
    assert_eq!(
        ask("os.example.root", u32::MAX / 2).await.unwrap(),
        "",
        "nobody"
    );
    let log = computer.log().await;
    let answers: Vec<Answer> = log.iter().map(|line| line.answer).collect();
    assert_eq!(answers, [Answer::No, Answer::Once]);
}
