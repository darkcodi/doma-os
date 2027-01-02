//! Real private PipeWire, synthetic devices and a stand-in for the root
//! registration. Both the kernel peer pidfd and the security context are real.

use super::*;
use doma_launch_proof::Identity;
use std::sync::atomic::{AtomicU64, Ordering};
use tokio::io::AsyncReadExt;
use tokio::process::{Child, Command};
use tokio::time::timeout;

struct Answers(watch::Receiver<(App, Everywhere)>);

impl Gate for Answers {
    fn look(&self, request: &Request) -> Verdict {
        let state = self.0.borrow();
        let kind = match request {
            Request::Microphone => Kind::Microphone,
            Request::Camera => Kind::Camera,
            _ => panic!("unexpected request"),
        };
        match state.0.level(kind) {
            Level::Yes => Verdict::Yes,
            Level::No => Verdict::No,
            Level::Ask => Verdict::Ask,
        }
    }
    fn ask(&self, _: Request) -> Asking {
        panic!("a decided question")
    }
}

struct Launch {
    socket: PathBuf,
    sound: Sound,
    answers: watch::Sender<(App, Everywhere)>,
    member: Arc<AtomicU64>,
}

impl Launch {
    async fn new(computer: &Computer, group: u64, mic: Level, video: Level) -> Self {
        let who = Identity {
            app: "org.example.Call".into(),
            group,
        };
        let socket = computer.path(&format!("capture-{group}"));
        let door = UnixListener::bind(&socket).unwrap();
        let mut app = App {
            app: who.app.clone(),
            ..App::default()
        };
        app.levels.insert(Kind::Microphone, mic);
        app.levels.insert(Kind::Camera, video);
        let (answers, now) = watch::channel((app, Everywhere::default()));
        let member = Arc::new(AtomicU64::new(group));
        let registration = member.clone();
        let sound = timeout(
            PATIENCE,
            managed::serve(
                Some(computer.path("pipewire-0")),
                door,
                who.clone(),
                Arc::new(Answers(now.clone())),
                now,
                move |_| {
                    Ok(Some(Identity {
                        group: registration.load(Ordering::SeqCst),
                        ..who.clone()
                    }))
                },
            ),
        )
        .await
        .unwrap()
        .unwrap();
        Self {
            socket,
            sound,
            answers,
            member,
        }
    }

    fn command(&self, computer: &Computer, name: &str) -> Command {
        let mut cmd = Command::from(computer.command(Path::new(name)));
        cmd.env("PIPEWIRE_REMOTE", &self.socket)
            .env(
                "PIPEWIRE_PROPS",
                "{ application.process.id = 1 application.name = 'Another app' }",
            )
            .kill_on_drop(true)
            .stdout(Stdio::piped());
        cmd
    }

    async fn devices(&self, computer: &Computer) -> (bool, bool) {
        let dump = timeout(PATIENCE / 4, self.command(computer, "pw-dump").output())
            .await
            .unwrap()
            .unwrap();
        let text = String::from_utf8(dump.stdout).unwrap();
        assert!(dump.status.success(), "{text}");
        assert!(!text.contains("\"speaker\""));
        (text.contains("\"tone\""), text.contains("\"bars\""))
    }

    async fn record(&self, computer: &Computer) -> Child {
        let mut child = self
            .command(computer, "pw-cat")
            .args([
                "--record",
                "--raw",
                "--target",
                "tone",
                "--rate",
                "48000",
                "--channels",
                "2",
                "-",
            ])
            .spawn()
            .unwrap();
        let mut samples = [0; 8192];
        timeout(
            PATIENCE / 4,
            child.stdout.as_mut().unwrap().read_exact(&mut samples),
        )
        .await
        .unwrap()
        .unwrap();
        assert!(
            samples.iter().any(|&sample| sample != 0),
            "the virtual tone"
        );
        child
    }
}

async fn stopped(mut child: Child) {
    timeout(PATIENCE / 4, async {
        tokio::io::copy(child.stdout.as_mut().unwrap(), &mut tokio::io::sink())
            .await
            .unwrap();
        child.wait().await.unwrap();
    })
    .await
    .expect("recording continued");
}

#[tokio::test]
async fn separate_launches_see_opposite_devices() {
    let Some(computer) = Computer::with_camera(true) else {
        return;
    };
    let mic = Launch::new(&computer, 7, Level::Yes, Level::No).await;
    let video = Launch::new(&computer, 8, Level::No, Level::Yes).await;
    assert_eq!(mic.devices(&computer).await, (true, false));
    assert_eq!(video.devices(&computer).await, (false, true));
    mic.member.store(8, Ordering::SeqCst);
    let attempt = timeout(PATIENCE / 4, mic.command(&computer, "pw-dump").output())
        .await
        .unwrap()
        .unwrap();
    assert!(!String::from_utf8_lossy(&attempt.stdout).contains("\"tone\""));
}

#[tokio::test]
async fn refusal_and_service_loss_cut_a_live_recording() {
    let Some(computer) = Computer::with_camera(true) else {
        return;
    };
    let launch = Launch::new(&computer, 7, Level::Yes, Level::No).await;
    let call = launch.record(&computer).await;
    launch
        .answers
        .send_modify(|state| state.1.microphone_off = true);
    stopped(call).await;
    assert_eq!(launch.devices(&computer).await, (false, false));
    launch
        .answers
        .send_modify(|state| state.1.microphone_off = false);
    let call = launch.record(&computer).await;
    drop(launch.answers);
    stopped(call).await;
    assert!(UnixStream::connect(&launch.socket).is_err());
    drop(launch.sound);
}

#[tokio::test]
async fn renewal_rechecks_the_launch_and_dropping_the_broker_cuts_the_stream() {
    let Some(computer) = Computer::with_camera(true) else {
        return;
    };
    let launch = Launch::new(&computer, 7, Level::Yes, Level::No).await;
    let call = launch.record(&computer).await;
    launch.member.store(8, Ordering::SeqCst);
    launch.answers.send_modify(|state| {
        state.0.levels.insert(Kind::Camera, Level::Yes);
    });
    stopped(call).await;
    launch.member.store(7, Ordering::SeqCst);
    let mut temporary = launch.record(&computer).await;
    temporary.kill().await.unwrap();
    let call = launch.record(&computer).await;
    drop(launch.sound);
    stopped(call).await;
    assert!(UnixStream::connect(&launch.socket).is_err());
}
