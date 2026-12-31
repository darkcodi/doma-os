//! A real update while windows are open: from the last release of Doma, with the programs that people have, to this one, and
//! back to it in History. Everything else swaps Doma for a copy of itself (`replace.rs`), so only here do two versions meet.
//!
//! The owner does it as at home. Doma Update of the release finds the next version, builds it and switches to it, and the
//! profile service of the release has the desktop replaced. Meanwhile there is work in six windows that nobody has saved.
//!
//! Only GitHub is made up, see `nix/tests/real-update.nix`.

use doma_machines::*;

/// The windows with work in them, by app. The last two aren't Doma's: one speaks Wayland, and the older one X11.
const APPS: [&str; 6] = ["explorer", "notepad", "terminal", "paint", "foot", "XTerm"];

/// What each terminal writes to while its program runs. The names are those of the windows.
const WRITTEN: [(&str, &str); 3] = [("terminal", "own"), ("foot", "typed"), ("XTerm", "older")];

const FOLDER: &str = "~/Pictures/Trip";

/// Without an answer while the session manager is on its way to the next program.
fn of_session(what: &str) -> Option<String> {
    let command = format!(
        "runuser -u amber -- env XDG_RUNTIME_DIR=/run/user/1000 \
         busctl --user get-property os.doma.Session /os/doma/Session os.doma.Session1 {what}"
    );
    let (result, answer) = machine().execute(&command);
    (result == 0).then(|| answer.trim().to_owned())
}

/// The folder with Doma's programs in the running system.
fn build() -> String {
    let program = machine().succeed("readlink -f /run/current-system/sw/bin/doma-compositor");
    let folder = program.trim().strip_suffix("/bin/doma-compositor");
    folder
        .unwrap_or_else(|| panic!("the compositor is {program}"))
        .into()
}

/// Doma's programs that run and aren't from this build, by name.
fn from_elsewhere(build: &str) -> Vec<String> {
    let list = machine().succeed(format!(
        "own=$(readlink -f {build}/bin/*); for one in /proc/[0-9]*; do \
           program=$(readlink $one/exe) || continue; \
           case $program in */doma-inside) ;; /nix/store/*-doma-*) \
             grep -qFx \"$program\" <<< \"$own\" || basename \"$program\";; \
           esac; \
         done | sort"
    ));
    list.lines().map(str::to_owned).collect()
}

/// Everything about the windows with work in them that has to stay as it is, the one in front first.
fn desk() -> Vec<Value> {
    let mut all = windows();
    all.retain(|window| APPS.contains(&text(&window["app"])));
    let keys = [
        "app",
        "title",
        "bounds",
        "active",
        "visible",
        "minimized",
        "maximized",
    ];
    let of = |window: &Value| {
        keys.iter()
            .map(|key| (*key, window[*key].clone()))
            .collect()
    };
    all.iter().map(of).collect()
}

/// The terminals, and what runs in them.
fn processes() -> String {
    // NixOS starts XTerm under another name.
    let list = machine().succeed("pgrep -xl 'foot|[.]?xterm.*|doma-terminal|cat'");
    assert_eq!(list.lines().count(), 6, "{list}");
    list
}

/// Messages about errors since the computer has started, without what is different each time.
fn errors() -> BTreeSet<String> {
    let lines = machine().succeed("journalctl -b -p err --no-pager -o json");
    let number = Regex::new("/nix/store/[a-z0-9]+-|[0-9]+").expect("a mistake");
    let read = |line: &str| {
        let line = json(line);
        let of = |key: &str| line[key].as_str().unwrap_or_default().to_owned();
        let message = of("MESSAGE");
        format!(
            "{}: {}",
            of("SYSLOG_IDENTIFIER"),
            number.replace_all(&message, "0")
        )
    };
    // NixOS gives the bus every service twice, and each new one brings such a line. It means nothing.
    let counts = |line: &String| !line.contains("Ignoring duplicate name");
    lines.lines().map(read).filter(counts).collect()
}

