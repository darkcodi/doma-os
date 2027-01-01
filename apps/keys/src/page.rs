//! The lower half for an entry: **General**, **Who may use it**, **Used** and **Earlier values**.

use crate::app::{Keys, SECRET};
use crate::log;
use crate::one_password::words as there;
use crate::rows;
use crate::values::Which;
use crate::view::{self, current, lower};
use crate::when;
use doma_guard::clean;
use doma_keys::{AddOn, Details, Field, Kind, Row, field, host, is_secret, label};
use doma_toolkit::*;
use jiff::Timestamp;

pub const TABS: [&str; 4] = ["General", "Who may use it", "Used", "Earlier values"];
pub const GENERAL: usize = 0;
pub const WHO: usize = 1;
pub const USED: usize = 2;
pub const EARLIER: usize = 3;

/// A field of the entry, with its name behind.
pub const FIELD: &str = "keys.field.";
pub const SHOW: &str = "keys.show.";
pub const COPY: &str = "keys.copy.";
/// What a field is called in the ID of its controls. The toolkit keeps the ID of the one with the keyboard in a file in the home folder, and
/// what somebody has called a hidden value is nobody's business.
pub fn key_of(details: &Details, name: &str) -> String {
    let own = [field::HIDDEN, field::MORE];
    let Some(own) = own.into_iter().find(|own| name.starts_with(own)) else {
        return name.into();
    };
    let is_of_its_sort = |field: &&Field| field.name.starts_with(own);
    let mut sort = details.fields.iter().filter(is_of_its_sort);
    let at = sort.position(|field| field.name == name);
    format!("{own}{}", at.unwrap_or_default())
}

/// The other way round: the name of the field.
pub fn name_of(details: &Details, key: &str) -> Option<String> {
    let mut fields = details.fields.iter();
    let field = fields.find(|field| key_of(details, &field.name) == key)?;
    Some(field.name.clone())
}

/// The website with this number, counted from 0.
pub const SITE: &str = "keys.site.";

/// What **Copy** in the toolbar and in the menus does with an entry, by its kind.
pub fn copies(kind: &Kind) -> Option<&'static str> {
    match kind {
        Kind::Login => Some("Copy password"),
        Kind::SshKey => Some("Copy public key"),
        Kind::Token => Some("Copy token"),
        Kind::Note => Some("Copy text"),
        Kind::App => Some("Copy password"),
        Kind::Project | Kind::Other(_) => None,
    }
}

pub fn tabs(app: &Keys, cx: &ViewCx) -> View {
    let marked = app.selection.len();
    if marked > 1 {
        return several(app, marked);
    }
    let Some(details) = app.details.as_ref() else {
        return lower::nothing();
    };
    let row = &details.row;
    let page = match app.tab {
        WHO => who(app, row, cx),
        USED => log::used(app, row, cx),
        EARLIER => earlier(app, details, cx),
        _ => general(app, details, cx),
    };
    doma_toolkit::tabs(view::TABS, app.tab, TABS, page)
}

fn several(app: &Keys, count: usize) -> View {
    let is_deleted = app.place == rows::Where::Deleted;
    let buttons = match is_deleted {
        true => vec![
            button("keys.bring-back", "Bring back"),
            button("keys.erase", "Delete for good..."),
        ],
        false => vec![button("keys.delete", "Delete")],
    };
    let more = match is_deleted {
        true => "They can all come back, or go for good.",
        false => "Choose one of them to see what is in it.",
    };
    lower::sheet([lower::head(
        app.place.icon(),
        &format!("{count} items are selected"),
        more.into(),
        buttons,
    )])
}

// --- General ------------------------------------------------------------------------------------------------------------------

/// `Login, made on 3 May 2024, changed on 12 November`
fn below_title(row: &Row, cx: &ViewCx) -> String {
    let day = |at: Timestamp| when::day(at, cx.now());
    let kind = row.kind.one();
    let there = match there::is_there_too(row) {
        true => ", also in 1Password",
        false => "",
    };
    match row.deleted {
        Some(deleted) => format!("{kind}, deleted on {}", day(deleted)),
        None if day(row.made) == day(row.changed) => {
            format!("{kind}, made on {}{there}", day(row.made))
        }
        None => format!(
            "{kind}, made on {}, changed on {}{there}",
            day(row.made),
            day(row.changed)
        ),
    }
}

