//! What an app remembers when it is stopped, and what becomes of state that another version has written.

use doma_toolkit::*;
use serde::{Deserialize, Serialize};
use serde_json::json;

const NOTES: AppInfo = AppInfo {
    id: "notes",
    name: "Notes",
};

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Notes {
    chosen: Option<usize>,
    second: bool,
}

impl Notes {
    fn new(start: Start, _: &mut Cx<()>) -> Notes {
        start.saved_as()
    }
}

impl App for Notes {
    type Msg = ();

    fn windows(&self) -> Vec<WindowSpec> {
        let mut windows =
            vec![WindowSpec::new("main", "Notes", 300.0, 200.0).min_size(300.0, 200.0)];
        windows.extend(
            self.second
                .then(|| WindowSpec::new("second", "Second", 250.0, 150.0).min_size(250.0, 150.0)),
        );
        windows
    }

    fn view(&self, _: &str, cx: &ViewCx) -> View {
        let selection = self.chosen.map_or(Selection::none(), Selection::one);
        column([
            button("notes.second", "Second window"),
            List::new("notes.list", 500)
                .selection(&selection)
                .show(cx, |at| {
                    row([text(format!("Note {at}"))]).id(format!("notes.{at}"))
                }),
        ])
    }

    fn event(&mut self, event: Event, _: &mut Cx<()>) {
        match (event.id.as_str(), event.what) {
            ("notes.second", What::Activate) => self.second = true,
            ("notes.list", What::Select(selection)) => self.chosen = selection.single(),
            _ => {}
        }
    }

    fn save(&self) -> serde_json::Value {
        serde_json::to_value(self).unwrap_or_default()
    }
}

#[test]
fn windows_come_back_with_their_size_their_place_in_a_list_and_the_keyboard() {
    let mut app = Harness::new(NOTES, Notes::new);
    app.click("notes.second");
    app.activate_window("main");
    app.resize("main", 420.0, 260.0);
    app.scroll("notes.list", 1500.0);
    let visible: Vec<_> = (0..500)
        .filter(|at| app.has(&format!("notes.{at}")))
        .collect();
    let row = format!("notes.{}", visible[visible.len() / 2]);
    app.click(&row);
    let place = app.node(&row).bounds;

    app.restart();
    assert_eq!(app.windows().len(), 2);
    app.activate_window("main");
    assert_eq!(app.size_of("main"), (420.0, 260.0));
    assert_eq!(app.size_of("second"), (250.0, 150.0));
    assert!(app.node(&row).selected);
    assert_eq!(app.node(&row).bounds, place, "scrolled to the same place");
    // The list has the keyboard again.
    app.press("Down");
    assert!(!app.node(&row).selected);
}

#[test]
fn what_an_older_or_newer_version_wrote_does_no_harm() {
    let mut app = Harness::new(NOTES, Notes::new);
    app.click("notes.second");
    app.activate_window("main");
    app.click("notes.3");
    let good = app.saved();

    // A newer version knows more.
    let mut newer = good.clone();
    newer["app"]["folders"] = json!(["Work", "Home"]);
    newer["theme"] = json!({"unknown": true});
    app.restart_with(newer);
    app.activate_window("main");
    assert_eq!(app.windows().len(), 2);
    assert!(app.node("notes.3").selected);

    // An older one knew less.
    app.restart_with(json!({"app": {"chosen": 5}}));
    assert_eq!(app.windows().len(), 1);
    assert!(app.node("notes.5").selected);

    // Nonsense in one place only loses that place.
    for nonsense in [
        json!(null),
        json!("text"),
        json!({"windows": 7, "app": {"chosen": 5}}),
        json!({"app": [1, 2], "windows": [{"key": 3}, null, {"key": "main", "size": "large"}]}),
        json!({"windows": [{"key": "main", "size": [-5.0, 1e30], "controls": {"x": 1}}]}),
    ] {
        app.restart_with(nonsense.clone());
        assert_eq!(app.windows().len(), 1, "{nonsense}");
        let (width, height) = app.size_of("main");
        assert!((1.0..=16_000.0).contains(&width) && (1.0..=16_000.0).contains(&height));
    }
}
