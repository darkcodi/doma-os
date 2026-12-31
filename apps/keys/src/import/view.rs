//! The pages of **Import…**: which file, what comes in, and what is left to do.

use super::{Comes, Done, Import, KEY, Needs, Page};
use doma_key_import::Source;
use doma_keys::{AddOn, KINDS, Kind};
use doma_toolkit::*;

const LIST: &str = "import.list";
const LEFT: &str = "import.left";

pub(super) fn window() -> WindowSpec {
    let [width, height] = Look::built_in().size.keys_parts.import;
    let mut spec = WindowSpec::dialog(KEY, "Import", "keys", width).icon("key");
    spec.size = Extent::Fixed(width, height);
    spec
}

pub(super) fn view(import: &Import, cx: &ViewCx) -> View {
    let is_free = import.busy.is_empty();
    match import.page {
        Page::Which => {
            let next = match import.needs {
                Needs::Words => "Import",
                _ => "Next >",
            };
            wizard(
                banner(
                    "key",
                    "Bring in passwords and keys",
                    "Doma Keys reads files of other programs, and changes nothing in them.",
                ),
                which(import),
                wizard_buttons(KEY, false, next, is_free && import.can_go_on()),
            )
        }
        Page::What => {
            let comes = import.comes.as_ref();
            let count = comes.map(counted).unwrap_or_default();
            wizard(
                banner("key", "This comes in", count),
                comes.map_or_else(View::new, |comes| what(import, comes, cx)),
                wizard_buttons(KEY, is_free, "Import", is_free),
            )
        }
        Page::Done => {
            let done = import.done.as_ref();
            let title = done.map(title).unwrap_or_default();
            let finish = button("import.next", "Finish").on_return().enabled(is_free);
            wizard(
                banner("ok", title, "Everything else is up to you."),
                done.map_or_else(View::new, |done| after(import, done)),
                [finish],
            )
        }
    }
}

/// What it does right now, or what went wrong.
fn says(import: &Import) -> View {
    let is_trouble = import.busy.is_empty() && !import.trouble.is_empty();
    let words = match is_trouble {
        true => import.trouble.as_str(),
        false => import.busy,
    };
    let line = label("import.says", words).wrapped();
    match is_trouble {
        true => line.ink(Paint::Warn),
        false => line.soft(),
    }
}

fn which(import: &Import) -> View {
    let is_free = import.busy.is_empty();
    let file = row([
        text_field("import.file", import.file.as_str())
            .name("File")
            .hint("~/Downloads/passwords.1pux")
            .enabled(is_free)
            .first_focus()
            .grow(),
        button("import.choose", "Choose…").enabled(is_free).rigid(),
    ])
    .gap(6.0)
    .align(Align::Center);
    let secret = |words: &str, name: &str| {
        column([
            text(words.to_owned()),
            password_field("import.secret", import.typed.as_str())
                .name(name)
                .enabled(is_free),
        ])
        .gap(4.0)
    };
    let more = match import.needs {
        Needs::Nothing => column([
            text("It can be:"),
            facts([
                ("1Password", "File › Export there, as 1PUX"),
                (
                    "Other programs",
                    "a table (CSV) of Firefox, Chrome, Bitwarden, KeePassXC",
                ),
                ("A project", "its .env file"),
                ("SSH", "a private key, such as id_ed25519"),
                ("Doma Keys", "an encrypted copy"),
            ])
            .label_width(Track::Fit)
            .gap(18.0)
            .line_gap(2.0),
        ])
        .gap(5.0),
        Needs::Passphrase => secret(
            "This key has a passphrase. Doma Keys needs it once, and keeps the key without it.",
            "Passphrase",
        ),
        Needs::Words => secret(
            "This is an encrypted copy of Doma Keys. The 24 words from your paper open it:",
            "The 24 words",
        ),
    };
    column([text("File:"), file, gap(4.0), more, says(import)]).gap(6.0)
}

