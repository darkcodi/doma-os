//! How the main window looks: that of Outlook Express, with everything visible without opening anything
//! (`docs/images/security-options/doma-keys.png`).

use crate::app::{Keys, Sure, Trouble, pieces};
use crate::log;
use crate::look_at::listed;
use crate::one_password::words as there;
use crate::page;
use crate::rows::{self, Where};
use crate::values::Which;
use crate::when;
use doma_guard::clean;
use doma_keys::{KINDS, Kind, Row, State, Travel};
use doma_toolkit::*;

pub const MAIN: &str = "keys";
pub const TROUBLE: &str = "keys.trouble";
pub const SURE: &str = "keys.sure";
pub const PLACES: &str = "keys.places";
pub const ITEMS: &str = "keys.items";
pub const LOOK_AT: &str = "keys.look-at";
pub const USED: &str = "keys.used";
pub const EARLIER: &str = "keys.earlier";
pub const FIND: &str = "keys.find";
pub const TABS: &str = "keys.tabs";
/// A row of the list, with the number of the entry behind.
pub const ROW: &str = "keys.item.";
/// The name of a shared vault behind a title. The ID of the entry follows.
const VAULT: &str = "keys.vault.";
/// A row at the left, with [`Where::key`] behind.
pub const PLACE: &str = "keys.place.";
/// The same in the menu **View**.
pub const GO: &str = "keys.go.";
/// A tab in the menu **View**.
pub const TAB: &str = "keys.tab.";
/// Makes a new one, with the kind behind.
pub const NEW: &str = "keys.new";
/// A menu and a command in it, because another window says where it is.
pub const MOVE_IN: [&str; 2] = ["File", "Move in SSH keys..."];
pub const SPLIT: &str = "keys.split";
pub const BELOW: &str = "keys.split.below";
/// So high the lower half can get. The divider counts from the other side.
pub const MOST_BELOW: f32 = 1000.0;

pub fn spec() -> WindowSpec {
    let sizes = &Look::built_in().size.keys;
    let ([width, height], [least_width, least_height]) = (sizes.window, sizes.least);
    WindowSpec::new(MAIN, "Doma Keys", width, height).min_size(least_width, least_height)
}

pub fn columns() -> Columns {
    let [name, about, used, by] = Look::built_in().size.keys.items;
    Columns::new([
        Column::new("name", "Name", name),
        Column::new("for", "For", about),
        Column::new("used", "Used last", used),
        Column::growing("by", "By", by),
    ])
    .sorted_backwards_by("used")
}

pub fn deleted_columns() -> Columns {
    let [name, about, used, by] = Look::built_in().size.keys.items;
    Columns::new([
        Column::new("name", "Name", name),
        Column::new("for", "For", about),
        Column::new("deleted", "Deleted", used),
        Column::growing("goes", "Goes for good", by),
    ])
    .sorted_backwards_by("deleted")
}

pub fn look_at_columns() -> Columns {
    let [what, entry] = Look::built_in().size.keys.look_at;
    Columns::new([
        Column::new("what", "What", what).unsorted().gives(160.0),
        Column::growing("entry", "Entry", entry).unsorted(),
    ])
}

/// The parts of the lower half that all places have in common.
pub mod lower {
    use super::*;

    /// A large picture, what it is, a line below that, and buttons at the right.
    pub fn head(
        picture: &str,
        title: &str,
        below: String,
        buttons: impl IntoIterator<Item = View>,
    ) -> View {
        let words = column([
            text(title).text(Type::Title).id("keys.title").cut_end(),
            text(below).soft().id("keys.below-title").cut_end(),
        ]);
        let buttons = buttons.into_iter().map(View::rigid);
        row([icon(picture, 32.0), words.grow()]
            .into_iter()
            .chain(buttons))
        .gap(10.0)
        .align(Align::Center)
        .rigid()
    }

    pub fn line() -> View {
        separator().margins(8.0, 0.0, 8.0, 0.0)
    }