fn general(app: &Keys, details: &Details, cx: &ViewCx) -> View {
    let row = &details.row;
    let buttons = match (row.deleted.is_some(), app.can_edit(row)) {
        (true, _) => vec![
            button("keys.bring-back", "Bring back"),
            button("keys.erase", "Delete for good..."),
        ],
        (_, true) => vec![button("keys.edit", "Edit...")],
        _ => Vec::new(),
    };
    let title = clean(&row.title, 100);
    let head = lower::head(rows::icon(&row.kind), &title, below_title(row, cx), buttons);
    let mut lines: Vec<[View; 2]> = Vec::new();
    for field in rows::in_order(&row.kind, &details.fields) {
        lines.extend(line(app, details, field, cx));
    }
    lines.extend(in_1password(app, row));
    let form = form(lines).label_width(Track::Fit).gap(12.0).line_gap(5.0);
    let words = about(row);
    let words = (!words.is_empty()).then(|| {
        paragraph(words)
            .id("keys.about-kind")
            .soft()
            .margins(9.0, 0.0, 0.0, 0.0)
    });
    let line = separator().margins(8.0, 0.0, 9.0, 0.0);
    let parts = [head, line, form].into_iter().chain(words);
    page_that_scrolls("keys.general", parts)
}

/// What is unusual about it in 1Password, and what isn't the same there.
fn in_1password(app: &Keys, row: &Row) -> Option<[View; 2]> {
    let first = there::of_entry(row);
    let stays: Vec<String> = there::stays(&app.one_password, &row.id).collect();
    if first.is_none() && stays.is_empty() {
        return None;
    }
    let words = column(
        first
            .into_iter()
            .chain(stays)
            .enumerate()
            .map(|(at, words)| paragraph(words).id(format!("keys.1password.{at}"))),
    )
    .align(Align::Stretch)
    .gap(3.0)
    .grow();
    let words = self::row([icon("info", 16.0), words])
        .gap(6.0)
        .align(Align::Start);
    Some([self::words("1Password").align_self(Align::Start), words])
}

/// It reaches into the room below the page. At 150%, a login with everything in it is a little higher than at 100%, and its last line would
/// be cut off.
fn page_that_scrolls(id: &str, parts: impl IntoIterator<Item = View>) -> View {
    scroll(id, column(parts).align(Align::Stretch))
        .bar_when_needed()
        .margins(0.0, 0.0, -6.0, 0.0)
}

/// A sentence for the kinds that work in a way of their own.
fn about(row: &Row) -> String {
    match row.kind {
        Kind::SshKey => "ssh and Git use it, and no program ever sees the private half.".into(),
        Kind::Project => format!(
            "In that folder, doma keys run -- cargo run starts a program with these values. Elsewhere, doma://{}/NAME stands for one.",
            clean(&row.title, 40)
        ),
        Kind::App => "The app itself has saved it here and gets it back by itself. Its data doesn't open without it.".into(),
        Kind::Other(_) => "It is from a newer Doma on another computer. It stays as it is.".into(),
        _ => String::new(),
    }
}

fn words(text: &str) -> View {
    let words = if text.ends_with(':') {
        text.to_owned()
    } else {
        format!("{text}:")
    };
    self::text(words).align_self(Align::Center)
}

fn small(id: String, words: &str, cx: &ViewCx) -> View {
    button(id, words)
        .compact()
        .width(cx.look().size.keys.button)
        .rigid()
}

