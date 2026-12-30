use super::*;
use crate::{App, AppInfo, Cx, Event, Harness, View, ViewCx, What, WindowSpec, button};
use serde::Deserialize;
use serde_json::json;

#[derive(Default, Deserialize)]
#[serde(default)]
struct Choices {
    grouping: bool,
    digits: u32,
}

struct Example {
    choices: Choices,
    work: String,
}

impl App for Example {
    type Msg = ();
    const PREFERENCES: &'static str = "calculator";

    fn preferences(&self) -> Value {
        json!({"grouping": self.choices.grouping, "digits": self.choices.digits})
    }

    fn set_preferences(&mut self, cx: &mut Cx<()>) {
        self.choices = cx.preferences_as();
        // Even a mistaken request while loading mustn't save the defaults.
        cx.preferences_changed();
    }

    fn windows(&self) -> Vec<WindowSpec> {
        vec![WindowSpec::new("main", "Example", 250.0, 100.0)]
    }

    fn view(&self, _: &str, _: &ViewCx) -> View {
        button("toggle", self.choices.grouping.to_string())
    }

    fn event(&mut self, event: Event, cx: &mut Cx<()>) {
        if event.what == What::Activate {
            self.choices.grouping = !self.choices.grouping;
            cx.preferences_changed();
        }
    }

    fn save(&self) -> Value {
        json!({"work": self.work})
    }
}

#[test]
fn preferences_follow_the_profile_independently_of_saved_work() {
    let saved = json!({"app":{"work":"draft", "grouping":false, "digits":7}});
    let mut app = Harness::with_preferences(
        AppInfo {
            id: "example",
            name: "Example",
        },
        1.0,
        saved.clone(),
        Vec::new(),
        json!({"grouping": true}),
        |start, cx| Example {
            choices: cx.preferences_as(),
            work: start.saved.unwrap()["work"].as_str().unwrap().to_owned(),
        },
    );
    assert_eq!(app.node("toggle").name, "true");
    assert_eq!(app.preferences(), json!({"grouping":true, "digits":0}));
    assert_eq!(app.saved()["app"], json!({"work":"draft"}));
    app.set_preferences(json!({"digits": 4}));
    assert_eq!(app.node("toggle").name, "false");
    app.click("toggle");
    app.restart_with(saved);
    assert_eq!(app.preferences(), json!({"grouping":true, "digits":4}));
    app.set_preferences(json!({}));
    app.restart();
    assert_eq!(app.preferences(), json!({"grouping":false, "digits":0}));
    assert_eq!(app.saved()["app"], json!({"work":"draft"}));
}

#[cfg(feature = "shell")]
#[path = "../../../fakes/tests/common/ends.rs"]
mod ends;

#[cfg(feature = "shell")]
mod bus {
    use super::*;
    use crate::app::runtime;
    use std::{
        sync::{Mutex, mpsc},
        time::{Duration, Instant},
    };
    use zbus::object_server::SignalEmitter;

    #[derive(Default)]
    struct State {
        target: String,
        value: Value,
        attempts: Vec<(String, Value, Value)>,
    }

    #[derive(Clone)]
    struct Profile(Arc<Mutex<State>>);

    #[zbus::interface(name = "os.doma.Profile1")]
    impl Profile {
        fn preferences(&self, app: &str) -> (String, String) {
            assert_eq!(app, "calculator");
            let state = self.0.lock().unwrap();
            (state.target.clone(), state.value.to_string())
        }

        fn apply_preferences(
            &self,
            app: &str,
            target: &str,
            before: &str,
            after: &str,
        ) -> zbus::fdo::Result<()> {
            assert_eq!(app, "calculator");
            let mut state = self.0.lock().unwrap();
            let before = serde_json::from_str(before).unwrap();
            let after: Value = serde_json::from_str(after).unwrap();
            state
                .attempts
                .push((target.to_owned(), before, after.clone()));
            if target != state.target {
                return Err(zbus::fdo::Error::Failed("Profile changed".into()));
            }
            state.value = after;
            Ok(())
        }

        #[zbus(signal)]
        async fn changed(emitter: &SignalEmitter<'_>, keys: Vec<String>) -> zbus::Result<()>;
    }

    #[test]
    fn preferences_keep_the_order_of_edits_and_their_original_profile_until_quit() {
        let folder = tempfile::tempdir().unwrap();
        let config = folder.path().join("bus.conf");
        std::fs::write(
            &config,
            format!(
                r#"<busconfig><type>session</type><listen>unix:path={}/bus</listen>
            <policy context="default"><allow send_destination="*" eavesdrop="true"/>
            <allow eavesdrop="true"/><allow own="*"/></policy></busconfig>"#,
                folder.path().display(),
            ),
        )
        .unwrap();
        let bus = ends::Bus::start(&config, |_| {});
        let address = bus.address.clone();
        let state = Arc::new(Mutex::new(State {
            target: "one".into(),
            value: json!({}),
            ..State::default()
        }));
        let service = runtime().block_on(async {
            zbus::connection::Builder::address(address.as_str())
                .name(doma_bus::PROFILE.bus)
                .serve_at(doma_bus::PROFILE.path, Profile(state.clone()))
                .build()
                .await
                .unwrap()
        });
        let mut link = live::Link::open("calculator", async move {
            zbus::connection::Builder::address(address.as_str())
                .build()
                .await
        });
        let (wake, woke) = mpsc::channel();
        assert!(
            link.wake
                .set(Arc::new(move || {
                    let _ = wake.send(());
                }))
                .is_ok()
        );
        let refresh = |link: &mut live::Link| {
            let end = Instant::now() + Duration::from_secs(5);
            while !link.refresh() {
                woke.recv_timeout(end.saturating_duration_since(Instant::now()))
                    .unwrap();
            }
            link.snapshot.as_ref().unwrap().value.clone()
        };
        let first = json!({"digit-grouping": true});
        let second = json!({"digit-grouping": false});
        assert_eq!(link.snapshot.as_ref().unwrap().value, json!({}));
        // Another window changed the same setting.
        state.lock().unwrap().value = first.clone();
        runtime().block_on(async {
            let emitter = SignalEmitter::new(&service, doma_bus::PROFILE.path).unwrap();
            Profile::changed(&emitter, vec!["preferences.calculator".into()])
                .await
                .unwrap();
        });
        assert_eq!(refresh(&mut link), first);
        // The service switched just before the click. No signal has arrived yet.
        {
            let mut state = state.lock().unwrap();
            state.target = "two".into();
            state.value = json!({});
        }
        link.write(Arc::new(first.clone()), Arc::new(second.clone()));
        assert_eq!(refresh(&mut link), json!({}));
        link.write(Arc::new(second.clone()), Arc::new(first.clone()));
        link.write(Arc::new(first.clone()), Arc::new(second.clone()));
        drop(link);
        let state = state.lock().unwrap();
        assert_eq!(
            state.attempts,
            vec![
                ("one".into(), first.clone(), second.clone()),
                ("two".into(), second.clone(), first.clone()),
                ("two".into(), first, second.clone()),
            ]
        );
        assert_eq!(state.value, second);
    }
}