    pub fn sheet(parts: impl IntoIterator<Item = View>) -> View {
        // The sheet has a line around it, inside of the room.
        let parts = column(parts)
            .align(Align::Stretch)
            .paddings(10.0, 11.0, 10.0, 11.0);
        scroll("keys.lower", parts)
            .bar_when_needed()
            .surface(Part::Sheet)
    }

    pub fn nothing() -> View {
        column([]).surface(Part::Sheet)
    }
}

// --- The window -------------------------------------------------------------------------------------------------------------

pub fn main(app: &Keys, cx: &ViewCx) -> View {
    let sizes = &cx.look().size.keys;
    let inside = match app.is_open() {
        true if app.has_read() => {
            let side = app.side();
            row([
                places(app, cx).width(side),
                splitter(SPLIT, side, sizes.side_range[0]..=sizes.side_range[1]),
                right(app, cx).align(Align::Stretch).grow(),
            ])
            .align(Align::Stretch)
            .grow()
        }
        _ => closed(app),
    };
    column([menus(app), tools(app), inside, status(app, cx)])
}

fn right(app: &Keys, cx: &ViewCx) -> View {
    let sizes = &cx.look().size.keys;
    let (list, below) = match app.place {
        Where::Log => (log::list(app, cx), log::details(app, cx)),
        Where::Allowed => (log::allowed_list(app, cx), log::allowed_details(app, cx)),
        Where::ToLookAt => (look_at(app, cx), look_at_details(app, cx)),
        _ => (items(app, cx), page::tabs(app, cx)),
    };
    // Nothing is chosen where nothing is.
    if app.is_empty() {
        return column(strips(app).into_iter().chain([list.grow()]));
    }
    let [least, most] = sizes.below_range;
    // In a low window, some rows of the list stay in sight.
    let strips = strips(app);
    let room = cx.window_size().1 - sizes.around - sizes.strip * strips.len() as f32;
    let high = app.below().min((room - sizes.list_least).max(least));
    column(
        strips.into_iter().chain([
            list.grow(),
            splitter_down(
                BELOW,
                MOST_BELOW - high,
                (MOST_BELOW - most)..=(MOST_BELOW - least),
            ),
            column([below.grow()])
                .align(Align::Stretch)
                .height(high)
                .rigid(),
        ]),
    )
}

/// What one has to know before anything else.
fn strips(app: &Keys) -> Vec<View> {
    let strip = |id: &str, words: String, help: View| {
        row([paragraph(words).id(id).grow(), help.rigid()])
            .gap(6.0)
            .surface(Part::Tip)
            .paddings(4.0, 6.0, 4.0, 6.0)
            .margins(0.0, 0.0, 4.0, 0.0)
            .rigid()
    };
    let mut strips = Vec::new();
    let Some(status) = &app.status else {
        return strips;
    };
    if !status.problem.is_empty() {
        let words = clean(&status.problem, 300);
        strips.push(strip(
            "keys.problem",
            words,
            link("keys.refresh", "Try again"),
        ));
    }
    match &status.travel {
        // The phone still has what is at 1Password.
        Travel::NoWords if app.has_something_only_here() => {
            let around = app.around();
            let lost = match around.is_at_1password {
                true => "SSH keys, tokens, notes and passkeys from here are only on this computer.",
                false => {
                    "Your entries are only on this computer, and one forgotten password would lose them."
                }
            };
            // Nobody has heard of 24 words who has no recovery key yet.
            let (helps, does) = match around.has_paper {
                Some(false) => ("24 words on paper bring them back.", "Make them..."),
                _ => ("Your 24 words bring them back.", "Type them..."),
            };
            strips.push(strip(
                "keys.no-words",
                format!("{lost} {helps}"),
                link("keys.words", does),
            ));
        }
        // Who has written them last is known only once the words are typed.
        Travel::Found { computers, .. } => {
            let names: Vec<String> = computers.iter().map(|name| clean(name, 40)).collect();
            let by = match names.is_empty() {
                true => "another computer".to_owned(),
                false => listed(&names),
            };
            let words = format!("There are entries of {by} in your repository.");
            strips.push(strip(
                "keys.found",
                words,
                link("keys.computers", "Take them over..."),
            ));
        }
        _ => {}
    }
    // What shows is from before, and maybe not true any more.
    if let (Some(_), Some(why)) = (&app.guarded, &app.guard_problem)
        && matches!(app.place, Where::Log | Where::Allowed)
    {
        let words = format!("This list may be old. {}", clean(why, 200));
        strips.push(strip("keys.old", words, link("keys.refresh", "Try again")));
    }
    if let Some((words, _)) = &app.only {
        strips.push(strip(
            "keys.only",
            words.clone(),
            link("keys.show-all", "Show all"),
        ));
    }
    strips
}