/// One field: what it is called, what it is, and **Show** and **Copy**.
fn line(app: &Keys, details: &Details, field: &Field, cx: &ViewCx) -> Option<[View; 2]> {
    let (row, name) = (&details.row, field.name.as_str());
    let key = key_of(details, name);
    let parts = |parts: Vec<View>| self::row(parts).gap(6.0).align(Align::Center);
    let plain = field.value.as_deref();
    let copy = || small(format!("{COPY}{key}"), "Copy", cx);
    let title = clean(label(name), 40);
    if let Some(number) = name.strip_prefix(field::PASSKEY) {
        let passkey = row
            .passkeys
            .iter()
            .find(|passkey| passkey.number == number)?;
        let day = when::day(passkey.made, cx.now());
        let words = match passkey.site.is_empty() {
            true => format!("Yes, from {day}"),
            false if row.websites.iter().any(|site| host(site) == passkey.site) => {
                format!("Yes, from {day}")
            }
            false => format!("For {}, from {day}", clean(&passkey.site, 60)),
        };
        return Some([
            self::words("Passkey"),
            parts(vec![icon("fingerprint", 16.0), text(words)]),
        ]);
    }
    if name.starts_with(field::WEBSITE) {
        let at = row
            .websites
            .iter()
            .position(|site| Some(site.as_str()) == plain)?;
        let is_first = at == 0;
        let shown = match host(plain?) {
            // `file:///etc/passwd` has none.
            "" => clean(plain?, 100),
            host => clean(host, 100),
        };
        let is_page = app.address(plain?).is_some() && row.kind == Kind::Login;
        let what = match is_page {
            true => link(format!("{SITE}{at}"), shown),
            false => text(shown).id(format!("{FIELD}{key}")),
        };
        let words = match (&row.kind, is_first) {
            (_, false) => "",
            (Kind::Login, _) => "Website",
            _ => "Server",
        };
        let label = if words.is_empty() {
            text("")
        } else {
            self::words(words)
        };
        let picture = if row.kind == Kind::Login {
            "browser"
        } else {
            "computer"
        };
        return Some([label, parts(vec![icon(picture, 16.0), what])]);
    }
    let fixed = |text: &str| {
        let field = text_field(format!("{FIELD}{key}"), text)
            .read_only()
            .name(title.as_str());
        field.min_width(40.0).grow()
    };
    match name {
        // These have a place of their own, or are for programs.
        field::TITLE
        | field::FROM
        | field::SHARED
        | field::ASKS
        | field::APP
        | field::ATTRIBUTES
        | field::CONTENT_TYPE => None,
        _ if name.starts_with(field::TAG) || name.starts_with(field::WAS_IN) => {
            let first = !name.contains(' ');
            // Where it is in 1Password is a tag here.
            let is_vault = name.starts_with(field::TAG) && plain == Some(row.vault.as_str());
            let label = match (is_vault, first) {
                (true, _) => self::words("Vault"),
                (_, true) => self::words(&title),
                (_, false) => text(""),
            };
            Some([
                label,
                paragraph(clean(plain?, 200)).id(format!("{FIELD}{key}")),
            ])
        }
        field::WAS => Some([self::words("Was"), text(clean(plain?, 100))]),
        field::ENDS => {
            let words = match row.ends {
                Some(day) => format!(
                    "{}, {}",
                    when::date(day, cx.now()),
                    when::in_days(day, cx.now())
                ),
                None => clean(plain?, 40),
            };
            Some([
                self::words("Ends on"),
                text(words).id(format!("{FIELD}{key}")),
            ])
        }
        field::SIGNS => None,
        field::PUBLIC_KEY => {
            let signs = plain_field(app, field::SIGNS).as_deref() == Some("yes");
            let signs = check_box(
                "keys.signs",
                "Git signs commits and tags with this key",
                signs,
            );
            let key = self::row([fixed(plain?), copy()])
                .gap(6.0)
                .align(Align::Center);
            Some([
                self::words("Public key")
                    .align_self(Align::Start)
                    .margins(3.0, 0.0, 0.0, 0.0),
                column([key, signs]).align(Align::Stretch).gap(6.0),
            ])
        }
        field::PRIVATE_KEY => {
            let stays = text("Stays in here").id(format!("{FIELD}{key}")).grow();
            Some([
                self::words("Private key"),
                parts(vec![icon("lock", 16.0), stays, copy()]),
            ])
        }
        field::CODE => Some([
            self::words("One-time code"),
            parts(vec![code(app, row, cx), copy()]),
        ]),
        _ if is_secret(&row.kind, name) => Some(secret(app, row, (name, &key), &title, cx)),
        field::NOTE => Some([
            self::words("Note").align_self(Align::Start),
            paragraph(lines_of(plain?)).id(format!("{FIELD}{key}")),
        ]),
        _ => Some([
            self::words(&title),
            parts(vec![fixed(&clean(plain?, 500)), copy()]),
        ]),
    }
}

