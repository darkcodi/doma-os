use super::{chooser, parts};
use crate::desk::Desk;
use crate::page::{Cx, WINDOW};
use crate::pages::git::{Git, Msg, Tone, Which};
use doma_toolkit::{
    Event, Track, Type, Value, View, ViewCx, What, WindowSpec, button, column, group, icon, label,
    row, text_field,
};

const CHOOSER: &str = "git.chooser";
const PRIVATE: &str = "settings.git.private";
const PUBLIC: &str = "settings.git.public";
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
            Some(whole) => label("settings.git.fingerprint", print)
                .text(Type::Mono)
                .value(whole),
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
    let note = "If strangers can read the private one, Doma warns you before the first push.";
    column([
        address(page, Which::Private, desk, cx),
        address(page, Which::Public, desk, cx),
        group("settings.git.keys", "Key that opens them", [keys]),
        parts::words("", note).soft(),
    ])
}

fn address(page: &Git, which: Which, desk: &Desk, cx: &ViewCx) -> View {
    let (id, title, hint, key) = match which {
        Which::Private => (
            PRIVATE,
            "Your profile, private",
            "git@codeberg.org:you/doma-profile.git",
            "git.private",
        ),
        Which::Public => (
            PUBLIC,
            "For sharing, public",
            "git@codeberg.org:you/my-desktop.git",
            "git.public",
        ),
    };
    let left = LABEL + cx.look().size.settings.label_gap[0];
    let standing = page.standing(which, desk);
    let field = text_field(id, page.address(which, desk))
        .hint(hint)
        .invalid(page.has_problem(which))
        .text(Type::Mono)
        .enabled(desk.setup().is_some())
        .profile_key(key)
        .tells_leave()
        .grow();
    let last = page
        .last(which, desk)
        .map(|words| label(format!("{id}.last"), words).margins(8.0, 0.0, 0.0, left));
    let above = if last.is_some() { 3.0 } else { 8.0 };
    let standing = standing.map(|(tone, words)| {
        let line = parts::words(format!("{id}.standing"), words).margins(above, 0.0, 0.0, left);
        let value = match (which, tone) {
            (Which::Private, _) => page.readers(),
            (_, Tone::Warning) => "problem",
            _ => "",
        };
        parts::tone(line, tone).value(value)
    });
    let field = parts::labeled(Track::Is(LABEL.into()), [("Address", field)], cx);
    group(
        format!("{id}.box"),
        title,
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
    let which = match event.id.as_str() {
        PRIVATE => Some(Which::Private),
        PUBLIC => Some(Which::Public),
        _ => None,
    };
    match (which, event.id.as_str(), &event.what) {
        (Some(which), _, What::Change(Value::Text(text))) => page.edit(which, text.as_str(), desk),
        (Some(which), _, What::Submit | What::Leave) => page.commit(which, desk, cx),
        (Some(which), _, What::Cancel) => page.undo(which),
        (_, "", What::Active(true)) => page.look_again(desk, cx),
        (_, "settings.git.copy-key", What::Activate) => page.copy(desk, cx),
        (_, "settings.git.choose-key", What::Activate) => page.open_chooser(cx),
        _ => {}
    }
}

pub fn windows(page: &Git) -> Vec<WindowSpec> {
    let open = page.chooser().is_some();
    let window = open.then(|| chooser::window(CHOOSER, "Choose an SSH key", WINDOW));
    window.into_iter().collect()
}

pub fn window_view(page: &Git, cx: &ViewCx) -> View {
    let back = page
        .has_other_key()
        .then(|| button("settings.git.doma-key", "Use the one Doma made"));
    page.chooser().map_or_else(View::new, |chooser| {
        chooser::view(chooser, page.folders(), back.into_iter().collect(), cx)
    })
}