fn closed(app: &Keys) -> View {
    let unlock = || button("keys.unlock", "Unlock...").on_return().first_focus();
    let (picture, what, more, help) = match app.why_closed() {
        Some(why) => why,
        None => ("key", "Opening...", "", None),
    };
    let help = match help {
        Some("keys.unlock") => Some(unlock()),
        Some(id) => Some(button(id, "Try again").on_return().first_focus()),
        None => None,
    };
    let problem = app.status.as_ref().map(|status| &status.problem);
    let problem = problem.filter(|problem| !problem.is_empty());
    let problem = problem
        .or(app.unread.as_ref())
        .map(|problem| clean(problem, 300));
    let words = column([
        text(what).text(Type::Title).id("keys.closed"),
        paragraph(more)
            .id("keys.closed.more")
            .soft()
            .max_width(360.0),
    ])
    // A full disk, or no guard.
    .children(problem.map(|problem| {
        paragraph(problem)
            .id("keys.problem")
            .max_width(360.0)
            .margins(6.0, 0.0, 0.0, 0.0)
    }))
    .gap(2.0);
    let middle = column(
        [row([icon(picture, 32.0), words])
            .gap(10.0)
            .align(Align::Start)]
        .into_iter()
        .chain(help.map(|help| row([gap(42.0), help]).margins(12.0, 0.0, 0.0, 0.0))),
    );
    column([middle])
        .align(Align::Center)
        .justify(Justify::Center)
        .surface(Part::Sunk)
        .grow()
}