fn plain_field(app: &Keys, name: &str) -> Option<String> {
    let details = app.details.as_ref()?;
    let field = details
        .fields
        .iter()
        .find(|field| field.name == name && !field.is_gone)?;
    field.value.clone()
}

/// A note of several lines, each of them clean.
fn lines_of(text: &str) -> String {
    let lines = text.lines().take(200).map(|line| clean(line, 1000));
    lines.collect::<Vec<_>>().join("\n")
}

/// Dots until somebody clicks **Show**, and again after a minute.
fn secret(app: &Keys, row: &Row, (name, key): (&str, &str), title: &str, cx: &ViewCx) -> [View; 2] {
    let id = format!("{FIELD}{key}");
    let shown = app.values.shown(&current(row, name));
    let is_long = shown.is_some_and(|text| text.contains('\n'));
    let done = |view: View| view.name(title).min_width(40.0).grow();
    let value = match shown {
        Some(text) if is_long => {
            // What somebody has written, or a file.
            let letters = if name == field::NOTE {
                Type::Body
            } else {
                Type::Mono
            };
            let area = text_area(id, text.as_str()).read_only().text(letters);
            let area = area.bar_when_needed().name(title).share(0.0);
            let area = area.height(cx.look().size.keys.long_shown);
            column([area]).align(Align::Stretch).grow()
        }
        Some(text) => done(text_field(id, text.as_str()).read_only()),
        None => done(password_field(id, "x".repeat(SECRET)).read_only()),
    };
    let words = if shown.is_some() { "Hide" } else { "Show" };
    let show = small(format!("{SHOW}{key}"), words, cx);
    let copy = small(format!("{COPY}{key}"), "Copy", cx);
    let label = match is_long {
        true => self::words(title)
            .align_self(Align::Start)
            .margins(3.0, 0.0, 0.0, 0.0),
        false => self::words(title),
    };
    let parts = self::row([value, show, copy]).gap(6.0);
    [
        label,
        parts.align(if is_long { Align::Start } else { Align::Center }),
    ]
}

/// `492 031`, a clock, and how long it still counts.
fn code(app: &Keys, row: &Row, cx: &ViewCx) -> View {
    let code = app.values.code.as_ref().filter(|code| code.id == row.id);
    let left = code.map(|code| (code, code.left(cx.now().timestamp())));
    let inside = match left {
        Some((code, left)) if left > 0 => {
            let digits = code.digits.digits.reveal();
            let (first, second) = digits.split_at(digits.len() / 2);
            let share = f64::from(left) / f64::from(code.digits.period.max(1));
            self::row([
                text(format!("{first} {second}"))
                    .strong()
                    .id(format!("{FIELD}code"))
                    .grow(),
                Clock(share).view(),
                text(format!("{left} s"))
                    .soft()
                    .id("keys.code.left")
                    .rigid(),
            ])
        }
        _ => self::row([text(app.code_problem.as_deref().unwrap_or(""))
            .soft()
            .cut_end()
            .grow()]),
    };
    inside
        .gap(5.0)
        .align(Align::Center)
        .surface(Part::Field)
        .paddings(0.0, 5.0, 0.0, 5.0)
        .height(cx.look().size.field.height)
        .min_width(120.0)
        .grow()
}

/// How much of the time of a one-time code is left.
#[derive(Debug, PartialEq)]
struct Clock(f64);

impl Clock {
    fn view(self) -> View {
        let size = Look::built_in().size.keys.clock;
        View {
            control: Some(std::rc::Rc::new(self)),
            ..View::new()
        }
        .size(size, size)
        .rigid()
    }
}