/// A line with the pencil, from here to the upper left.
fn draw(at: (f64, f64)) {
    drag(at, (at.0 - 40.0, at.1 - 40.0));
}

/// How much of that line shows.
fn drawn(at: (f64, f64)) -> usize {
    bring(&["paint"]);
    // The arrow isn't a part of the picture.
    point((DISPLAY.0 / 2.0, 1.0));
    screen_settles();
    let around = machine()
        .pixels()
        .part(at.0 as usize - 50, at.1 as usize - 50, 60, 60);
    around.pixels().filter(|color| *color == [0, 0, 0]).count()
}

/// Half a line in each terminal, which its program doesn't know of yet.
fn begin_lines(round: &str) {
    for (app, _) in WRITTEN {
        bring(&[app]);
        machine().send_chars(format!("{round}, begun in {app}"));
        // Otherwise the last letters would go to the next window.
        screen_settles();
    }
}

fn end_lines(round: &str) {
    for (app, file) in WRITTEN {
        bring(&[app]);
        machine().send_chars(" and ended\n");
        let line = quote(&format!("{round}, begun in {app} and ended"));
        machine()
            .wait_until_succeeds_within(format!("grep -Fx {line} /home/amber/{file}"), PATIENCE);
    }
}

/// What was there before a replacement.
struct Before {
    build: String,
    desk: Vec<Value>,
    processes: String,
    errors: BTreeSet<String>,
}

impl Before {
    fn now() -> Before {
        Before {
            build: build(),
            desk: desk(),
            processes: processes(),
            errors: errors(),
        }
    }

    /// Waits until the desktop is another one, and compares. Returns the new build. `in_order`: also in which order the windows
    /// were used.
    fn is_the_same_in_another_build(&self, in_order: bool) -> String {
        let sorted = |mut desk: Vec<Value>| {
            if !in_order {
                desk.sort_by_key(|window| text(&window["app"]).to_owned());
            }
            desk
        };
        let before = sorted(self.desk.clone());
        wait_until(4 * BUILD, "the system is still the same", || {
            build() != self.build
        });
        let new = build();
        let wanted = Some(format!("s \"{new}\""));
        wait_until(PATIENCE, "the desktop is still the same", || {
            of_session("Build") == wanted
        });
        desktop_is_up("amber");
        // Doma's own apps come back one after the other.
        let begin = Instant::now();
        while sorted(desk()) != before && begin.elapsed() < PATIENCE {
            std::thread::sleep(Duration::from_millis(500));
        }
        assert_eq!(sorted(desk()), before);
        assert_eq!(processes(), self.processes);
        new
    }

    /// Only what holds an app that was open stays from the build before.
    fn is_over(&self, new: &str, stay: &[&str]) {
        wait_until(PATIENCE, "programs of the version before still run", || {
            from_elsewhere(new) == stay
        });
        assert_eq!(of_session("Locked").as_deref(), Some("b false"));
        let all = apps(&windows());
        let asks = |app: &String| ["lock", "confirm"].contains(&app.as_str());
        assert!(!all.iter().any(asks), "something asks: {all:?}");
        let new: Vec<String> = errors().difference(&self.errors).cloned().collect();
        assert_eq!(new, [""; 0], "errors that weren't there before");
    }
}