fn menus(app: &Keys) -> View {
    let item = |id: &str, words: &str| MenuItem::new(id, words);
    let open = app.is_open();
    let row = app.chosen();
    let can = |has: bool| open && has;
    let makes = new_items().into_iter().map(|item| item.enabled(open));
    let is_deleted = row.is_some_and(|row| row.deleted.is_some());
    let has_user = row.is_some_and(|row| !row.user.is_empty() && !is_deleted);
    let has_site = row.is_some_and(|row| app.site_of(row).is_some() && !is_deleted);
    let has_code = row.is_some_and(|row| row.has_code && !is_deleted);
    let copies = row
        .filter(|_| !is_deleted)
        .and_then(|row| page::copies(&row.kind));
    let can_edit = row.is_some_and(|row| app.can_edit(row));
    let tabs = page::TABS.iter().enumerate().map(|(at, words)| {
        let tab = MenuItem::new(format!("{TAB}{at}"), *words).enabled(can(row.is_some()));
        tab.chosen(app.place.has_entries() && app.tab == at)
    });
    let go = [
        Where::All,
        Where::Allowed,
        Where::Log,
        Where::ToLookAt,
        Where::Deleted,
    ];
    let go = go.map(|place| {
        let to = item(&format!("{GO}{}", place.key()), place.title());
        to.enabled(open).chosen(app.place == place)
    });
    menu_bar_with_logo([
        Menu::new(
            "keys.menu.file",
            MOVE_IN[0],
            [
                MenuItem::submenu("keys.menu.new", "New", makes),
                MenuItem::line(),
                item("keys.move-in", MOVE_IN[1]).enabled(open),
                item("keys.import", "Import...").enabled(open),
                item("keys.export", "Export...").enabled(open),
                MenuItem::line(),
                item("keys.lock", "Lock").keys("Ctrl+L").enabled(open),
                item("keys.close", "Close").keys("Alt+W"),
            ],
        ),
        Menu::new(
            "keys.menu.edit",
            "Edit",
            [
                item("keys.copy", copies.unwrap_or("Copy password"))
                    .keys("Ctrl+C")
                    .enabled(can(copies.is_some())),
                item("keys.copy-user", "Copy user name")
                    .keys("Ctrl+B")
                    .enabled(can(has_user)),
                item("keys.copy-code", "Copy one-time code")
                    .keys("Ctrl+T")
                    .enabled(can(has_code)),
                MenuItem::line(),
                item("keys.select-all", "Select all")
                    .keys("Ctrl+A")
                    .enabled(can(app.place.has_entries())),
                item("keys.find-now", "Find").keys("Ctrl+F").enabled(open),
            ],
        ),
        Menu::new(
            "keys.menu.view",
            "View",
            tabs.chain([MenuItem::line()])
                .chain(go)
                .chain([
                    MenuItem::line(),
                    item("keys.apps", "Passwords of apps")
                        .checked(app.shows_apps)
                        .enabled(open),
                    item("keys.refresh", "Refresh").keys("F5"),
                ])
                .collect::<Vec<_>>(),
        ),
        Menu::new("keys.menu.item", "Item", item_menu(app, can_edit, has_site)),
        Menu::new(
            "keys.menu.tools",
            "Tools",
            [
                item("keys.generator", "Generator...").enabled(open),
                item("keys.leaks", "Check for leaked passwords...").enabled(open),
                MenuItem::line(),
                item("keys.computers", "Computers...").enabled(open),
                item("keys.one-password", "1Password...").enabled(open),
                item("keys.put-back", "Put everything back...").enabled(open),
                MenuItem::line(),
                item("keys.options", "Options..."),
            ],
        ),
        Menu::help("keys"),
    ])
}

/// **New**, in the menu and in the toolbar.
pub fn new_items() -> Vec<MenuItem> {
    let new = |kind: &Kind| {
        let id = format!("{NEW}.{}", kind.as_str());
        MenuItem::new(id, kind.one()).icon(rows::icon(kind))
    };
    KINDS.iter().map(new).collect()
}

fn item_menu(app: &Keys, can_edit: bool, has_site: bool) -> Vec<MenuItem> {
    let item = |id: &str, words: &str| MenuItem::new(id, words);
    let marked = app.marked_rows();
    let is_open = app.is_open() && !marked.is_empty();
    if app.place == Where::Deleted {
        return vec![
            item("keys.bring-back", "Bring back").enabled(is_open),
            item("keys.erase", "Delete for good...")
                .keys("Delete")
                .enabled(is_open),
            MenuItem::line(),
            item("keys.erase-all", "Delete everything here for good...")
                .enabled(app.is_open() && !app.list.is_empty()),
        ];
    }
    if app.place == Where::Allowed {
        let some = app.is_open() && !app.allowed.is_empty();
        return vec![
            item(log::TAKE_BACK, "Take back").enabled(some),
            item(log::TAKE_ALL_BACK, "Take all back").enabled(some),
        ];
    }
    let ignores = app.place == Where::ToLookAt && app.look_line().is_some();
    let one = marked.first().filter(|_| marked.len() == 1);
    let asks = one.filter(|row| row.kind.is_for_programs());
    let mut items = vec![
        item("keys.edit", "Edit...")
            .keys("Alt+Return")
            .enabled(app.is_open() && can_edit),
        item("keys.site", "Open website")
            .keys("Ctrl+U")
            .enabled(app.is_open() && has_site),
        MenuItem::line(),
        item("keys.asks-always", "Ask every time")
            .checked(asks.is_some_and(|row| row.asks_always))
            .enabled(app.is_open() && asks.is_some()),
    ];
    if app.place == Where::ToLookAt {
        items.push(item("keys.look.ignore", "Ignore").enabled(ignores));
    }
    items.push(MenuItem::line());
    let can_go = is_open && marked.iter().all(|row| row.kind != Kind::App);
    items.push(item("keys.delete", "Delete").keys("Delete").enabled(can_go));
    items
}

