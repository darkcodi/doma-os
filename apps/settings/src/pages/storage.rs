//! Storage: what is on the disk, what is gone after the next restart, and how long things stay.

use crate::desk::Desk;
use crate::disk::{self, Counted, Item, Space};
use crate::folders::Folders;
use crate::page::{Cx, Latest, Page};
use crate::service::Fault;
use crate::view;
use crate::words;
use doma_bus::types::Cleared;
use doma_profile::{Change, Computers, Restart};
use doma_toolkit::{Event, View, ViewCx};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// How long something stays, as the menus offer it.
const DAYS: &[u32] = &[1, 7, 14, 30, 90];

/// The two things that stay for a while.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stays {
    /// Earlier versions of the system.
    Versions,
    /// Temporary files of earlier boots.
    Cleared,
}

impl Stays {
    fn key(self) -> &'static str {
        match self {
            Stays::Versions => "storage.versions-days",
            Stays::Cleared => "storage.cleared-days",
        }
    }
}

/// What the pie shows, in bytes. `None` until it is known.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Parts {
    pub kept: Option<u64>,
    pub temporary: Option<u64>,
    pub cleared: Option<u64>,
    /// Apps, versions and everything else.
    pub apps: Option<u64>,
}

#[derive(Debug)]
pub enum Msg {
    Space(Option<Space>),
    Counted(u64, Counted),
    /// The thread that counted has ended.
    Ended,
    Cleared(u64, Result<Vec<Cleared>, Fault>),
}

pub struct Storage {
    folders: Folders,
    space: Option<Space>,
    /// The last count stays until there is a new one.
    counted: Option<Counted>,
    /// A count goes on.
    counting: bool,
    cleared: Option<u64>,
    /// What was counted with.
    rules: Option<Restart>,
    counts: Latest,
    clears: Latest,
    /// The name of something that is gone after the next restart.
    selected: Option<String>,
    go_on: Arc<AtomicBool>,
}

impl Storage {
    pub fn new(folders: Folders) -> Storage {
        Storage {
            folders,
            space: None,
            counted: None,
            counting: false,
            cleared: None,
            rules: None,
            counts: Latest::default(),
            clears: Latest::default(),
            selected: None,
            go_on: Arc::default(),
        }
    }

    fn stop(&mut self) {
        self.go_on.store(false, Ordering::Relaxed);
        self.counts.forget();
        self.counting = false;
    }

    fn count(&mut self, rules: Restart, cx: &mut Cx<Msg>) {
        self.stop();
        let asked = self.counts.next();
        self.counting = true;
        self.go_on = Arc::new(AtomicBool::new(true));
        self.rules = Some(rules.clone());
        let (home, go_on, sender) = (self.folders.home.clone(), self.go_on.clone(), cx.sender());
        cx.block(move || {
            let tell =
                crate::page::Sender::new(move |counted| sender.send(Msg::Counted(asked, counted)));
            disk::count(&home, &rules, &tell, &go_on);
            Msg::Ended
        });
    }

    pub fn space(&self) -> Option<Space> {
        self.space
    }

    pub fn parts(&self) -> Parts {
        let counted = self.counted.as_ref();
        let mut parts = Parts {
            kept: counted.map(|c| c.kept),
            temporary: counted.map(|c| c.temporary),
            cleared: self.cleared,
            apps: None,
        };
        // What is left is everything that Doma and Nix put on the disk. Only right once all else has been counted.
        if let (Some(space), Some(counted)) = (self.space, counted.filter(|c| c.done)) {
            let files = counted.kept + counted.temporary + self.cleared.unwrap_or(0);
            let used = space.total.saturating_sub(space.free);
            parts.apps = Some(used.saturating_sub(files));
        }
        parts
    }

    /// `1.9 TB, 1.2 TB free`
    pub fn space_words(&self) -> String {
        match self.space {
            Some(Space { total, free }) => {
                format!("{}, {} free", words::size(total), words::size(free))
            }
            None => String::new(),
        }
    }

    /// What is gone after the next restart. `None` while nobody has looked yet.
    pub fn temporary(&self) -> Option<&[Item]> {
        self.counted.as_ref().map(|c| c.items.as_slice())
    }

