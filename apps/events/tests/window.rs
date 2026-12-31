//! Event Viewer as a person sees it: clicks and keys through the real layout, on a made-up journal.
//!
//! `DOMA_PICTURES=folder cargo test -p doma-events --test window` writes a picture of every state.

use doma_events::app::{APP, Viewer};
use doma_events::journal::Journal;
use doma_screens::protocol::Node;
use doma_toolkit::Harness;
use serde_json::{Value, json};

type App = Harness<Viewer>;

fn open() -> App {
    let mut app = Harness::with(APP, 1.0, Value::Null, Vec::new(), |start, cx| {
        Viewer::with(Journal::Pretended, start, cx)
    });
    app.wait();
    app
}

fn picture(app: &mut App, name: &str) {
    if let Some(folder) = std::env::var_os("DOMA_PICTURES") {
        app.set_scale(1.5);
        app.save_picture(std::path::Path::new(&folder).join(format!("{name}.png")))
            .unwrap();
        app.set_scale(1.0);
    }
}

/// All texts in a control and below it.
fn words(node: &Node) -> String {
    let below: Vec<String> = node.children.iter().map(words).collect();
    format!("{} {}", node.name, below.join(" "))
}

/// A control of the window itself, also while a dialog is in front of it.
fn below(app: &App, id: &str) -> Node {
    fn find(node: Node, id: &str) -> Option<Node> {
        if node.id == id {
            return Some(node);
        }
        node.children.into_iter().find_map(|child| find(child, id))
    }
    find(app.tree_of("main"), id).unwrap_or_else(|| panic!("no {id}"))
}

fn status(app: &App) -> String {
    below(app, "events.status").name
}

/// Types into the filter, and waits until the search has begun and ended.
fn search(app: &mut App, text: &str) {
    app.click("events.contains");
    app.type_text(text);
    app.pass(std::time::Duration::from_millis(300));
    app.wait();
}

#[test]
fn the_newest_lines_come_first_and_older_ones_when_somebody_scrolls() {
    let mut app = open();
    picture(&mut app, "list");
    assert!(
        status(&app).starts_with("500 events so far, to 24 December"),
        "{}",
        status(&app)
    );
    let first = app.node("events.line.0");
    assert_eq!(first.value.as_deref(), Some("Information"));
    let mut before = 500;
    for _ in 0..3 {
        app.scroll("events.list", 1_000_000.0);
        app.wait();
        let count = status(&app)
            .split(' ')
            .next()
            .unwrap()
            .replace(',', "")
            .parse::<usize>()
            .unwrap();
        assert_eq!(count, before + 500);
        before = count;
    }
    // From the other end.
    app.click("events.list.column.date");
    app.wait();
    assert!(
        status(&app).contains("so far, to 21 December"),
        "{}",
        status(&app)
    );
    assert!(words(&app.node("events.line.0")).contains("2026-12-21"));
}

#[test]
fn profile_restores_log_and_columns_without_keeping_a_service_or_its_lines() {
    let mut app = open();
    let defaults = app.preferences();
    assert_eq!(defaults["log"], "system");
    app.click("events.menu.view");
    app.click("events.fold");
    app.click("events.list.column.date");
    app.click("events.log.this-computer");
    app.wait();
    let choices = app.preferences();
    assert_eq!(
        choices,
        json!({
            "everything": true, "oldest-first": true, "unfolded": true,
            "columns": {"widths": {}, "sort":"date", "backwards":false}
        })
    );
    assert!(app.saved()["app"].is_null());
    app.restart_with(json!({"app":{"log":"doma", "oldest-first":false}}));
    app.wait();
    assert!(app.node("events.log.this-computer").selected);
    assert_eq!(app.preferences(), choices);

    app.set_preferences(json!({"log":"security", "columns":{"widths":{"time":100.0}}}));
    app.wait();
    assert!(words(&app.node("events.list")).contains("New session 2 of user amber."));
    assert_eq!(app.preferences()["columns"]["widths"]["time"], 100.0);
    app.call(&["doma:events/service/bluetooth"]);
    app.wait();
    app.click("events.menu.view");
    app.click("events.fold");
    let linked = app.preferences();
    assert_eq!(linked["log"], "security");
    assert_eq!(linked["everything"], false);
    assert!(!linked.to_string().contains("bluetooth"));
    app.set_preferences(linked);
    assert!(app.node("events.log.this-computer").selected);
    assert!(app.has("events.only-service"));

    app.set_preferences(json!({}));
    app.wait();
    assert_eq!(app.preferences(), defaults);
    assert!(app.node("events.log.system").selected);
    assert!(app.has("events.only-service"));
    app.click("events.show-all");
    app.wait();
    assert!(words(&app.node("events.list")).contains("14 times"));
    app.click("events.log.doma");
    assert_eq!(app.preferences()["log"], "doma");
}