/// What a right-click on a row offers.
pub fn row_menu(app: &Keys) -> Vec<MenuItem> {
    let Some(row) = app.chosen() else {
        return Vec::new();
    };
    let can_edit = app.can_edit(row);
    let more = item_menu(app, can_edit, app.site_of(row).is_some());
    if app.place == Where::Deleted {
        return more;
    }
    // The bold one is what a double-click does.
    let more = more.into_iter().map(|item| match item.id == "keys.edit" {
        true => item.bold(),
        false => item,
    });
    let item = |id: &str, words: &str| MenuItem::new(id, words);
    let copies = page::copies(&row.kind).map(|words| item("keys.copy", words));
    let user = (!row.user.is_empty()).then(|| item("keys.copy-user", "Copy user name"));
    let code = row
        .has_code
        .then(|| item("keys.copy-code", "Copy one-time code"));
    let first: Vec<MenuItem> = copies.into_iter().chain(user).chain(code).collect();
    let line = (!first.is_empty()).then(MenuItem::line);
    first.into_iter().chain(line).chain(more).collect()
}

fn tools(app: &Keys) -> View {
    let open = app.is_open();
    let row = app.chosen().filter(|row| open && row.deleted.is_none());
    let find = search_field(FIND, app.find.as_str())
        .hint("Find")
        .name("Find")
        .disabled(!open);
    let copies = row.and_then(|row| page::copies(&row.kind));
    tool_bar([
        tool(NEW, "key-new")
            .words("New")
            .only_drop()
            .disabled(!open),
        tool_line(),
        tool("keys.copy", "copy")
            .words(copies.unwrap_or("Copy password"))
            .disabled(copies.is_none()),
        tool("keys.copy-user", "person")
            .words("Copy user name")
            .disabled(row.is_none_or(|row| row.user.is_empty())),
        tool("keys.site", "open-outside")
            .words("Open website")
            .disabled(row.is_none_or(|row| app.site_of(row).is_none())),
        tool_line(),
        tool("keys.lock", "lock").words("Lock").disabled(!open),
        spacer(),
        field_box(Some("search".into()), find.grow(), None)
            .width(160.0)
            .margins(0.0, 3.0, 0.0, 0.0)
            .rigid()
            // So it is in the picture.
            .on_purpose(Flaw::Ragged),
    ])
}

fn status(app: &Keys, cx: &ViewCx) -> View {
    let words = match (app.is_open(), app.values.copied()) {
        (false, _) => String::new(),
        (_, Some(copied)) => format!("{} is on the clipboard for one minute", copied.what),
        _ => app.status_words(),
    };
    let allowed = row([icon("shield-on", 16.0), text(log::allowed_words(app))])
        .gap(4.0)
        .align(Align::Center)
        .id("keys.status.allowed")
        .clickable();
    let allowed = match app.is_open() {
        true => allowed,
        false => text(""),
    };
    let sizes = &Look::built_in().size.keys;
    let one_password = app
        .is_open()
        .then(|| there::in_status_bar(&app.one_password, cx.now()))
        .flatten()
        .map(|(picture, words)| {
            row([icon(picture, 16.0), text(words.as_str()).cut_end().grow()])
                .gap(4.0)
                .align(Align::Center)
                .id("keys.status.one-password")
                .name(words)
                .clickable()
                .width(sizes.status)
        });
    status_bar(
        [label("keys.status", words)]
            .into_iter()
            .chain(one_password)
            .chain([allowed.width(150.0)]),
    )
}