    /// Whether the sizes still grow.
    pub fn is_counting(&self) -> bool {
        self.counting
    }

    pub fn days(&self, what: Stays, desk: &Desk) -> Option<u32> {
        let storage = &desk.setup()?.storage;
        Some(match what {
            Stays::Versions => storage.versions_days,
            Stays::Cleared => storage.cleared_days,
        })
    }

    /// What the menu offers: the usual ones, and the present one if it is something else.
    pub fn choices(&self, what: Stays, desk: &Desk) -> Vec<u32> {
        let mut days = DAYS.to_vec();
        if let Some(now) = self.days(what, desk)
            && !days.contains(&now)
        {
            days.push(now);
            days.sort_unstable();
        }
        days
    }

    pub fn set_days(&mut self, what: Stays, days: u32, desk: &Desk, cx: &mut Cx<Msg>) {
        if self.days(what, desk).is_some_and(|now| now != days) {
            cx.apply(vec![Change::Set {
                key: what.key().into(),
                value: days.into(),
                computers: Computers::All,
            }]);
        }
    }

    pub fn selected(&self) -> Option<&str> {
        self.selected.as_deref()
    }

    pub fn select(&mut self, at: usize) {
        self.selected = self
            .temporary()
            .and_then(|items| Some(items.get(at)?.name.clone()));
    }

    /// What the two buttons below the list are about.
    pub fn chosen(&self) -> Option<&Item> {
        let name = self.selected()?;
        self.temporary()?.iter().find(|item| item.name == name)
    }

    /// **Keep after restart**
    pub fn keep(&mut self, cx: &mut Cx<Msg>) {
        if let Some(item) = self.chosen() {
            let path = format!("~/{}", item.name);
            let computers = Computers::All;
            cx.apply(vec![if item.folder {
                Change::Keep {
                    folder: path,
                    computers,
                }
            } else {
                Change::KeepFile {
                    path,
                    keep: true,
                    computers,
                }
            }]);
        }
    }

    /// **Don't warn again**
    pub fn let_go(&mut self, cx: &mut Cx<Msg>) {
        if let Some(item) = self.chosen() {
            cx.apply(vec![Change::LetGo {
                path: format!("~/{}", item.name),
                computers: Computers::All,
            }]);
        }
    }

    /// Shows one of the temporary items where it is, in Explorer.
    pub fn show_item(&mut self, at: usize, cx: &mut Cx<Msg>) {
        if let Some(item) = self.temporary().and_then(|items| items.get(at)) {
            cx.open(
                "explorer",
                vec![format!("doma:explorer/show/~/{}", item.name)],
            );
        }
    }

    /// **Show them…**
    pub fn show_cleared(&mut self, cx: &mut Cx<Msg>) {
        cx.open("explorer", vec!["doma:explorer/cleared-away".into()]);
    }
}

impl Page for Storage {
    type Msg = Msg;