fn one(kind: &Kind) -> &'static str {
    match kind {
        Kind::Login => "login",
        Kind::SshKey => "SSH key",
        Kind::Token => "token",
        Kind::Project => "project",
        _ => "note",
    }
}

fn plural(count: usize, one: &str) -> String {
    match count {
        1 => format!("1 {one}"),
        count => format!("{count} {one}s"),
    }
}

/// `312 logins, 4 SSH keys and 40 notes`
fn counted(comes: &Comes) -> String {
    let count = |kind: &Kind| comes.lines.iter().filter(|line| line.kind == *kind).count();
    let parts = KINDS.iter().map(|kind| (count(kind), one(kind)));
    let parts: Vec<String> = parts
        .filter(|(count, _)| *count > 0)
        .map(|(count, one)| plural(count, one))
        .collect();
    match parts.split_last() {
        Some((last, [])) => format!("{last}."),
        Some((last, rest)) => format!("{} and {last}.", rest.join(", ")),
        None => String::new(),
    }
}

fn what(import: &Import, comes: &Comes, cx: &ViewCx) -> View {
    let sizes = &cx.look().size.keys_parts;
    let columns = Columns::new([
        Column::growing("name", "Name", sizes.name).unsorted(),
        Column::new("kind", "Kind", sizes.kind).unsorted(),
        Column::new("about", "For", sizes.about).unsorted(),
    ])
    .fit(cx, LIST);
    let list = List::new(LIST, comes.lines.len())
        .name("What comes in")
        .columns(&columns)
        .show(cx, |at| {
            let line = &comes.lines[at];
            let cells = [
                named(crate::rows::icon(&line.kind), line.title.as_str(), false),
                text(line.kind.one()),
                text(line.about.as_str()),
            ];
            columns
                .row(cx, cells)
                .id(format!("import.line.{at}"))
                .role(Kit::ListItem)
                .name(line.title.as_str())
        })
        .surface(Part::Sunk)
        .first_focus()
        .bar_when_needed()
        .grow();
    let notes: Vec<(&str, &str)> = comes
        .left_out
        .iter()
        .map(|text| ("warning", text.as_str()))
        .chain(comes.remarks.iter().map(|text| ("info", text.as_str())))
        .collect();
    let mut all = vec![list];
    if !notes.is_empty() {
        let about = match comes.left_out.len() {
            0 => "Good to know:".to_owned(),
            count => format!("Left out ({count}), and what is different:"),
        };
        all.push(text(about));
        let left = List::new(LEFT, notes.len())
            .name("Left out")
            .show(cx, |at| {
                let (icon, words) = notes[at];
                row([named(icon, words, false)])
                    .id(format!("import.left.{at}"))
                    .role(Kit::ListItem)
                    .name(words)
            })
            .surface(Part::Sunk)
            .bar_when_needed()
            .grow();
        // As high as three of them, whatever the other list leaves.
        all.push(column([left]).height(sizes.left_out).rigid());
    }
    all.push(says(import));
    column(all).gap(6.0)
}

fn title(done: &Done) -> String {
    match (done.new, done.changed) {
        (0, 0) if done.unread > 0 => "Nothing new came in".into(),
        (0, 0) => "Everything was here already".into(),
        (0, changed) => format!("{} changed", plural_entries(changed)),
        (new, _) => format!("{} came in", plural_entries(new)),
    }
}

fn plural_entries(count: usize) -> String {
    match count {
        1 => "1 entry".into(),
        count => format!("{count} entries"),
    }
}