#[test]
fn a_log_shows_only_its_own_lines() {
    let mut app = open();
    app.click("events.log.security");
    app.wait();
    let list = words(&app.node("events.list"));
    assert!(list.contains("New session 2 of user amber."), "{list}");
    assert!(!list.contains("Lid closed"), "{list}");
    app.click("events.log.doma");
    app.wait();
    let list = words(&app.node("events.list"));
    assert!(
        list.contains("no mode for eDP-1") || list.contains("garden.raw"),
        "{list}"
    );
    assert!(!list.contains("firefox"), "{list}");
    picture(&mut app, "doma");
    // It is still there the next time.
    app.restart();
    app.wait();
    assert!(app.node("events.log.doma").selected);
}

#[test]
fn the_same_line_many_times_is_one_row_that_opens() {
    let mut app = open();
    let row = (0..20)
        .find(|row| words(&app.node(&format!("events.line.{row}"))).contains("14 times"))
        .expect("one that repeats");
    let (this, next) = (
        format!("events.line.{row}"),
        format!("events.line.{}", row + 1),
    );
    let below = app.node(&next).name;
    app.click(&format!("events.fold.{row}"));
    assert_eq!(app.node(&next).name, app.node(&this).name);
    assert!(!words(&app.node(&this)).contains("times"));
    app.click(&format!("events.fold.{row}"));
    assert_eq!(app.node(&next).name, below);
    app.double_click(&this);
    let facts = words(&app.node("events.facts"));
    assert!(facts.contains("14 times, from "), "{facts}");
}

#[test]
fn properties_go_from_one_line_to_the_next_and_copy_it() {
    let mut app = open();
    app.click("events.log.system");
    app.double_click("events.line.0");
    let first = words(&app.node("events.facts"));
    assert!(app.node("events.above").disabled);
    picture(&mut app, "properties");
    app.click("events.below");
    app.click("events.below");
    assert_ne!(words(&app.node("events.facts")), first);
    assert!(below(&app, "events.line.2").selected);
    app.click("events.above");
    app.click("events.above");
    assert_eq!(words(&app.node("events.facts")), first);
    app.click("events.copy");
    let copied = app.clipboard().clone();
    assert!(
        copied.starts_with("Type: ") && copied.contains("\nDate: 2026-12-24\n"),
        "{copied}"
    );
    app.press("Escape");
    assert_eq!(app.windows().len(), 1);
}

#[test]
fn a_filter_leaves_out_and_says_so() {
    let mut app = open();
    app.click("events.filter");
    app.click("events.kind.1");
    app.wait();
    app.click("events.kind.2");
    app.wait();
    search(&mut app, "USB");
    assert_eq!(status(&app), "2 events");
    assert_eq!(below(&app, "events.filtered").name, "Filtered");
    picture(&mut app, "filter");
    // The kernel calls it an error, and it means nothing.
    app.click("events.show-all");
    app.wait();
    search(&mut app, "Could not resolve symbol");
    app.click("events.close-dialog");
    app.double_click("events.line.0");
    let facts = words(&app.node("events.facts"));
    assert!(
        facts.contains("Information. The kernel says Error, but it is harmless"),
        "{facts}"
    );
    app.click("events.close-dialog");
    app.click("events.filter");
    search(&mut app, " and nobody writes this");
    assert_eq!(
        below(&app, "events.empty.what").name,
        "Nothing fits the filter"
    );
}

#[test]
fn what_helps_is_shown_before_it_is_copied() {
    let mut app = open();
    app.click("events.filter");
    search(&mut app, "failed to suspend async");
    app.click("events.close-dialog");
    app.click("events.line.0");
    app.press("Alt+Return");
    app.click("events.help");
    app.wait();
    picture(&mut app, "help");
    assert!(app.clipboard().is_empty());
    let left_out = app.node("events.left-out").name;
    assert!(
        left_out.starts_with("1 name of a network, 1 address, 1 address of a device"),
        "{left_out}"
    );
    app.click("events.copy-help");
    let copied = app.clipboard().clone();
    assert!(
        copied.contains("[network 1]") && copied.contains("Lid closed."),
        "{copied}"
    );
    assert!(
        !copied.contains("Lindenhof") && !copied.contains("amber"),
        "{copied}"
    );
    assert_eq!(status(&app), "The text for help is on the clipboard");
}

