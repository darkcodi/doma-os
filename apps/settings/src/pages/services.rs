//! Services: switches for what runs in the background.

use super::scope::Scope;
use crate::desk::{Desk, Reach};
use crate::page::{Cx, Page};
use crate::view;
use doma_bus::types::PendingState;
use doma_profile::Change;
use doma_toolkit::{Event, View, ViewCx};
use serde_json::{Value, json};

/// A switch as the page shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Service {
    /// The last part of the control's ID: `printing` in `settings.service.printing`.
    pub id: &'static str,
    /// The setting it changes.
    pub key: &'static str,
    pub name: &'static str,
    pub about: &'static str,
    /// `None` until the profile is there.
    pub on: Option<bool>,
    /// Where a change stands that isn't active yet.
    pub note: Option<&'static str>,
}

const SERVICES: &[(&str, &str, &str, &str)] = &[
    (
        "printing",
        "services.printing",
        "Printing",
        "Finds printers on your network",
    ),
    (
        "ssh",
        "services.remote-sign-in",
        "Sign-in from other computers",
        "Lets you in with your key, from the terminal",
    ),
    (
        "tailscale",
        "services.tailscale",
        "Private network",
        "Reaches your computers from anywhere, with Tailscale",
    ),
    (
        "search-index",
        "services.search-index",
        "Index files for Search",
        "Finds words inside your documents",
    ),
];

pub struct Services {
    pub scope: Scope,
}

impl Services {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Services {
        Services {
            scope: Scope::new("services"),
        }
    }

    /// The switches that this Doma build has.
    pub fn list(&self, desk: &Desk) -> Vec<Service> {
        SERVICES
            .iter()
            .filter(|(_, key, ..)| doma_profile::setting_for(key).is_some())
            .map(|&(id, key, name, about)| Service {
                id,
                key,
                name,
                about,
                on: desk.setup().map(|setup| is_on(setup, key)),
                note: note(desk, key),
            })
            .collect()
    }

    /// A click on a switch.
    pub fn toggle(&mut self, id: &str, desk: &Desk, cx: &mut Cx<()>) {
        let switch = self.list(desk).into_iter().find(|s| s.id == id);
        if let Some(Service {
            key, on: Some(on), ..
        }) = switch
        {
            cx.apply(vec![Change::Set {
                key: key.into(),
                value: (!on).into(),
                computers: self.scope.computers(desk),
            }]);
        }
    }

    pub fn choose(&mut self, reach: Reach, desk: &Desk, cx: &mut Cx<()>) {
        match (reach, desk.setup()) {
            (Reach::All, Some(setup)) => self.scope.for_all(desk, cx, |key| {
                Some(Change::Set {
                    key: key.into(),
                    value: is_on(setup, key).into(),
                    computers: desk.reach(Reach::All),
                })
            }),
            (Reach::All, None) => {}
            (Reach::Here, _) => self.scope.only_here(),
        }
    }
}

fn is_on(setup: &doma_profile::Setup, key: &str) -> bool {
    let name = key.strip_prefix("services.").unwrap_or(key);
    setup.services.get(name).copied().unwrap_or(false)
}

fn note(desk: &Desk, key: &str) -> Option<&'static str> {
    let pending = &desk.status().pending;
    let change = pending.iter().find(|p| p.difference.key == key)?;
    Some(match change.state {
        PendingState::Waiting | PendingState::Built => "Not active yet",
        PendingState::Building => "Building",
        PendingState::Failed => "Didn't work. See Your changes",
        PendingState::NeedsRestart => "Active after a restart",
        PendingState::NeedsSignIn => "Active after you sign in again",
    })
}

impl Page for Services {
    type Msg = ();

