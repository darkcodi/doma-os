//! The window System Properties: a sheet with tabs. What one changes here takes effect at once, so it only has **Close**.

use crate::machine::{self, built_in};
use crate::model::{About, Tab};
use crate::view::{Beside, build_line, ids, newer_lines, profile_line, trouble_line, windows};
use crate::words::plain;
use doma_toolkit::*;

pub fn window() -> WindowSpec {
    let width = Look::built_in().size.open.system[0];
    WindowSpec::dialog(windows::ABOUT, "System Properties", "", width).icon("computer")
}

pub fn view(about: &About, beside: &Beside, cx: &ViewCx) -> View {
    let at = Tab::ALL.iter().position(|tab| *tab == about.tab());
    let page = match about.tab() {
        Tab::General => general(about, beside, cx),
        Tab::Name => name(about, beside),
        Tab::Hardware => hardware(beside, cx),
        Tab::Updates => updates(about, cx),
        Tab::Advanced => advanced(about),
    };
    // Without the service, most of it is empty. Every tab says why.
    let trouble = trouble_line(about).map(|line| line.margins(10.0, 0.0, 0.0, 0.0));
    let page = column([page.grow()].into_iter().chain(trouble));
    sheet(
        ids::TABS,
        at.unwrap_or_default(),
        Tab::ALL.map(|tab| Choice::new(tab.name()).id(tab_id(tab))),
        page,
        [button(ids::CLOSE, "Close").on_escape()],
    )
    .min_height(cx.look().size.open.system[1])
    .id(ids::ABOUT_WINDOW)
    .name("System Properties")
}

/// `about.tab.hardware`
pub fn tab_id(tab: Tab) -> String {
    format!("{}{}", ids::TAB, tab.key())
}

/// An icon and what the tab is for.
fn about_the_tab(picture: &str, words: &str) -> View {
    row([icon(picture, 32.0).rigid(), paragraph(words).grow()])
        .gap(12.0)
        .margins(0.0, 0.0, 16.0, 0.0)
}

fn general(about: &About, beside: &Beside, cx: &ViewCx) -> View {
    let sizes = &cx.look().size.system;
    let now = cx.now();
    let machine = beside.machine.clone().unwrap_or_default();
    // A line that has nothing to say isn't there.
    let part = |title: &str, lines: Vec<(&str, String)>| {
        let lines = lines.into_iter().filter(|(_, words)| !words.is_empty());
        let lines = lines.map(|(id, words)| label(id, words.as_str()).tooltip(words));
        let lines: Vec<View> = lines.collect();
        (!lines.is_empty()).then(|| {
            column([
                text(title),
                column(lines).gap(1.0).margins(1.0, 0.0, 0.0, sizes.indent),
            ])
        })
    };
    let nixos = match machine.nixos.as_str() {
        "" => String::new(),
        number => format!("NixOS {}", plain(number)),
    };
    let system = vec![
        ("about.system", "Doma OS".to_string()),
        ("about.version", about.version()),
        ("about.build-revision", about.commit(now)),
        ("about.nixos", nixos),
    ];
    let running = beside.started.as_ref();
    let running = running.map(|then| format!("Running since {}", crate::model::since(then, now)));
    let computer = vec![
        ("about.model", plain(&machine.model)),
        ("about.processor", machine::processor(&machine)),
        ("about.memory", machine::memory(&machine)),
        ("about.graphics", plain(&machine.cards.join(", "))),
        ("about.running", running.unwrap_or_default()),
    ];
    let newer = about.newer(now).filter(|newer| newer.update);
    let newer = newer.map(|_| {
        link(ids::NEW_VERSION, "A newer Doma is available")
            .align_self(Align::Start)
            .margins(3.0, 0.0, 0.0, sizes.indent)
    });
    let system = part("System:", system).into_iter().chain(newer);
    let owner = part(
        "This computer belongs to:",
        vec![("about.owner", about.owner())],
    );
    let computer = part("Computer:", computer);
    let words = [column(system)].into_iter().chain(owner).chain(computer);
    row([
        icon("computer", sizes.picture)
            .margins(sizes.above, 0.0, 0.0, 0.0)
            .align_self(Align::Start)
            .rigid(),
        column(words)
            .gap(14.0)
            .margins(10.0, 0.0, 0.0, sizes.left - sizes.picture)
            .grow(),
    ])
    .align(Align::Start)
    .paddings(0.0, 0.0, 0.0, 18.0)
}