#[test]
fn the_same_line_all_over_doesnt_read_the_whole_journal() {
    let mut app = open();
    app.click("events.filter");
    search(&mut app, "Connection refused");
    app.click("events.close-dialog");
    let stopped = app.node("events.stopped").name;
    assert!(
        stopped.starts_with("The same line fills everything to Monday, 21 December"),
        "{stopped}"
    );
    assert!(
        status(&app).starts_with("2,500 events so far"),
        "{}",
        status(&app)
    );
    app.click("events.go-on");
    app.wait();
    assert!(status(&app).ends_with(" events"), "{}", status(&app));
    assert!(!app.has("events.stopped"));
    assert!(words(&below(&app, "events.line.0")).contains(" times"));
}

#[test]
fn services_leads_to_the_lines_of_one_service() {
    let args = vec!["doma:events/service/bluetooth".to_owned()];
    let mut app = Harness::with(APP, 1.0, Value::Null, args, |start, cx| {
        Viewer::with(Journal::Pretended, start, cx)
    });
    app.wait();
    assert_eq!(
        app.node("events.only-service").name,
        "Only the lines of the service bluetooth."
    );
    let list = words(&app.node("events.list"));
    assert!(
        list.contains("bluetoothd") && !list.contains("kernel"),
        "{list}"
    );
    picture(&mut app, "of-a-service");
    // Another one, while the window is open.
    app.call(&["doma:events/service/NetworkManager"]);
    app.wait();
    let list = words(&app.node("events.list"));
    assert!(
        list.contains("NetworkManager") && !list.contains("bluetoothd"),
        "{list}"
    );
    app.click("events.show-all");
    app.wait();
    assert!(!app.has("events.only-service"));
}

#[test]
fn what_was_refused_has_a_list_of_its_own() {
    let mut app = open();
    app.click("events.log.protected-files");
    app.wait();
    assert_eq!(status(&app), "5 events");
    let first = app.node("events.line.0");
    assert_eq!(first.name, "build-script-build ~/.ssh/id_ed25519");
    assert_eq!(first.value.as_deref(), Some("Refused 12 times"));
    assert!(words(&first).contains("A build script of the project shop"));
    let allowed = app.node("events.allowed").name;
    // The clock of this window isn't that of the made-up lines.
    let ends = "everything that Claude Code in shop starts may open your SSH keys.";
    assert!(
        allowed.starts_with("Until ") && allowed.ends_with(ends),
        "{allowed}"
    );
    picture(&mut app, "protected-files");
    app.double_click("events.line.3");
    let facts = words(&app.node("events.facts"));
    assert!(
        facts.contains("runs with code from ~/miniconda3/lib"),
        "{facts}"
    );
    picture(&mut app, "protected-files-properties");
    app.press("Escape");
    // Many of these bring no balloon, so they can be allowed from here, as long as the guard knows them.
    assert!(!app.has("events.allow"));
    app.double_click("events.line.1");
    assert!(words(&app.node("events.facts")).contains("cat"));
    picture(&mut app, "protected-files-allow");
    app.click("events.allow");
    app.wait();
    app.press("Escape");
    app.click("events.log.as-root");
    app.wait();
    assert_eq!(status(&app), "9 events");
    // The balloon leads here.
    app.call(&["doma:events/protected-files"]);
    app.wait();
    assert_eq!(status(&app), "5 events");
}

#[test]
fn what_has_become_root_has_a_list_of_its_own() {
    let mut app = open();
    app.click("events.log.as-root");
    app.wait();
    assert_eq!(status(&app), "9 events");
    let first = app.node("events.line.0");
    assert_eq!(first.name, "systemctl restart tailscaled");
    assert_eq!(first.value.as_deref(), Some("Allowed once"));
    assert!(words(&first).contains("Claude Code in doma-os"));
    assert!(words(&first).contains("14:02"), "today needs no day");
    let typed = app.node("events.line.3");
    assert!(words(&typed).contains("You") && typed.value.as_deref() == Some("Typed"));
    picture(&mut app, "as-root");

    // The other way round, and back.
    app.click("events.list.column.time");
    assert_eq!(app.node("events.line.0").name, "fwupdmgr update");
    app.click("events.list.column.time");

    app.double_click("events.line.1");
    let facts = words(&app.node("events.facts"));
    assert!(
        facts.contains("Codex in shop") && facts.contains("codex › bash › sudo"),
        "{facts}"
    );
    assert!(app.node("events.above").disabled || !app.node("events.below").disabled);
    app.click("events.below");
    assert!(words(&app.node("events.facts")).contains("Claude Code"));
    picture(&mut app, "as-root-properties");
    app.press("Escape");

    app.click("events.filter");
    search(&mut app, "codex");
    app.press("Return");
    assert_eq!(status(&app), "4 events");
    app.click("events.log.system");
    app.wait();
    assert!(
        status(&app).starts_with("500 events"),
        "the filter was for the other list"
    );
    // Nobody finds only this list the next time, because the profile remembers a log.
    assert_eq!(app.preferences()["log"], "system");
}
