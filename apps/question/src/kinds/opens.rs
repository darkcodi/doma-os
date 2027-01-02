//! An app wants to open kinds of links or files. `services/session-manager/src/takeover` asks.
//!
//! In: `{"app":"ChatGPT","icon":"chatgpt","kinds":[{"kind":"Web addresses","now":"Firefox"}],"more":0}`. `now` is `null` if no app opens
//! them. So many `more` kinds aren't in the list, and stay as they are.
//!
//! Out: `{"answer":"use","kinds":[0],"quiet":false}` with the places of those that somebody has ticked, or `{"answer":"keep","quiet":true}`.
//! Closing the window keeps everything as it is.

use crate::sheet::{Button, Kind, Part, Reply, Sheet};
use doma_ask::{view::Icon, words};
use serde::Deserialize;
use serde_json::{Value, json};

/// So many letters of a kind show, and so many of them are its end.
const KIND: (usize, usize) = (60, 24);
/// Words that only have a capital letter because they are the first one.
const ORDINARY: [&str; 14] = [
    "Addresses",
    "Calendars",
    "Disk",
    "E",
    "Files",
    "Folders",
    "Icons",
    "Logs",
    "Notes",
    "Shell",
    "Slides",
    "Subtitles",
    "Text",
    "Web",
];

#[derive(Debug, Deserialize)]
pub struct Opens {
    app: String,
    icon: String,
    /// At least one.
    kinds: Vec<Wanted>,
    #[serde(default)]
    more: usize,
    #[serde(skip)]
    quiet: bool,
}

#[derive(Debug, Deserialize)]
struct Wanted {
    kind: String,
    now: Option<String>,
    #[serde(skip, default = "yes")]
    ticked: bool,
}

fn yes() -> bool {
    true
}

impl Wanted {
    fn called(&self) -> String {
        words::cut(&words::clean(&self.kind), KIND.0, KIND.1)
    }

    fn now(&self) -> String {
        self.now
            .as_ref()
            .map_or_else(|| "No app".into(), |app| words::app(app))
    }
}

/// `web addresses`, but `PDF files`.
fn inside_a_sentence(name: &str) -> String {
    let first = name.split([' ', '-']).next().unwrap_or_default();
    match ORDINARY.contains(&first) {
        true => name[..1].to_lowercase() + &name[1..],
        false => name.to_owned(),
    }
}

impl Kind for Opens {
    fn sheet(&self) -> Sheet {
        let app = words::app(&self.app);
        let (wants, body, keep) = match &self.kinds[..] {
            [one] => {
                let facts = vec![
                    ("Now:".to_owned(), one.now()),
                    ("Then:".to_owned(), app.clone()),
                ];
                let keep = one.now.as_ref();
                let keep = keep.map(|now| format!("Keep {}", words::short_name(now)));
                (
                    inside_a_sentence(&one.called()),
                    vec![Part::Facts(facts)],
                    keep,
                )
            }
            all => {
                let count = all.len() + self.more;
                (
                    format!("{count} kinds of files and links"),
                    Vec::new(),
                    None,
                )
            }
        };
        // `Addresses with claude:` ends with a sign of its own.
        let end = if wants.ends_with(':') { "" } else { "." };
        Sheet {
            title: words::cut(&words::clean(&self.app), 60, 20),
            head: format!("{app} wants to open {wants}{end}"),
            body,
            buttons: vec![
                Button::new("use", &format!("Use {}", words::short_name(&self.app))),
                Button::new("keep", keep.as_deref().unwrap_or("Change nothing")).on_return(),
            ],
            ..Sheet::default()
        }
    }

    fn picture(&self) -> Icon {
        doma_ask::app::find_icon(&self.icon).unwrap_or_default()
    }

    fn below(&self) -> Vec<Part> {
        let mut parts = Vec::new();
        if let all @ [_, _, ..] = &self.kinds[..] {
            let boxes = all.iter().map(|own| {
                let now = match &own.now {
                    Some(_) => own.now(),
                    None => "no app".into(),
                };
                (format!("{} (now {now})", own.called()), own.ticked)
            });
            parts.push(Part::Boxes {
                head: String::new(),
                boxes: boxes.collect(),
            });
        }
        if self.more > 0 {
            parts.push(Part::Text(format!(
                "And {} more, which stay as they are.",
                self.more
            )));
        }
        parts.push(Part::Boxes {
            head: String::new(),
            boxes: vec![(
                format!("Don't ask again for {}", words::app(&self.app)),
                self.quiet,
            )],
        });
        parts
    }

    fn tick(&mut self, at: usize, on: bool) {
        let kinds = if self.kinds.len() > 1 {
            self.kinds.len()
        } else {
            0
        };
        match self.kinds[..kinds].get_mut(at) {
            Some(own) => own.ticked = on,
            None => self.quiet = on,
        }
    }

    fn click(&mut self, button: &str, _choice: usize) -> Reply {
        if button != "use" {
            return Reply::Answer(self.closed());
        }
        let all = self.kinds.iter().enumerate();
        let ticked: Vec<usize> = all
            .filter(|(_, own)| own.ticked)
            .map(|(at, _)| at)
            .collect();
        Reply::Answer(json!({ "answer": "use", "kinds": ticked, "quiet": self.quiet }))
    }

    fn closed(&self) -> Value {
        json!({ "answer": "keep", "quiet": self.quiet })
    }
}