impl Control for Clock {
    fn draw(&self, cx: &mut DrawCx) {
        let rect = cx.rect();
        let (edge, left, ground) = (
            cx.color(Paint::Shadow),
            cx.color(Paint::StorageApps),
            cx.color(Paint::Doc),
        );
        let middle = f64::from(rect.width) / 2.0;
        for y in 0..rect.height {
            for x in 0..rect.width {
                let (across, down) = (f64::from(x) + 0.5 - middle, f64::from(y) + 0.5 - middle);
                let far = across.hypot(down);
                let turn = (across.atan2(-down) / std::f64::consts::TAU).rem_euclid(1.0);
                let color = match far {
                    far if far > middle => continue,
                    far if far > middle - f64::from(cx.scale()) => edge,
                    _ if turn < self.0 => left,
                    _ => ground,
                };
                cx.fill(Rect::new(rect.x + x, rect.y + y, 1, 1), color);
            }
        }
    }
}

// --- Who may use it -----------------------------------------------------------------------------------------------------------

fn who(app: &Keys, row: &Row, cx: &ViewCx) -> View {
    let site = row.websites.first().map(|site| clean(host(site), 60));
    let head = if row.deleted.is_some() {
        "Nobody"
    } else {
        "Only you"
    };
    let only_you = |words: String| {
        self::row([
            icon("person", 32.0),
            column([
                text(head).text(Type::Title).id("keys.who"),
                paragraph(words).id("keys.who.more"),
            ])
            .gap(2.0)
            .grow(),
        ])
        .gap(10.0)
        .align(Align::Start)
    };
    match &row.kind {
        _ if row.deleted.is_some() => {
            only_you("It is deleted. Bring it back, and everything is as before.".into())
        }
        Kind::Login => {
            let site = site.unwrap_or_else(|| "its site".into());
            let fills = format!("Firefox gets it at a field of {site} when you choose it there.");
            let firefox = match app.status.as_ref().map(|status| status.add_on) {
                Some(AddOn::NotYet) => format!(
                    "You copy it in this window, because Doma Keys isn't in Firefox yet. Once it is, {fills}"
                ),
                Some(AddOn::Off) => {
                    "You copy it in this window. Firefox doesn't get it, because that is turned off in Tools, Options.".into()
                }
                _ => fills,
            };
            only_you(format!(
                "{firefox} No other program gets it, and none even hears that you have it."
            ))
        }
        Kind::Note => only_you(
            "You read it in this window. No program gets it, and none even hears that you have it."
                .into(),
        ),
        Kind::App => {
            let name = app.details.as_ref().map(doma_keys::apps::of);
            let name = name.map(|name| doma_keys::apps::people(&name, &row.title));
            let name = name.filter(|name| !name.is_empty());
            let app = name.map_or_else(|| "the app".into(), |name| clean(&name, 60));
            only_you(format!(
                "And {app}, which has saved it and gets it back without a question. Every other program has to ask you."
            ))
        }
        Kind::Other(_) => {
            only_you("This Doma doesn't know what it is, so nobody can use it here.".into())
        }
        kind => {
            let sees = match kind {
                Kind::SshKey => "A program can use it once you allow that, and never sees it.",
                _ if row.is_for_a_registry() => {
                    "Cargo gets it once you allow that. It asks each time, because nobody can take back what is published."
                }
                _ if row.from == doma_keys::github::TOKEN => {
                    "gh can use it once you allow that, and never sees it. What changes your account asks each time."
                }
                Kind::Project => "A program gets the values once you allow that.",
                _ => "A program gets it once you allow that.",
            };
            let choices = [
                radio(
                    "keys.asks.while",
                    if row.kind == Kind::SshKey || row.from == doma_keys::github::TOKEN {
                        "Ask, and let me allow it for 4 hours or always"
                    } else {
                        "Ask, and let me allow it for 4 hours"
                    },
                    !row.asks_always,
                ),
                radio("keys.asks.always", "Ask every time", row.asks_always),
            ];
            let choices = radios("keys.asks", "When a program wants it", choices).gap(2.0);
            let choices = (!row.is_for_a_registry()).then(|| choices.margins(8.0, 0.0, 0.0, 0.0));
            let parts = [paragraph(sees).id("keys.who.more")]
                .into_iter()
                .chain(choices)
                .chain([
                    heading("Allowed right now").margins(12.0, 0.0, 4.0, 0.0),
                    log::grants_for(app, row, cx),
                ]);
            page_that_scrolls("keys.who.page", parts)
        }
    }
}