    fn key(&self) -> &'static str {
        "services"
    }

    fn show(&mut self, _: &Desk, _: &mut Cx<()>) {}

    fn message(&mut self, _: (), _: &Desk, _: &mut Cx<()>) {}

    fn go_to(&mut self, place: &str, desk: &Desk, _: &mut Cx<()>) -> Option<String> {
        let there = self.list(desk).iter().any(|s| s.id == place);
        there.then(|| format!("settings.service.{place}"))
    }

    fn save(&self) -> Value {
        json!({ "only-here": self.scope.save() })
    }

    fn restore(&mut self, saved: &Value) {
        self.scope.restore(saved["only-here"] == true);
    }

    fn view(&self, desk: &Desk, _: &ViewCx) -> View {
        view::services::view(self, desk)
    }

    fn event(&mut self, event: &Event, desk: &Desk, cx: &mut Cx<()>) {
        view::services::event(self, event, desk, cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::News;
    use crate::testing::{Bench, Fake, PROFILE};
    use doma_bus::types::Pending;
    use doma_profile::{Activation, Difference};

    fn bench() -> Bench {
        Bench::of(Services::new())
    }

    fn list(bench: &Bench) -> Vec<Service> {
        bench.page::<Services>().list(bench.frame.desk())
    }

    fn on(bench: &Bench, id: &str) -> Option<bool> {
        list(bench).iter().find(|s| s.id == id).unwrap().on
    }

    fn reach(bench: &Bench) -> Reach {
        bench.page::<Services>().scope.reach(bench.frame.desk())
    }

    fn toggle(bench: &mut Bench, id: &str) {
        bench.on::<Services>(|page, desk, cx| page.toggle(id, desk, cx));
    }

    #[test]
    fn shows_the_switches_before_the_profile_is_there() {
        let fake = Fake::new();
        fake.hold("setup");
        let mut bench = Bench::new(fake, vec![Box::new(Services::new())]);
        bench.settle();
        assert_eq!(on(&bench, "printing"), None);
        // A click on a switch without a value does nothing.
        toggle(&mut bench, "printing");
        bench.fake.release("setup");
        bench.settle();
        assert_eq!(on(&bench, "printing"), Some(true));
        assert_eq!(on(&bench, "ssh"), Some(false));
        assert!(bench.fake.sent("apply").is_empty());
    }

    #[test]
    fn a_switch_changes_the_profile_and_asks_for_a_build() {
        let mut bench = bench();
        toggle(&mut bench, "tailscale");
        assert_eq!(on(&bench, "tailscale"), Some(true));
        bench.settle();
        assert_eq!(on(&bench, "tailscale"), Some(true));
        assert!(bench.fake.file("doma.toml").contains("tailscale = true"));
        assert_eq!(bench.fake.sent("build").len(), 1);
    }

    #[test]
    fn sign_in_from_elsewhere_has_the_name_of_the_profile_behind_it() {
        let mut bench = bench();
        toggle(&mut bench, "ssh");
        bench.settle();
        assert!(
            bench
                .fake
                .file("doma.toml")
                .contains("remote-sign-in = true")
        );
    }

    #[test]
    fn only_on_this_computer_and_back() {
        let mut bench = bench();
        assert_eq!(reach(&bench), Reach::All);
        bench.on::<Services>(|page, desk, cx| page.choose(Reach::Here, desk, cx));
        assert_eq!(reach(&bench), Reach::Here);
        toggle(&mut bench, "printing");
        bench.settle();
        assert_eq!(on(&bench, "printing"), Some(false));
        assert!(bench.fake.file("doma.toml").contains("printing = true"));
        assert!(
            bench
                .fake
                .file("hosts/desktop/doma.toml")
                .contains("printing = false")
        );
        // It still says so after a restart of Settings, because the profile does.
        let again = Bench::start(
            bench.fake.clone(),
            vec![Box::new(Services::new())],
            None,
            &[],
        );
        let mut again = again;
        again.settle();
        assert_eq!(reach(&again), Reach::Here);

        bench.on::<Services>(|page, desk, cx| page.scope.same_as_others(desk, cx));
        assert_eq!(reach(&bench), Reach::All);
        bench.settle();
        assert_eq!(on(&bench, "printing"), Some(true));
        assert!(
            !bench
                .fake
                .file("hosts/desktop/doma.toml")
                .contains("printing")
        );
    }

    #[test]
    fn what_was_only_here_can_become_everybodys() {
        let mut bench = bench();
        bench.on::<Services>(|page, desk, cx| page.choose(Reach::Here, desk, cx));
        toggle(&mut bench, "printing");
        bench.settle();
        bench.on::<Services>(|page, desk, cx| page.choose(Reach::All, desk, cx));
        assert_eq!(reach(&bench), Reach::All);
        assert_eq!(on(&bench, "printing"), Some(false));
        bench.settle();
        assert_eq!(on(&bench, "printing"), Some(false));
        assert!(bench.fake.file("doma.toml").contains("printing = false"));
        assert!(
            !bench
                .fake
                .file("hosts/desktop/doma.toml")
                .contains("printing")
        );
    }

    #[test]
    fn with_a_single_computer_there_is_nothing_to_choose() {
        let mut bench = Bench::new(
            Fake::with(PROFILE, &["desktop"]),
            vec![Box::new(Services::new())],
        );
        bench.settle();
        bench.on::<Services>(|page, desk, cx| page.choose(Reach::Here, desk, cx));
        assert_eq!(reach(&bench), Reach::All);
        toggle(&mut bench, "printing");
        bench.settle();
        assert!(bench.fake.file("doma.toml").contains("printing = false"));
    }

    #[test]
    fn says_where_a_change_stands() {
        let mut bench = bench();
        bench.fake.world().status.pending = vec![Pending {
            difference: Difference {
                key: "services.tailscale".into(),
                text: "Private network turned on".into(),
                activation: Activation::Rebuild,
                sensitive: false,
                computers: vec![],
            },
            state: PendingState::Building,
            snapshot: None,
            error: None,
            log: None,
        }];
        bench.fake.tell(News::Status);
        bench.settle();
        let notes: Vec<_> = list(&bench).iter().map(|s| (s.id, s.note)).collect();
        assert!(notes.contains(&("tailscale", Some("Building"))));
        assert!(notes.contains(&("printing", None)));
    }

    #[test]
    fn search_leads_to_a_switch() {
        let mut bench = Bench::start(
            Fake::new(),
            vec![Box::new(Services::new())],
            None,
            &["doma:settings/services/ssh"],
        );
        bench.settle();
        assert_eq!(bench.focused.as_deref(), Some("settings.service.ssh"));
    }

    #[test]
    fn a_choice_outlives_a_restart() {
        let mut bench = bench();
        bench.on::<Services>(|page, desk, cx| page.choose(Reach::Here, desk, cx));
        let saved = bench.frame.save();
        let mut again = Bench::start(
            Fake::new(),
            vec![Box::new(Services::new())],
            Some(&saved),
            &[],
        );
        again.settle();
        assert_eq!(reach(&again), Reach::Here);
        // Something else in the file is no reason to fail.
        let odd = json!({"page": 7, "pages": {"services": ["what"]}});
        Bench::start(
            Fake::new(),
            vec![Box::new(Services::new())],
            Some(&odd),
            &[],
        );
    }
}
