//! Regional Options: the language of the apps, and how numbers, times and dates look. Both are part of the system, so they need an
//! activation.

use super::locales::{LOCALES, Locale, position};
use crate::desk::{Desk, Reach};
use crate::page::{Cx, Page};
use crate::view;
use doma_profile::Change;
use doma_toolkit::{Event, View, ViewCx};

#[derive(Default)]
pub struct Region;

impl Region {
    pub fn language<'a>(&self, desk: &'a Desk) -> Option<&'a str> {
        desk.setup().map(|setup| setup.system.language.as_str())
    }

    /// `None` if they are as in the language.
    pub fn formats<'a>(&self, desk: &'a Desk) -> Option<&'a str> {
        desk.setup()?.system.formats.as_deref()
    }

    /// Where the samples come from.
    pub fn shown(&self, desk: &Desk) -> Option<&'static Locale> {
        let code = self.formats(desk).or(self.language(desk))?;
        position(code).map(|at| &LOCALES[at])
    }

    pub fn choose_language(&self, at: usize, desk: &Desk, cx: &mut Cx<()>) {
        if let Some(locale) = LOCALES.get(at) {
            set("system.language", Some(locale.code()), desk, cx);
        }
    }

    pub fn choose_formats(&self, locale: Option<&Locale>, desk: &Desk, cx: &mut Cx<()>) {
        set("system.formats", locale.map(Locale::code), desk, cx);
    }
}

/// Without a value, the profile says nothing about it any more.
fn set(key: &str, value: Option<String>, desk: &Desk, cx: &mut Cx<()>) {
    let computers = desk.reach(match desk.is_own(key) {
        true => Reach::Here,
        false => Reach::All,
    });
    let key = key.to_owned();
    cx.apply(vec![match value {
        Some(value) => Change::Set {
            key,
            value: value.into(),
            computers,
        },
        None => Change::Unset { key, computers },
    }]);
}

impl Page for Region {
    type Msg = ();

    fn key(&self) -> &'static str {
        "region"
    }

    fn show(&mut self, _desk: &Desk, _cx: &mut Cx<()>) {}

    fn message(&mut self, (): (), _desk: &Desk, _cx: &mut Cx<()>) {}

    fn go_to(&mut self, place: &str, _desk: &Desk, _cx: &mut Cx<()>) -> Option<String> {
        ["language", "formats"]
            .contains(&place)
            .then(|| format!("settings.region.{place}"))
    }

    fn view(&self, desk: &Desk, _cx: &ViewCx) -> View {
        view::region::view(self, desk)
    }

    fn event(&mut self, event: &Event, desk: &Desk, cx: &mut Cx<()>) {
        view::region::event(self, event, desk, cx);
    }
}