// --- Earlier values -----------------------------------------------------------------------------------------------------------

/// A value that doesn't count any more.
pub struct Old {
    pub which: Which,
    pub label: String,
    pub since: Timestamp,
    /// When the next one took its place.
    pub until: Timestamp,
    pub on: String,
    /// There was none at that time.
    pub is_gone: bool,
}

/// All of them, the one that has counted last first.
pub fn old_values(details: &Details) -> Vec<Old> {
    let mut old = Vec::new();
    for field in &details.fields {
        let mut until = field.since;
        // One that was taken away has a place in the list, too: it was there until then.
        for value in &field.earlier {
            old.push(Old {
                which: Which {
                    id: details.row.id.clone(),
                    field: field.name.clone(),
                    since: Some(value.since),
                },
                label: clean(label(&field.name), 40),
                since: value.since,
                until,
                on: match value.on.as_str() {
                    // It came from there, and no computer has typed it.
                    doma_keys::one_password::BY => "1Password".into(),
                    on => clean(on, 40),
                },
                is_gone: value.is_gone,
            });
            until = value.since;
        }
    }
    old.retain(|old| !old.is_gone);
    old.sort_by_key(|old| std::cmp::Reverse(old.until));
    old
}

fn earlier(app: &Keys, details: &Details, cx: &ViewCx) -> View {
    let old = old_values(details);
    if old.is_empty() {
        let more = "When something in it changes, what was there before is here. The last 10 of each field stay.";
        return empty("keys.earlier.empty", "No earlier values", more).surface(Part::Sunk);
    }
    let [what, from, until, on] = cx.look().size.keys.earlier;
    let columns = Columns::new([
        Column::new("what", "What", what).unsorted(),
        Column::new("from", "From", from).unsorted(),
        Column::new("until", "Until", until).unsorted(),
        Column::new("on", "On", on).unsorted(),
        Column::growing("value", "Value", 80.0).unsorted(),
    ])
    .fit(cx, view::EARLIER);
    let at = app.earlier_at.filter(|at| *at < old.len()).unwrap_or(0);
    let list = List::new(view::EARLIER, old.len())
        .name("Earlier values")
        .columns(&columns)
        .selection(&Selection::one(at))
        .show(cx, |at| {
            let old = &old[at];
            let value = match app.values.shown(&old.which) {
                Some(value) => clean(value, 200),
                None => "•".repeat(SECRET),
            };
            let cells = [
                text(old.label.as_str()).cut_end(),
                text(when::day(old.since, cx.now())).cut_end(),
                text(when::day(old.until, cx.now())).cut_end(),
                text(old.on.as_str()).cut_end(),
                text(value).cut_end().id(format!("keys.earlier.value.{at}")),
            ];
            let row = columns.row(cx, cells).id(format!("keys.earlier.{at}"));
            row.name(format!(
                "{} until {}",
                old.label,
                when::day(old.until, cx.now())
            ))
        })
        .bar_when_needed()
        .surface(Part::Sunk);
    let is_shown = app.values.shown(&old[at].which).is_some();
    // As on the first page: nobody looks at a private key, and a passkey is good for nothing as a text.
    let name = &old[at].which.field;
    let is_passkey = name.starts_with(field::PASSKEY);
    let is_key = is_passkey || name == field::PRIVATE_KEY;
    let foot = [
        button("keys.earlier.show", if is_shown { "Hide" } else { "Show" }).disabled(is_key),
        button("keys.earlier.copy", "Copy").disabled(is_passkey),
        button("keys.earlier.use", "Use it again").disabled(details.row.deleted.is_some()),
        spacer(),
        button("keys.earlier.forget", "Forget them all..."),
    ];
    column([
        list.grow(),
        self::row(foot).gap(6.0).margins(8.0, 0.0, 0.0, 0.0).rigid(),
    ])
    .align(Align::Stretch)
}