    fn key(&self) -> &'static str {
        "storage"
    }

    fn show(&mut self, desk: &Desk, cx: &mut Cx<Msg>) {
        let home = self.folders.home.clone();
        cx.block(move || Msg::Space(disk::space(&home)));
        let (asked, answer) = (self.clears.next(), desk.service().cleared());
        cx.ask(async move { Msg::Cleared(asked, answer.await) });
        self.rules = None;
        self.desk_changed(desk, cx);
    }

    fn hide(&mut self) {
        self.stop();
    }

    fn desk_changed(&mut self, desk: &Desk, cx: &mut Cx<Msg>) {
        // Files can only be told apart with the rules, and they are counted again when a folder is kept.
        if let Some(rules) = desk.setup().map(Restart::of)
            && self.rules.as_ref() != Some(&rules)
        {
            self.count(rules, cx);
        }
    }

    fn message(&mut self, message: Msg, _: &Desk, _: &mut Cx<Msg>) {
        match message {
            Msg::Space(space) => self.space = space.or(self.space),
            Msg::Counted(asked, counted) if self.counts.is(asked) => {
                self.counting = !counted.done;
                // Halfway there, the numbers of last time are better than half of the new ones.
                if counted.done || self.counted.as_ref().is_none_or(|last| !last.done) {
                    self.counted = Some(counted);
                }
            }
            Msg::Counted(..) | Msg::Ended => {}
            Msg::Cleared(asked, answer) if self.clears.is(asked) => {
                // Without the folder helper there is nothing that was cleared away either.
                let cleared = answer.unwrap_or_default();
                self.cleared = Some(cleared.iter().map(|c| c.size).sum());
            }
            Msg::Cleared(..) => {}
        }
    }

    fn go_to(&mut self, place: &str, _: &Desk, _: &mut Cx<Msg>) -> Option<String> {
        ["versions", "cleared", "show-cleared"]
            .contains(&place)
            .then(|| format!("settings.storage.{place}"))
    }

    fn tabs(&self, _: &Desk) -> &'static [&'static str] {
        &["Disk", "How long things stay"]
    }

    fn tab_of(&self, place: &str, _: &Desk) -> usize {
        usize::from(matches!(place, "versions" | "cleared" | "show-cleared"))
    }

    fn view_of(&self, tab: usize, desk: &Desk, cx: &ViewCx) -> View {
        view::storage::view(self, tab, desk, cx)
    }

    fn row_of(&self, list: &str, name: &str, _: &Desk) -> Option<usize> {
        view::storage::row_of(self, list, name)
    }

    fn event(&mut self, event: &Event, desk: &Desk, cx: &mut Cx<Msg>) {
        view::storage::event(self, event, desk, cx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::News;
    use crate::testing::{Bench, Fake};
    use std::fs;
    use tempfile::TempDir;

    fn bench(fake: Fake) -> (Bench, TempDir) {
        let home = tempfile::tempdir().unwrap();
        for folder in ["Documents", "Scratch", "Builds"] {
            fs::create_dir(home.path().join(folder)).unwrap();
            fs::write(home.path().join(folder).join("file"), vec![1; 200_000]).unwrap();
        }
        fs::write(home.path().join("shopping.txt"), "milk").unwrap();
        let folders = Folders {
            home: home.path().into(),
            profile: fake.world().profile.root().into(),
        };
        let bench = Bench::new(fake, vec![Box::new(Storage::new(folders))]);
        (bench, home)
    }

    fn page(bench: &Bench) -> &Storage {
        bench.page::<Storage>()
    }

    fn cleared(size: u64) -> Cleared {
        Cleared {
            id: "1".into(),
            path: "~/old".into(),
            folder: false,
            size,
            cleared: "2026-12-23T08:00:00+01:00".into(),
            until: "2026-12-30T08:00:00+01:00".into(),
        }
    }

    #[test]
    fn counts_what_is_there() {
        let fake = Fake::new();
        fake.world().cleared = vec![cleared(73_000), cleared(1_000)];
        let (mut bench, _home) = bench(fake);
        assert!(page(&bench).temporary().is_none());
        assert_eq!(page(&bench).space_words(), "");
        bench.settle();
        let names: Vec<_> = page(&bench)
            .temporary()
            .unwrap()
            .iter()
            .map(|i| i.name.as_str())
            .collect();
        assert_eq!(names, ["Builds", "Scratch", "shopping.txt"]);
        let parts = page(&bench).parts();
        assert!(parts.kept.unwrap() >= 200_000 && parts.temporary.unwrap() >= 400_000);
        assert_eq!(parts.cleared, Some(74_000));
        assert!(parts.apps.is_some());
        assert!(page(&bench).space_words().ends_with(" free"));
        assert!(!page(&bench).is_counting());
    }

    #[test]
    fn keeping_a_folder_counts_again() {
        let (mut bench, _home) = bench(Fake::new());
        bench.settle();
        bench.on::<Storage>(|_, _, cx| {
            cx.apply(vec![Change::Keep {
                folder: "~/Scratch".into(),
                computers: Computers::All,
            }])
        });
        bench.settle();
        let items = page(&bench).temporary().unwrap();
        assert!(items.iter().all(|i| i.name != "Scratch"), "{items:?}");
    }

    #[test]
    fn the_buttons_keep_one_or_stop_the_warnings() {
        let (mut bench, _home) = bench(Fake::new());
        bench.settle();
        let left = |bench: &Bench| -> Vec<String> {
            let items = page(bench).temporary().unwrap();
            items.iter().map(|item| item.name.clone()).collect()
        };
        bench.on::<Storage>(|page, _, cx| {
            page.keep(cx);
            page.select(0);
            page.keep(cx);
        });
        bench.settle();
        assert_eq!(left(&bench), ["Scratch", "shopping.txt"]);
        // A loose file stays in place.
        bench.on::<Storage>(|page, _, cx| {
            page.select(1);
            page.keep(cx);
        });
        bench.settle();
        assert_eq!(left(&bench), ["Scratch"]);
        bench.on::<Storage>(|page, _, cx| {
            page.select(0);
            page.let_go(cx);
        });
        bench.settle();
        assert!(left(&bench).is_empty());
    }

    #[test]
    fn a_page_out_of_sight_doesnt_count() {
        let (mut bench, _home) = bench(Fake::new());
        bench.act(|frame, _| frame.end());
        bench.settle();
        assert!(page(&bench).temporary().is_none());
        assert!(!page(&bench).is_counting());
    }

    #[test]
    fn without_the_folder_helper_nothing_was_cleared() {
        let fake = Fake::new();
        fake.fail("cleared", Fault::gone());
        let (mut bench, _home) = bench(fake);
        bench.settle();
        assert_eq!(page(&bench).parts().cleared, Some(0));
        assert!(bench.frame.desk().trouble().is_none());
    }

    #[test]
    fn sets_how_long_things_stay() {
        let (mut bench, _home) = bench(Fake::new());
        bench.settle();
        let days = |bench: &Bench, what| page(bench).days(what, bench.frame.desk()).unwrap();
        assert_eq!(days(&bench, Stays::Versions), 7);
        bench.on::<Storage>(|p, desk, cx| p.set_days(Stays::Versions, 30, desk, cx));
        bench.on::<Storage>(|p, desk, cx| p.set_days(Stays::Cleared, 1, desk, cx));
        assert_eq!(
            (days(&bench, Stays::Versions), days(&bench, Stays::Cleared)),
            (30, 1)
        );
        bench.settle();
        let file = bench.fake.file("doma.toml");
        assert!(
            file.contains("versions-days = 30") && file.contains("cleared-days = 1"),
            "{file}"
        );
        // It takes effect without a build, and the same number again is no change.
        bench.on::<Storage>(|p, desk, cx| p.set_days(Stays::Cleared, 1, desk, cx));
        assert_eq!(bench.fake.sent("apply").len(), 2);
        assert!(bench.fake.sent("build").is_empty());
    }

    #[test]
    fn a_number_written_by_hand_is_in_the_menu() {
        let (mut bench, _home) = bench(Fake::new());
        bench.settle();
        bench.on::<Storage>(|p, desk, cx| p.set_days(Stays::Cleared, 21, desk, cx));
        bench.fake.tell(News::Changed);
        bench.settle();
        let desk = bench.frame.desk();
        assert_eq!(
            page(&bench).choices(Stays::Cleared, desk),
            [1, 7, 14, 21, 30, 90]
        );
        assert_eq!(
            page(&bench).choices(Stays::Versions, desk),
            [1, 7, 14, 30, 90]
        );
    }

    #[test]
    fn opens_files_at_the_right_place() {
        let (mut bench, _home) = bench(Fake::new());
        bench.settle();
        bench.on::<Storage>(|page, _, cx| page.show_cleared(cx));
        bench.on::<Storage>(|page, _, cx| {
            let mut items = page.temporary().unwrap().iter();
            let at = items.position(|item| item.name == "shopping.txt");
            page.show_item(at.unwrap(), cx);
        });
        assert_eq!(
            bench.fake.sent("open"),
            [
                "explorer doma:explorer/cleared-away",
                "explorer doma:explorer/show/~/shopping.txt"
            ]
        );
        // If Explorer doesn't start, the page says so.
        bench.settle();
        bench.fake.refuse("open", "Explorer didn't start.");
        bench.on::<Storage>(|page, _, cx| page.show_cleared(cx));
        bench.settle();
        assert_eq!(
            bench.frame.desk().trouble().unwrap().text,
            "Explorer didn't start."
        );
    }
}
