use super::{chooser, parts};
use crate::desk::Desk;
use crate::page::{Cx, WINDOW};
use crate::pages::git::{Git, Msg};
use doma_changes::author;
use doma_toolkit::{
    Event, Track, Value, View, ViewCx, What, WindowSpec, button, column, group, icon, label, row,
    text_field,
};

const CHOOSER: &str = "git.chooser";
pub const ADDRESS: &str = "settings.git.private";
/// The width of the words before a field. What belongs to the field stands below it.
const LABEL: f32 = 60.0;

pub fn view(page: &Git, desk: &Desk, cx: &ViewCx) -> View {
    let key = page.key_words(desk);
    let print = key.as_ref().map(|k| k.print.as_str()).unwrap_or_default();
    let whole = key.as_ref().and_then(|k| k.whole.as_deref());
    let title = key.as_ref().map(|k| k.title.as_str()).unwrap_or_default();
    let copy = if page.is_copied() { "Copied" } else { "Copy" };
    let about = column([
        label("settings.git.key", title).cut_middle().strong(),
        // Without a key there are words here, and all of them have to show.
        match whole {
            Some(whole) => label("settings.git.fingerprint", print).value(whole),
            None => parts::words("settings.git.fingerprint", print),
        }
        .soft(),
    ]);
    let keys = row([
        icon("key", cx.look().size.icon),
        about.grow(),
        button("settings.git.copy-key", copy).enabled(key.is_some()),
        button("settings.git.choose-key", "Choose another…").enabled(key.is_some()),
    ])
    .gap(10.0);
    let about = "Push keeps your versions and the files you included on a Git host. From there, this computer or a new one gets everything back.";
    let identity = match &page.author {
        Some(author) if !author.missing() => column([
            label("settings.git.name", author.name.as_str())
                .cut_end()
                .strong(),
            label("settings.git.email", author.email.as_str()).cut_middle(),
        ]),
        Some(_) => label("settings.git.missing", "Doma will ask when you commit."),
        None => label("settings.git.unknown", "The author is unavailable.").soft(),
    };
    let change = button("settings.git.author", "Change…").enabled(page.author.is_some());
    let note = "The repository has to be private, because everything is in it. If strangers can read it, Doma warns you before \
                the first push.";
    column([
        parts::words("settings.git.about", about),
        address(page, desk, cx),
        group("settings.git.keys", "Key that opens it", [keys]),
        group(
            "settings.git.author-box",
            "Author of new commits",
            [row([identity.grow(), change]).gap(cx.look().size.changes.gap)],
        ),
        parts::words("settings.git.note", note).soft(),
    ])
}

fn address(page: &Git, desk: &Desk, cx: &ViewCx) -> View {
    let id = ADDRESS;
    let left = LABEL + cx.look().size.settings.label_gap[0];
    let standing = page.standing(desk);
    let field = text_field(id, page.address(desk))
        .hint("git@codeberg.org:you/doma-profile.git")
        .invalid(page.has_problem())
        .enabled(desk.setup().is_some())
        .profile_key("git.private")
        .tells_leave()
        .grow();
    let last = page
        .last(desk)
        .map(|words| label(format!("{id}.last"), words).margins(8.0, 0.0, 0.0, left));
    let above = if last.is_some() { 3.0 } else { 8.0 };
    let standing = standing.map(|(tone, words)| {
        let line = parts::words(format!("{id}.standing"), words).margins(above, 0.0, 0.0, left);
        let value = match page.has_problem() {
            true => "problem",
            false => page.readers(),
        };
        parts::tone(line, tone).value(value)
    });
    let field = parts::labeled(Track::Is(LABEL.into()), [("Address", field)]);
    group(
        format!("{id}.box"),
        "Your repository",
        [field].into_iter().chain(last).chain(standing),
    )
}

pub fn event(page: &mut Git, event: &Event, desk: &Desk, cx: &mut Cx<Msg>) {
    if event.window == CHOOSER {
        if event.id == "settings.git.doma-key" && event.what == What::Activate {
            return page.use_domas_key(desk, cx);
        }
        match chooser::event(page.chooser_mut(), event) {
            Some(chooser::Done::Close) => page.close_chooser(),
            Some(chooser::Done::Up) => page.up(cx),
            Some(chooser::Done::Choose(path)) => page.pick(&path, desk, cx),
            None => {}
        }
        return;
    }
    match (event.id.as_str(), &event.what) {
        (key @ ("changes.auto-commit" | "changes.auto-push"), What::Change(Value::Bool(on))) => {
            cx.apply(vec![doma_profile::Change::Set {
                key: key.into(),
                value: (*on).into(),
                computers: desk.this_computer(),
            }]);
        }
        (ADDRESS, What::Change(Value::Text(text))) => page.edit(text.as_str(), desk),
        (ADDRESS, What::Submit | What::Leave) => page.commit(desk, cx),
        (ADDRESS, What::Cancel) => page.undo(),
        ("", What::Active(true)) => page.look_again(desk, cx),
        ("settings.git.author", What::Activate) => {
            page.editor = page.author.clone().map(author::Editor::new)
        }
        ("settings.git.copy-key", What::Activate) => page.copy(desk, cx),
        ("settings.git.choose-key", What::Activate) => page.open_chooser(cx),
        _ => {}
    }
}

pub fn automatic(desk: &Desk) -> View {
    let setup = desk.setup();
    let switch = |key: &str, title: &str, on| {
        doma_toolkit::check_box(key, title, on)
            .profile_key(key)
            .enabled(setup.is_some())
    };
    column([
        parts::words("auto.scope", "Doma can commit changes you make in its windows, such as installing an app or choosing a wallpaper. You still commit files you edit by hand."),
        group("auto.local", "On this computer", [
            switch("changes.auto-commit", "Commit my changes automatically", setup.is_some_and(|s| s.changes.auto_commit)),
            parts::words("auto.commit.info","Doma waits until you close the window or make no more changes for 30 seconds.").margins(4.,0.,0.,20.),
        ]),
        group("auto.remote", "In your repository", [
            switch("changes.auto-push", "Push my commits automatically", setup.is_some_and(|s| s.changes.auto_push)),
            parts::words("auto.push.info","Doma pushes after a commit and when you sign out. Automatic pushes are at least 2 minutes apart. You can always push now in Your changes.").margins(4.,0.,0.,20.),
        ]),
    ])
}

pub fn windows(page: &Git) -> Vec<WindowSpec> {
    if page.editor.is_some() {
        return vec![author::Editor::window(WINDOW, false)];
    }
    let open = page.chooser().is_some();
    let window = open.then(|| chooser::window(CHOOSER, "Choose an SSH key", WINDOW));
    window.into_iter().collect()
}

pub fn window_view(page: &Git, cx: &ViewCx) -> View {
    if let Some(editor) = &page.editor {
        return editor.view(false);
    }
    let back = page
        .has_other_key()
        .then(|| button("settings.git.doma-key", "Use the one Doma made"));
    page.chooser().map_or_else(View::new, |chooser| {
        chooser::view(chooser, page.folders(), back.into_iter().collect(), cx)
    })
}
