//! Every field of the toolkit, for the gallery and the tests.

use std::cell::{Cell, RefCell};

use doma_toolkit::*;

// Only the tests of the fields use this page as an app of its own.
#[allow(dead_code)]
pub const APP: AppInfo = AppInfo {
    id: "writing",
    name: "Fields",
};

pub const DIFF: &str = "\
diff --git a/profile.toml b/profile.toml
index 3a1b2c4..9d8e7f6 100644
--- a/profile.toml
+++ b/profile.toml
@@ -1,9 +1,10 @@
 schema = 1
 
 [appearance]
-wallpaper = \"files/plain-blue.jpg\"
+wallpaper = \"files/harbor.jpg\"
 night-light = true
 
 [apps]
+blender = {}
 firefox = {}
 gimp = {}
@@ -30,3 +31,6 @@ gimp = {}
 [shortcuts]
 \"Super+E\" = \"doma.files\"
+\"Super+B\" = \"blender\"
diff --git a/computers/thinkpad.toml b/computers/thinkpad.toml
new file mode 100644
index 0000000..5b1c2d3
--- /dev/null
+++ b/computers/thinkpad.toml
@@ -0,0 +1,3 @@
+[displays.eDP-1]
+scale = 1.25
+on = true
\\ No newline at end of file
";

pub struct Writing {
    pub name: String,
    pub password: String,
    pub query: String,
    pub address: String,
    pub notes: String,
    pub keys: String,
    pub days: f64,
}

thread_local! {
    /// Everything the app was told, for tests.
    static HEARD: RefCell<Vec<(String, What)>> = const { RefCell::new(Vec::new()) };
    /// Whether the app writes all letters large, whatever is typed.
    pub static LOUD: Cell<bool> = const { Cell::new(false) };
}

/// What the app was told since the last time, without the news about its windows.
#[allow(dead_code)]
pub fn heard() -> Vec<(String, What)> {
    HEARD.take()
}

impl Default for Writing {
    fn default() -> Writing {
        Writing {
            name: "studio-notes.txt".into(),
            password: String::new(),
            query: String::new(),
            address: "git@codeberg.org:studio/doma-profile.git".into(),
            notes: "The lamp leans closer.\n\nOne step. Two. On the third it reaches the edge of the paper and looks \
                    over. Below is the harbor, very far away, and all its lights are on.\n"
                .into(),
            keys: "Super+B".into(),
            days: 7.0,
        }
    }
}

impl Writing {
    fn fields(&self, cx: &ViewCx) -> View {
        let words = |name: &str| text(name).soft().text_right();
        let taken = self.name == "Projects";
        let forms = grid(
            [
                Track::Is(Len::Px(cx.look().size.settings.label)),
                Track::Share(1.0, Len::Px(0.0)),
            ],
            [
                words("Name"),
                text_field("writing.name", self.name.as_str())
                    .name("Name")
                    .select(0..12)
                    .invalid(taken),
                text(""),
                field_note(
                    "writing.name.problem",
                    if taken {
                        "There is one by that name already."
                    } else {
                        ""
                    },
                ),
                words("Password"),
                password_field("writing.password", self.password.as_str()).hint("Password"),
                words("Find"),
                search_field("writing.search", self.query.as_str()).hint("Find an app"),
                words("Address"),
                text_field("writing.address", self.address.as_str())
                    .name("Address")
                    .text(Type::Mono),
                words("Keys"),
                keys_field("writing.keys", self.keys.as_str()).hint("Press the keys"),
                words("Days"),
                row([
                    number_field("writing.days", self.days, 1.0..=365.0)
                        .name("Days")
                        .width(60.0),
                    text("days"),
                ])
                .gap(8.0),
                words("Turned off"),
                text_field("writing.off", "Can't be changed now")
                    .name("Turned off")
                    .disabled(true),
                words("To copy"),
                text_field("writing.fixed", "SHA256:m3Yt9wQa")
                    .name("To copy")
                    .read_only(),
            ],
        )
        .gap(10.0)
        .line_gap(8.0);
        column([
            large_search_field("writing.large", self.query.as_str()).hint("Search"),
            forms,
            text_area("writing.notes", self.notes.as_str())
                .name("Notes")
                .hint("Write something"),
        ])
        .gap(12.0)
        .padding(12.0)
    }
}

impl App for Writing {
    type Msg = ();

    fn windows(&self) -> Vec<WindowSpec> {
        vec![
            WindowSpec::framed("diff", "Diff", Look::built_in().size.open.diff),
            WindowSpec::new("log", "Log", 300.0, 200.0),
            WindowSpec::new("fields", "Fields", 460.0, 470.0),
        ]
    }

    fn view(&self, window: &str, cx: &ViewCx) -> View {
        match window {
            "diff" => column([
                diff_view("writing.diff", DIFF),
                status_bar([label(
                    "writing.count",
                    "3 changes since \u{201c}Warmer evenings\u{201d}",
                )]),
            ]),
            "log" => {
                let log: Vec<String> = (0..5000)
                    .map(|at| format!("{at:>5} a line of the log"))
                    .collect();
                long_text("writing.log", log.join("\n")).name("Log")
            }
            _ => self.fields(cx),
        }
    }

    fn event(&mut self, event: Event, _: &mut Cx<()>) {
        self.hear(event);
    }
}

impl Writing {
    /// Puts what was typed into the state, as every app does.
    pub fn hear(&mut self, event: Event) {
        if let What::Change(Value::Text(text)) = &event.what {
            let field = match event.id.as_str() {
                "writing.name" => &mut self.name,
                "writing.password" => &mut self.password,
                "writing.search" | "writing.large" => &mut self.query,
                "writing.address" => &mut self.address,
                "writing.notes" => &mut self.notes,
                "writing.keys" => &mut self.keys,
                other => panic!("nobody can change \"{other}\""),
            };
            *field = if LOUD.get() {
                text.to_uppercase()
            } else {
                text.clone()
            };
        }
        match (event.id.as_str(), &event.what) {
            ("writing.keys", What::Custom(keys)) => {
                self.keys = keys.as_str().unwrap_or_default().into();
            }
            ("writing.days", What::Change(Value::Number(days))) => self.days = *days,
            _ => {}
        }
        if !event.id.is_empty() {
            HEARD.with_borrow_mut(|heard| heard.push((event.id, event.what)));
        }
    }
}