fn name(about: &About, beside: &Beside) -> View {
    let mine = plain(about.computer().unwrap_or_default());
    let host = beside.machine.as_ref().map(|machine| plain(&machine.host));
    let host = host.unwrap_or_default();
    let is_new = !mine.is_empty() && !host.is_empty() && mine != host;
    let mut parts = vec![
        about_the_tab(
            "computer",
            "Other computers on the network find this one by its name. History calls it that, too.",
        ),
        form([
            line(
                "Computer name:",
                row([
                    text_field(ids::NAME, about.typed_name())
                        .invalid(about.name_problem().is_some())
                        .enabled(!mine.is_empty())
                        .grow(),
                    button(ids::RENAME, "Rename").enabled(about.can_rename()),
                ])
                .gap(8.0)
                .grow(),
            ),
            line("On the network:", label("about.host", host)),
        ])
        .label_width(Track::Is(110.0.into())),
    ];
    parts.extend(about.name_problem().map(|problem| {
        label("about.name-problem", plain(problem))
            .wrapped()
            .ink(Paint::Warn)
            .margins(10.0, 0.0, 0.0, 0.0)
    }));
    if is_new {
        let words = "The network gets the new name once that change is active.";
        parts.push(
            label("about.new-name", words)
                .wrapped()
                .margins(10.0, 0.0, 0.0, 0.0),
        );
    }
    column(parts)
}

fn hardware(beside: &Beside, cx: &ViewCx) -> View {
    let sizes = &cx.look().size.system;
    let list = beside.machine.as_ref().map(built_in).unwrap_or_default();
    let count = list.len();
    let mut seen: Vec<&str> = Vec::new();
    let rows = list.iter().flat_map(|built| {
        seen.push(built.what);
        let number = seen.iter().filter(|what| **what == built.what).count();
        // `about.built.disk`, `about.built.disk-2`
        let mut id = format!("about.built.{}", built.what.to_lowercase());
        if number > 1 {
            id = format!("{id}-{number}");
        }
        [
            icon(built.icon, 16.0),
            text(built.what).height(sizes.line),
            label(id, built.is.as_str()).tooltip(built.is.as_str()),
        ]
    });
    let columns = [
        Track::Is(sizes.icon.into()),
        Track::Is(sizes.what.into()),
        Track::Share(1.0, 0.0.into()),
    ];
    let list = grid(columns, rows).paddings(6.0, 8.0, 6.0, 8.0);
    let mut list = scroll("about.built", list)
        .name("What is built in")
        .surface(Part::Sunk);
    // Without a scroll bar if there is nothing to scroll.
    if let Some(scroll) = &mut list.scroll {
        scroll.down = count as f32 > sizes.lines;
    }
    let devices = buttons([button(ids::DEVICES, "Device Manager…")]).margins(10.0, 0.0, 0.0, 0.0);
    column([list, devices])
}

fn updates(about: &About, cx: &ViewCx) -> View {
    let mut parts = vec![
        about_the_tab(
            "updates",
            "This is the Doma that runs here. A newer one comes from the same place, until you choose another.",
        ),
        group(
            "about.sources",
            "Where Doma comes from",
            [row([
                build_line(about).grow(),
                button(ids::CHANGE_BUILD, "Change…"),
            ])
            .gap(10.0)],
        ),
    ];
    let newer = newer_lines(about, cx);
    if !newer.is_empty() {
        parts
            .push(group("about.newer-group", "Newer versions", newer).margins(18.0, 0.0, 0.0, 0.0));
    }
    column(parts)
}

fn advanced(about: &About) -> View {
    let recovery = "For an earlier version, press Space while Starting Doma shows. The recovery key opens your \
                    passwords if this computer is lost.";
    let problems = "What the system, Doma and your apps have written down.";
    column([
        leads_to(
            ("about.profile-group", "Your profile", "history"),
            [
                paragraph("This version of your profile is running:"),
                profile_line(about),
            ],
            button(ids::HISTORY, "History…"),
        ),
        leads_to(
            ("about.recovery-group", "Startup and Recovery", "key"),
            [paragraph(recovery)],
            button(ids::RECOVERY_KEY, "Recovery key…"),
        )
        .margins(15.0, 0.0, 0.0, 0.0),
        leads_to(
            ("about.problems-group", "Problems", "events"),
            [paragraph(problems)],
            button(ids::EVENTS, "Event Viewer…"),
        )
        .margins(15.0, 0.0, 0.0, 0.0),
    ])
}

/// A group with a picture, some words, and the button to the window that has the rest.
fn leads_to<const N: usize>(
    (id, title, picture): (&str, &str, &str),
    words: [View; N],
    more: View,
) -> View {
    let more = buttons([more]).margins(5.0, 0.0, 0.0, 0.0);
    let words = column(words.into_iter().chain([more])).grow();
    let picture = icon(picture, 32.0).align_self(Align::Start).rigid();
    group(id, title, [row([picture, words]).gap(12.0)])
}