// --- At the left --------------------------------------------------------------------------------------------------------------

/// The rows of the tree that show.
pub fn all_places(app: &Keys) -> (Vec<Where>, Branches) {
    let more = [Where::Allowed, Where::Log, Where::ToLookAt, Where::Deleted];
    let apps = app.shows_apps.then_some(Where::Apps);
    let kinds = || {
        let known = KINDS.into_iter().map(Where::Kind);
        let has_newer = app.rows.iter().any(|row| Where::Others.has(row));
        known.chain(has_newer.then_some(Where::Others)).collect()
    };
    tree_rows(
        std::iter::once(Where::All).chain(more).chain(apps),
        |place| (*place == Where::All).then(kinds),
        |_| app.unfolds,
    )
}

fn places(app: &Keys, cx: &ViewCx) -> View {
    let (places, branches) = all_places(app);
    List::new(PLACES, places.len())
        .name("Kinds")
        .selection(&Selection::maybe(
            places.iter().position(|place| *place == app.place),
        ))
        .tree(&branches)
        .show(cx, |at| {
            let place = &places[at];
            let count = match app.count(place) {
                0 => String::new(),
                count => count.to_string(),
            };
            let picture = match (place, &*count) {
                (Where::Deleted, "") => "trash",
                _ => place.icon(),
            };
            row([
                named(picture, place.title(), false).grow(),
                text(count.as_str()).soft().rigid(),
            ])
            .paddings(0.0, 7.0, 0.0, 0.0)
            .id(format!("{PLACE}{}", place.key()))
            .name(place.title())
            .value(count)
        })
        .bar_when_needed()
        .surface(Part::Sunk)
        .share(0.0)
        .rigid()
}

// --- The list -----------------------------------------------------------------------------------------------------------------

fn nothing_here(app: &Keys) -> View {
    // What another password manager has are logins, so the ways in are there and where everything is.
    let has_ways = matches!(app.place, Where::All | Where::Kind(Kind::Login))
        && !app.is_finding()
        && app.only.is_none();
    let (what, more) = match (&app.place, app.is_finding()) {
        (_, true) => (
            "Nothing fits",
            "Find looks at names, addresses and folders, and never at what is secret.",
        ),
        (Where::Deleted, _) => (
            "Nothing is deleted",
            "What you delete stays here for 30 days.",
        ),
        (Where::Apps, _) if app.apps_closed => (
            "They are still closed",
            "They open a moment after you sign in.",
        ),
        (Where::Apps, _) => ("No app has saved a password", ""),
        _ if app.only.is_some() => ("None of them is here any more", ""),
        (Where::Kind(Kind::SshKey), _) => (
            "No SSH key yet",
            "File, Move in SSH keys takes over those that you have. Programs then use them without seeing them.",
        ),
        (Where::Kind(Kind::Project), _) => (
            "No project yet",
            "The values of a .env are safe here, and doma keys run starts a program with them.",
        ),
        _ if has_ways => (
            "Nothing in here yet",
            "New makes an entry. What another password manager has comes in here:",
        ),
        _ => ("Nothing in here yet", "New makes an entry."),
    };
    if !has_ways {
        return empty("keys.empty", what, more).surface(Part::Sunk);
    }
    let ways = row([
        button("keys.one-password", "Always the same as 1Password..."),
        button("keys.import", "Import a file..."),
    ])
    .gap(6.0)
    .margins(12.0, 0.0, 0.0, 0.0);
    column([
        text(what).strong().id("keys.empty"),
        text(more).soft(),
        ways,
    ])
    .gap(4.0)
    .align(Align::Center)
    .justify(Justify::Center)
    .surface(Part::Sunk)
}