/// What came of it besides the new ones.
fn rest(done: &Done) -> String {
    let mut parts = Vec::new();
    let were = |count: usize| if count == 1 { "was" } else { "were" };
    match done.unread {
        0 => {}
        1 => parts
            .push("1 entry of this copy doesn't open. It is damaged, or from a newer Doma.".into()),
        count => parts.push(format!(
            "{count} entries of this copy don't open. They are damaged, or from a newer Doma."
        )),
    }
    if done.changed > 0 && done.new > 0 {
        parts.push(format!("{} {} changed.", done.changed, were(done.changed)));
    }
    if done.changed > 0 {
        parts.push("What they had before is in Earlier values.".into());
    }
    if done.same > 0 {
        let same = done.same;
        parts.push(format!("{same} {} here already.", were(same)));
    }
    if done.deleted > 0 {
        let stay = match done.deleted {
            1 => "1 stays deleted, because you have deleted it here.".to_owned(),
            count => format!("{count} stay deleted, because you have deleted them here."),
        };
        parts.push(stay);
    }
    parts.join(" ")
}

fn after(import: &Import, done: &Done) -> View {
    let mut all = Vec::new();
    let say = |all: &mut Vec<View>, words: String| {
        if !words.is_empty() {
            all.push(paragraph(words));
        }
    };
    say(&mut all, rest(done));
    // Two add-ons in Firefox. **Never the advice to turn off the only one that fills in passwords there.** `if_both` is what to do about both.
    let two = |all: &mut Vec<View>, whose: &str, if_both: &str| match import.status.add_on {
        AddOn::NotYet => say(
            all,
            format!(
                "Doma Keys isn't in Firefox yet, because Mozilla has to sign its add-on first. Keep {whose} there until an update of Doma \
             brings it."
            ),
        ),
        AddOn::Off => {}
        AddOn::There | AddOn::Unknown => {
            say(all, if_both.into());
            all.push(check_box(
                "import.stay-out",
                "Keep Doma Keys out of Firefox for now",
                import.stays_out,
            ));
        }
    };
    match done.source {
        Some(Source::OnePassword) => {
            let files = match done.with_files {
                0 => String::new(),
                1 => " 1 entry has a file in 1Password. It says which one.".into(),
                count => format!(" {count} entries have a file in 1Password. They say which one."),
            };
            say(&mut all, format!(
                "Passkeys aren't in this file, because 1Password doesn't give them away. Make new ones on each site.{files}"
            ));
            say(&mut all,
                "1Password can stay on your phone, and from now on, both can always have the same:".into(),
            );
            all.push(row([button("import.same", "Keep them the same…").enabled(import.busy.is_empty())]));
            two(
                &mut all,
                "the add-on of 1Password",
                "In Firefox, both would now offer your passwords. So turn off the add-on of 1Password there, or let Doma Keys wait:",
            );
        }
        Some(Source::Table) => {
            two(
                &mut all,
                "the add-on of the other program",
                "If the other program has an add-on in Firefox, both would now offer your passwords. Turn that one off, or let \
                 Doma Keys wait:",
            );
        }
        Some(Source::Firefox) => say(&mut all,
            "Firefox still has these passwords itself. Once Doma Keys fills them in there, you can remove them in the \
             settings of Firefox."
                .into(),
        ),
        Some(Source::Env) => say(&mut all, format!(
            "{} stays where it is. The command “doma keys run -- COMMAND” starts a program with these values, and then the project \
             doesn't need the file any more.",
            import.name()
        )),
        Some(Source::SshKey) => say(&mut all, format!(
            "{} stays where it is. For the keys in ~/.ssh, use {} in the menu {}. It tries each key and then takes its file away.",
            import.name(),
            crate::view::MOVE_IN[1],
            crate::view::MOVE_IN[0]
        )),
        None => say(&mut all, "What was changed here after that copy still counts.".into()),
    }
    if import.may_delete() {
        all.push(check_box(
            "import.delete",
            format!(
                "Delete {}. Everybody who gets it can read your passwords.",
                import.name()
            ),
            import.deletes,
        ));
    } else if import.is_an_export() {
        say(
            &mut all,
            format!(
                "Keep {} until you have typed the 24 words. Without them, one forgotten password would lose everything. Then delete \
             it, because everybody can read it.",
                import.name()
            ),
        );
    }
    all.push(says(import));
    column(all).gap(8.0)
}
