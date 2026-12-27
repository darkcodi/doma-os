//! The questions of Share and System Properties over a real bus of their own.

use doma_bus::types::{JobState, ShareRequest};
use doma_share::ask::{Answer, Ask, Code, Failure, News, Passphrase};
use doma_share::fake::{Fake, MIRA, bus};
use doma_share::service::Service;
use doma_share::single::{self, Call};
use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::time::Duration;
use tokio::sync::mpsc;
use tokio::time::timeout;

/// A bus nobody else is on. Ends with the test.
struct Bus {
    daemon: Child,
    address: String,
    _folder: tempfile::TempDir,
}

impl Bus {
    fn start() -> Bus {
        let folder = tempfile::tempdir().unwrap();
        let config = folder.path().join("bus.conf");
        let text = format!(
            r#"<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <listen>unix:dir={}</listen>
  <policy context="default">
    <allow send_destination="*" eavesdrop="true"/>
    <allow receive_sender="*"/>
    <allow own="*"/>
  </policy>
</busconfig>"#,
            folder.path().display()
        );
        std::fs::write(&config, text).unwrap();
        let mut daemon = Command::new("dbus-daemon")
            .arg(format!("--config-file={}", config.display()))
            .args(["--nofork", "--nopidfile", "--print-address"])
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut address = String::new();
        BufReader::new(daemon.stdout.take().unwrap())
            .read_line(&mut address)
            .unwrap();
        Bus {
            daemon,
            address: address.trim().into(),
            _folder: folder,
        }
    }
    async fn connect(&self) -> zbus::Connection {
        let builder = zbus::connection::Builder::address(self.address.as_str());
        builder.build().await.unwrap()
    }
}

impl Drop for Bus {
    fn drop(&mut self) {
        let _ = self.daemon.kill();
        let _ = self.daemon.wait();
    }
}

async fn next(news: &mut mpsc::UnboundedReceiver<News>) -> News {
    timeout(Duration::from_secs(10), news.recv())
        .await
        .expect("news within ten seconds")
        .expect("still listening")
}

struct Pair {
    bus: Bus,
    shared: bus::Shared,
    server: zbus::Connection,
    service: Service,
    news: mpsc::UnboundedReceiver<News>,
}

async fn pair() -> Pair {
    let bus = Bus::start();
    let shared = bus::Shared::new(Fake::default());
    let server = bus::serve(&bus.address, shared.clone()).await.unwrap();
    let (service, listener) = Service::connect(&bus.connect().await).await.unwrap();
    let (tell, news) = mpsc::unbounded_channel();
    tokio::spawn(listener.listen(move |news| {
        let _ = tell.send(news);
    }));
    Pair {
        bus,
        shared,
        server,
        service,
        news,
    }
}

#[tokio::test]
async fn every_question_gets_its_kind_of_answer() {
    let pair = pair().await;
    let service = &pair.service;
    let ask = async |ask: Ask| service.answer(ask).await.unwrap();

    assert!(matches!(ask(Ask::Setup).await, Answer::Setup(s) if s.name == "Animation studio"));
    assert!(matches!(ask(Ask::Status).await, Answer::Status(s) if s.computers.len() == 2));
    assert!(matches!(ask(Ask::Sources).await, Answer::Sources(s) if s.official_build));
    assert!(matches!(ask(Ask::Drives).await, Answer::Drives(d) if d.len() == 1));
    let open = Ask::Open {
        source: MIRA.into(),
        computer: String::new(),
        build: Some("1.0".into()),
    };
    assert!(matches!(ask(open).await, Answer::Opened(o) if o.name == "Music room"));
    let take = Ask::TakeFiles {
        job: "job-1".into(),
        paths: vec!["~/notes.txt".into()],
    };
    assert_eq!(ask(take).await, Answer::Names(vec!["~/notes.txt".into()]));
    assert_eq!(ask(Ask::EndPreview("job-1".into())).await, Answer::Done);
    let show = Ask::Show {
        app: "settings".into(),
        what: vec!["doma:settings/git".into()],
    };
    assert_eq!(ask(show.clone()).await, Answer::Done);
    assert!(pair.shared.fake().done.contains(&show));
}