/// The column **For**. An app has a name that people know: `Signal`, and not `org.signal.signal`.
fn about(row: &Row) -> String {
    match row.kind {
        Kind::App => clean(&doma_keys::apps::people(&row.about, &row.title), 60),
        _ => clean(&row.about, 100),
    }
}

/// The name. Behind it is the vault that others can write to, too, and at the right a phone if 1Password has the same.
fn name_cell(row: &Row, title: &str) -> View {
    let name = named(rows::icon(&row.kind), title, false);
    // The title is from somebody else, too. A long one becomes shorter, and doesn't push the vault out of sight.
    let shared = rows::shared(row).map(|vault| {
        text(vault)
            .soft()
            .rigid()
            .id(format!("{VAULT}{}", row.id))
            .margins(0.0, 0.0, 0.0, 2.0)
    });
    let is_there = !row.vault.is_empty() && row.deleted.is_none();
    let phone = is_there.then(|| [spacer(), icon("phone", 16.0).rigid()]);
    name.children(shared).children(phone.into_iter().flatten())
}

fn items(app: &Keys, cx: &ViewCx) -> View {
    if app.list.is_empty() {
        return nothing_here(app);
    }
    let is_deleted = app.place == Where::Deleted;
    let columns = match is_deleted {
        true => app.columns.deleted.fit(cx, ITEMS),
        false => app.columns.items.fit(cx, ITEMS),
    };
    let now = cx.now();
    let last = |row: &Row| match (&row.used, row.deleted) {
        (_, Some(deleted)) => {
            let goes = deleted.checked_add(jiff::SignedDuration::from_hours(24 * 30));
            let goes = goes.map(|goes| when::day(goes, now)).unwrap_or_default();
            [when::last(deleted, now), goes]
        }
        (Some(used), _) => [when::last(used.at, now), clean(&used.by, 60)],
        (None, _) => ["Never".into(), String::new()],
    };
    List::new(ITEMS, app.list.len())
        .name("Items")
        .columns(&columns)
        .selection(&app.selection)
        .many()
        .typing()
        .menu_on_rows()
        .show(cx, |at| {
            let Some(row) = app.row_at(at) else {
                return View::new();
            };
            let title = clean(&row.title, 100);
            let [used, by] = last(row);
            let never = row.used.is_none() && row.deleted.is_none();
            let name = match rows::shared(row) {
                Some(vault) => format!("{title} {vault}"),
                None => title.clone(),
            };
            let cells = [
                name_cell(row, &title),
                text(about(row)).cut_end(),
                text(used).cut_end().when(never, View::soft),
                text(by).cut_end(),
            ];
            columns
                .row(cx, cells)
                .id(format!("{ROW}{}", row.id))
                .name(name)
                .value(about(row))
                .with_menu()
        })
        .bar_when_needed()
        .surface(Part::Sunk)
        .first_focus()
}

// --- To look at ---------------------------------------------------------------------------------------------------------------

fn look_at(app: &Keys, cx: &ViewCx) -> View {
    if app.look_rows.is_empty() {
        let (what, more) = match (&app.look_problem, app.is_finding()) {
            (Some(why), _) => ("Doma can't say what there is to look at", why.as_str()),
            (_, true) => ("Nothing fits", ""),
            _ => (
                "Everything is fine",
                "Weak passwords, those that you use twice and tokens that end soon are here. Tools can also check for leaked ones.",
            ),
        };
        return empty("keys.empty", what, more).surface(Part::Sunk);
    }
    let columns = app.columns.look_at.fit(cx, LOOK_AT);
    List::new(LOOK_AT, app.look_rows.len())
        .name("To look at")
        .columns(&columns)
        .selection(&Selection::maybe(app.look_at))
        .menu_on_rows()
        .show(cx, |at| {
            let line = &app.look_lines[app.look_rows[at]];
            let what = line.what(&app.rows, cx.now());
            let entries = line.entries(&app.rows);
            let cells = [
                row([icon(line.icon(), 16.0), text(what.as_str()).cut_end()])
                    .gap(4.0)
                    .align(Align::Center),
                text(entries.as_str()).cut_end(),
            ];
            columns
                .row(cx, cells)
                .id(format!("{LOOK_AT}.{at}"))
                .name(what)
                .value(entries)
                .with_menu()
        })
        .bar_when_needed()
        .surface(Part::Sunk)
        .first_focus()
}

