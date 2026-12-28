//! What the session hears for its sounds.

use doma_toolkit::*;

const APP: AppInfo = AppInfo {
    id: "files",
    name: "Files",
};

/// Shows a message with this picture, and something else.
struct Files {
    says: Option<&'static str>,
    text: &'static str,
}

impl App for Files {
    type Msg = ();

    fn windows(&self) -> Vec<WindowSpec> {
        let alert = self
            .says
            .map(|_| WindowSpec::alert("alert", "Files", "main"));
        [WindowSpec::new("main", "Files", 300.0, 200.0)]
            .into_iter()
            .chain(alert)
            .collect()
    }

    fn view(&self, window: &str, _: &ViewCx) -> View {
        let buttons = [button("files.ok", "OK"), button("files.no", "Cancel")];
        match self.says {
            Some("thing") if window == "alert" => dialog("folder", [text(self.text)], buttons),
            Some("one") if window == "alert" => {
                let [ok, _] = buttons;
                alert("files.alert", "folder", self.text, "", [ok])
            }
            Some(icon) if window == "alert" => alert("files.alert", icon, self.text, "", buttons),
            // The same picture in a window that isn't a message.
            _ => column([
                icon("error", 32.0),
                button("files.other", "Another text"),
                button("files.close", "Close"),
            ]),
        }
    }

    fn event(&mut self, event: Event, cx: &mut Cx<()>) {
        match (&event.what, event.id.as_str()) {
            (What::Activate, "files.other") => {
                self.text = "Another text";
                cx.sound("trash");
            }
            (What::Activate, "files.close") => self.says = None,
            _ => {}
        }
    }

    fn message(&mut self, _: (), _: &mut Cx<()>) {}
}

fn told(says: &'static str) -> Vec<&'static str> {
    let mut app = Harness::new(APP, |_, _| Files {
        says: Some(says),
        text: "Erase it?",
    });
    app.settle();
    let window = "main";
    app.invoke(window, "files.other", "click", None).unwrap();
    app.settle();
    app.sounds.clone()
}

#[test]
fn a_message_says_what_it_is_once() {
    for (icon, sound) in [
        ("question", "question"),
        ("warn", "warning"),
        ("warning", "warning"),
        ("error", "wrong"),
        // A picture of what it is about, and something to choose.
        ("folder", "question"),
    ] {
        assert_eq!(told(icon), [sound, "trash"], "{icon}");
    }
    // Nothing to answer, and a sheet with a picture.
    for quiet in ["one", "thing"] {
        assert_eq!(told(quiet), ["trash"], "{quiet}");
    }
}