pub fn test() {
    let (old, new) = (fact("old"), fact("new"));
    // This release was finished before anybody had tried a real update. It forgets three things when its desktop is replaced:
    // what is in Paint and in no file, where the cursor is in Notepad, and in which order windows were used. Every later one
    // has to know them, so all lines with `forgets` can go as soon as `nix/released.nix` names one.
    let forgets = old == "0.2.1";
    machine().start_and_let_it_restart();
    started_after(1);
    // This start has to be a good one before its entry is written again, or systemd wouldn't find that any more.
    marked_good(1);
    // As the installer does it. A disk that was made without a firmware has only what every firmware starts.
    machine()
        .succeed("NIXOS_INSTALL_BOOTLOADER=1 /run/current-system/bin/switch-to-configuration boot");
    let menu = || {
        machine().succeed(
            "efibootmgr | grep -c '^Boot....\\* Doma'; sha256sum < /boot/EFI/doma/menu.efi",
        )
    };
    let menu_of_the_release = menu();
    let first = fact("first");

    subtest("The last release, with one version in History");
    start_fresh();
    open_page("Appearance");
    click("settings", id("settings.wallpaper.harbor"));
    shows(
        "settings",
        id("settings.wallpaper.harbor").is("checked", true),
    );
    commit("Before the update");
    close_page();
    assert_eq!(running(), first);
    assert_eq!(from_elsewhere(&build()), [""; 0]);

    subtest("Six windows with work in them");
    amber("mkdir -p Pictures/Trip && touch Pictures/Trip/map.txt");
    write_into("explorer", id("explorer.address"), FOLDER);
    machine().send_chars("\n");
    shows("explorer", named("map.txt"));
    open_app("notepad");
    shows("notepad", id("notepad.text").is("focused", true));
    machine().send_chars("bread");
    shows("notepad", id("notepad.text").is("value", "bread"));
    open_app("terminal");
    shows("terminal", id("terminal.screen").is("focused", true));
    machine().send_chars("cat > own\n");
    click("terminal", id("window.terminal.maximize"));
    open_app("foot");
    allow_everything();
    wait_for_window("foot");
    // Bash calls every terminal the same.
    machine().send_chars("printf '\\033]2;Notes\\007'; cat > typed\n");
    screen_settles();
    in_session(
        "sh -c 'busctl --user call os.doma.Session /os/doma/Session os.doma.Session1 Open sass xterm 0 \"\"'",
    );
    allow_everything();
    wait_for_window("XTerm");
    machine().send_chars("printf '\\033]2;Older\\007'; cat > older\n");
    machine().wait_until_succeeds_within("[ $(pgrep -xc cat) = 3 ]", PATIENCE);
    open_app("paint");
    let middle = place("paint", id("paint.canvas"));
    draw((middle.0 - 80.0, middle.1 - 80.0));
    // At the edge, the window gets the right half of the display. The picture in it comes along.
    let bounds = || {
        let window = wait_for_window("paint");
        ["x", "y", "width"].map(|side| window["bounds"][side].as_f64().expect("no number"))
    };
    let was = bounds();
    let title = place("paint", id("window.paint.title"));
    drag(title, (DISPLAY.0 - 1.0, title.1));
    screen_settles();
    let is = bounds();
    let in_half = is[0] >= DISPLAY.0 / 2.0 && is[0] + is[2] <= DISPLAY.0;
    assert!(in_half, "Paint has no half of the display: {is:?}");
    let line = (
        middle.0 - 80.0 + is[0] - was[0],
        middle.1 - 80.0 + is[1] - was[1],
    );
    begin_lines("There");
    let ink = drawn(line);
    assert!(ink > 20, "only {ink} pixels of the line show");
    bring(&["explorer"]);
    click("explorer", id("window.explorer.minimize"));
    photo("01-work");

    subtest("Doma Update of the release finds this version, and Install brings it");
    open_app("updates");
    shows(
        "updates",
        id("updates.title")
            .is("name", "1 update is ready")
            .patience(PATIENCE),
    );
    click("updates", id("updates.details"));
    shows(
        "updates",
        id("updates.item.doma").is("value", format!("{old} → {new}")),
    );
    photo("02-found");
    click("updates", id("updates.install"));
    shows("updates", id("updates.stop").is("disabled", false));
    // Its owner goes on with something else.
    bring(&["notepad"]);
    machine().send_chars(", milk");
    shows("notepad", id("notepad.text").is("value", "bread, milk"));
    let before = Before::now();
    photo("03-before");

    subtest("All windows are where they were, and typing goes on");
    let updated = before.is_the_same_in_another_build(!forgets);
    photo("04-after");
    machine().send_chars(" and eggs");
    shows(
        "notepad",
        id("notepad.text").is("value", "bread, milk and eggs"),
    );
    before.is_over(&updated, &["doma-app-proxy", "doma-terminal"]);
    if forgets {
        assert_eq!(drawn(line), 0, "the release keeps it after all");
        draw(line);
    }
    assert_eq!(drawn(line), ink);
    end_lines("There");
    bring(&["updates"]);
    shows(
        "updates",
        id("updates.title").is("name", "The updates are installed"),
    );
    click("updates", id("updates.close"));
    // The start screen shows with the next start. It has another 9 than in 0.2.1, and knows one step more than in 0.2.6. Nothing else waits
    // for that.
    let waits: &[&str] = if forgets || old == "0.2.6" {
        &["The start screen"]
    } else {
        &[]
    };
    assert_eq!(pending(), waits);
    bring(&["explorer"]);
    shows("explorer", named("map.txt"));
    photo("05-explorer");
    click("explorer", id("window.explorer.minimize"));
    commit("Doma, the next version");

    subtest("Back to the release in History, with the same windows");
    begin_lines("Back");
    assert_eq!(drawn(line), ink);
    open_app("history");
    shows(
        "history",
        id("history.version.0").is("name", "Doma, the next version"),
    );
    // What Foot and XTerm may do has got commits of its own since then.
    click("history", named("Before the update"));
    click("history", id("history.go"));
    bring(&["notepad"]);
    machine().send_chars(", tea");
    shows(
        "notepad",
        id("notepad.text").is("value", "bread, milk and eggs, tea"),
    );
    let before = Before::now();
    let back = before.is_the_same_in_another_build(!forgets);
    photo("06-back");
    if forgets {
        press("ctrl-end");
    }
    machine().send_chars(" and salt");
    shows(
        "notepad",
        id("notepad.text").is("value", "bread, milk and eggs, tea and salt"),
    );
    // Terminal is from this build again, and so is the first of the app proxies.
    before.is_over(&back, &[]);
    assert_eq!(drawn(line), if forgets { 0 } else { ink });
    end_lines("Back");
    bring(&["history"]);
    shows(
        "history",
        id("history.visiting").is("value", "Before the update"),
    );
    bring(&["explorer"]);
    shows("explorer", named("map.txt"));
    click("explorer", id("window.explorer.minimize"));

    subtest("Return leads to this version again, and nothing was lost on the way");
    begin_lines("Again");
    bring(&["history"]);
    click("history", id("history.return"));
    bring(&["notepad"]);
    let before = Before::now();
    let again = before.is_the_same_in_another_build(!forgets);
    assert_eq!(again, updated);
    machine().send_chars(", rice");
    shows(
        "notepad",
        id("notepad.text").is("value", "bread, milk and eggs, tea and salt, rice"),
    );
    before.is_over(&again, &["doma-app-proxy", "doma-terminal"]);
    // Also what a release that forgets it couldn't show.
    assert_eq!(drawn(line), ink);
    end_lines("Again");
    bring(&["history"]);
    shows("history", id("history.visiting").is("gone", true));
    photo("07-again");

    subtest("After a restart, this version starts with its apps");
    let system = running();
    // Paint and Notepad have work that nobody has saved, and would hold it up.
    machine().send_command("sync; systemctl --no-block reboot -i");
    machine().reconnect();
    started();
    sign_in();
    assert_eq!(running(), system);
    // The menu before the start is the one of this version, and has a line for it.
    machine().log(&format!("the menus: {menu_of_the_release:?}, {:?}", menu()));
    assert_eq!(began_with(), "Doma");
    machine().succeed(
        "cmp /boot/EFI/doma/menu.efi \
         $(find $(nix-store -qR /run/current-system | grep doma-boot-menu) -name doma-boot-menu.efi)",
    );
    machine().wait_until_succeeds_within(
        "grep -E '^commit .* Doma, the next version$' /boot/EFI/doma/menu.conf",
        PATIENCE,
    );
    assert_eq!(from_elsewhere(&build()), [""; 0]);
    has_apps(&["foot", "xterm"], APP);
    open_app("foot");
    wait_for_window("foot");
    photo("08-restarted");
    let failed = machine().succeed("systemctl list-units --failed --no-legend --plain");
    assert_eq!(failed.trim(), "");
}