fn look_at_details(app: &Keys, cx: &ViewCx) -> View {
    let Some(line) = app.look_line() else {
        return lower::nothing();
    };
    let head = lower::head(
        line.icon(),
        &line.title(&app.rows),
        line.what(&app.rows, cx.now()),
        std::iter::empty(),
    );
    let foot = line.does().into_iter().map(|does| {
        button(
            format!("keys.look.{}", does.key()),
            line.words(does, &app.rows),
        )
    });
    lower::sheet([
        head,
        lower::line(),
        paragraph(line.advice()).id("keys.look.advice"),
        row(foot).gap(6.0).margins(10.0, 0.0, 0.0, 0.0),
    ])
}

// --- Small windows ------------------------------------------------------------------------------------------------------------

pub fn trouble(trouble: &Trouble) -> View {
    let ok = button("keys.trouble.ok", "OK").on_return().on_escape();
    alert(
        TROUBLE,
        "warning",
        trouble.what.as_str(),
        trouble.why.as_str(),
        [ok],
    )
}

pub fn sure(sure: &Sure) -> View {
    let (what, more, yes) = sure.words();
    let yes = button("keys.sure.yes", yes).on_return();
    let cancel = button("keys.sure.cancel", "Cancel").on_escape();
    let no = matches!(sure, Sure::Unsaved { .. }).then(|| button("keys.sure.no", "Don't save"));
    let picture = match sure {
        Sure::Unsaved { .. } | Sure::Replace(_) => "question",
        _ => "warning",
    };
    alert(
        SURE,
        picture,
        what,
        more,
        [yes].into_iter().chain(no).chain([cancel]),
    )
}

/// Which value the field on the page **General** has.
pub fn current(row: &Row, name: &str) -> Which {
    Which {
        id: row.id.clone(),
        field: name.into(),
        since: None,
    }
}

/// Why the window has nothing to show: a picture, what it is, what helps, and the ID of a button.
pub type Closed = (
    &'static str,
    &'static str,
    &'static str,
    Option<&'static str>,
);

pub fn why_closed(state: State) -> Closed {
    match state {
        State::Open | State::Opening => ("key", "Opening...", "", None),
        State::New => (
            "key",
            "Doma Keys begins with your next sign-in",
            "Sign out and in again, and it makes a place for your passwords and keys that only your own password opens.",
            None,
        ),
        State::Locked => (
            "lock",
            "Doma Keys is locked",
            "It opens by itself when you unlock the screen or sign in.",
            Some("keys.unlock"),
        ),
        State::OtherPassword => (
            "lock",
            "Doma Keys needs your old password",
            "Your password was changed while Doma Keys was locked. Type the one from before once, or the 24 words. Nothing is lost.",
            Some("keys.unlock"),
        ),
        State::Damaged => (
            "warning",
            "No password opens Doma Keys any more",
            "The file that opens it is damaged. Your entries are still there, and the 24 words open them.",
            Some("keys.unlock"),
        ),
        State::Other => (
            "info",
            "Doma Keys is newer than this window",
            "Close this window and open it again.",
            None,
        ),
    }
}

pub fn count_words(app: &Keys) -> String {
    let marked = app.selection.len();
    let all = app.count(&app.place);
    match app.place {
        _ if marked > 1 => format!("{marked} of {} selected", pieces(app.list.len(), "item")),
        _ if app.is_finding() || app.only.is_some() => {
            format!("{} of {}", app.list.len(), pieces(all, "item"))
        }
        _ => pieces(all, "item"),
    }
}