#[tokio::test]
async fn a_passphrase_arrives_as_a_descriptor() {
    let pair = pair().await;
    let request = ShareRequest {
        form: "bundle".into(),
        extra: vec!["~/.ssh".into()],
        ..ShareRequest::default()
    };
    let passphrase = Passphrase::new("four small boats sail");
    let ask = Ask::Review(request, Some(passphrase));
    let answer = pair.service.answer(ask.clone()).await.unwrap();
    assert!(matches!(answer, Answer::Review(r) if r.extra.len() == 1));
    assert_eq!(pair.shared.fake().done, [ask]);
}

#[tokio::test]
async fn jobs_are_heard_and_errors_keep_their_words() {
    let mut pair = pair().await;
    let answer = pair.service.answer(Ask::Share("review-1".into())).await;
    assert_eq!(answer, Ok(Answer::Name("job-1".into())));
    let job = pair.shared.fake().move_on(|job| job.percent = Some(40));
    bus::tell_job(&pair.server, &job).await.unwrap();
    let News::Job(heard) = next(&mut pair.news).await else {
        panic!("not a job")
    };
    assert_eq!((heard.state, heard.percent), (JobState::Running, Some(40)));

    let text = "There is nothing at https://example.org/x.";
    let open = Ask::Open {
        source: "https://example.org/x".into(),
        computer: String::new(),
        build: None,
    };
    let refused = pair.service.answer(open).await;
    assert_eq!(refused, Err(Failure::new(Code::NotFound, text)));
}

#[tokio::test]
async fn a_service_that_vanishes_is_noticed_and_so_is_its_return() {
    let mut pair = pair().await;
    drop(pair.server);
    assert_eq!(next(&mut pair.news).await, News::Gone);
    let gone = pair.service.answer(Ask::Status).await.unwrap_err();
    assert_eq!(gone.code, Code::Unavailable);
    let _server = bus::serve(&pair.bus.address, pair.shared.clone())
        .await
        .unwrap();
    assert_eq!(next(&mut pair.news).await, News::Back);
    assert!(pair.service.answer(Ask::Status).await.is_ok());
}

/// The service of a Doma from before **Sources** existed.
struct Older;

#[zbus::interface(name = "os.doma.Profile1")]
impl Older {
    fn status(&self) -> String {
        "{}".into()
    }
}

#[tokio::test]
async fn an_older_service_is_not_a_missing_one() {
    let bus = Bus::start();
    let _old = zbus::connection::Builder::address(bus.address.as_str())
        .serve_at(doma_bus::PROFILE.path, Older)
        .name(doma_bus::PROFILE.bus)
        .build()
        .await
        .unwrap();
    let (service, _listener) = Service::connect(&bus.connect().await).await.unwrap();
    assert!(service.answer(Ask::Status).await.is_ok());
    let old = service.answer(Ask::Sources).await.unwrap_err();
    assert_eq!(old.code, Code::Unknown, "{old:?}");
}

#[tokio::test]
async fn a_second_start_goes_to_the_first() {
    let bus = Bus::start();
    let (first, second) = (bus.connect().await, bus.connect().await);
    let args = ["doma:sources?open=".to_string()];
    assert!(
        !single::tell(&second, "about", &args).await.unwrap(),
        "nobody is there yet"
    );
    let (tell, mut calls) = mpsc::unbounded_channel();
    let call = move |call| {
        let _ = tell.send(call);
    };
    single::serve(&first, "about", call).await.unwrap();
    assert!(single::tell(&second, "about", &args).await.unwrap());
    assert!(single::tell(&second, "about", &[]).await.unwrap());
    let mut next = async || {
        timeout(Duration::from_secs(10), calls.recv())
            .await
            .unwrap()
    };
    assert_eq!(next().await, Some(Call::Open(args.to_vec())));
    assert_eq!(next().await, Some(Call::Activate));
}
