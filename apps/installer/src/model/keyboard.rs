//! Which keyboard layouts the computer gets, and what is typed with here.
//!
//! Both are always the same, or a password that is typed here couldn't be typed again. So as soon as another desktop or another
//! layout is chosen, the live desktop goes along.

use super::*;
use doma_layouts::{Keys, Layout};

/// What there is before anything has been read.
const FIRST: &str = "us";

impl Model {
    /// The layouts of the desktop that was chosen, and of the computer in it.
    fn offered_layouts(&self) -> Option<&str> {
        let offer = self.offer()?;
        let known = self.known.as_deref().and_then(|name| self.computer(name));
        let layouts = known.map_or(&offer.layouts, |computer| &computer.layouts);
        (!layouts.is_empty()).then_some(layouts)
    }

    /// Those that the live desktop has started with. It is the one on the drive.
    pub fn live_layouts(&self) -> &str {
        let drive = self.drive.ready();
        let layouts = drive.map(|drive| drive.offer.layouts.as_str());
        layouts.filter(|text| !text.is_empty()).unwrap_or(FIRST)
    }

    /// All layouts that the computer gets, as a profile writes them.
    pub fn layouts(&self) -> String {
        self.layouts_with(self.layout.as_ref())
    }

    fn layouts_with(&self, chosen: Option<&Layout>) -> String {
        let offered = self.offered_layouts().unwrap_or(self.live_layouts());
        match chosen {
            None => offered.to_owned(),
            Some(chosen) => {
                let own = self.offer().is_some_and(|offer| offer.own);
                Layout::write_all(&with_first(Layout::read_all(offered), own, chosen))
            }
        }
    }

    /// The layout that is chosen in the list.
    pub fn layout(&self) -> Layout {
        self.layout.clone().unwrap_or_else(|| self.first_layout())
    }

    /// The one for the passphrase.
    pub fn first_layout(&self) -> Layout {
        first(&self.layouts())
    }

    /// The one for the passphrase if this one is chosen. It is another one if that has no Latin letters.
    pub fn first_layout_with(&self, chosen: &Layout) -> Layout {
        match *chosen == self.layout() {
            true => self.first_layout(),
            false => first(&self.layouts_with(Some(chosen))),
        }
    }

    /// Nobody has chosen one, and it is that of the owner's repository.
    pub fn layout_is_from_the_repository(&self) -> bool {
        self.layout.is_none()
            && self.source == Source::Repository
            && self.offered_layouts().is_some()
    }

    /// What the desktop doesn't have yet.
    pub(super) fn wanted_layouts(&self) -> Option<String> {
        let layouts = self.layout.is_some().then(|| self.layouts())?;
        (self.offered_layouts() != Some(&layouts)).then_some(layouts)
    }

    pub(super) fn choose_layout(&mut self, layout: Layout, out: &mut Vec<Do>) {
        self.layout = Some(layout);
        // Whoever chooses one knows about it.
        self.type_with(self.layouts(), out);
    }

    fn type_with(&mut self, layouts: String, out: &mut Vec<Do>) {
        if self.typed_with.as_ref() != Some(&layouts) {
            self.typed_with = Some(layouts.clone());
            out.push(Do::Type(layouts));
        }
    }

    /// Goes along with another desktop, and says so if the keys write something else from now on.
    pub(super) fn follow_the_keyboard(&mut self, out: &mut Vec<Do>) {
        // The drive says what it has started with.
        if self.drive.is_waiting() && self.typed_with.is_none() {
            return;
        }
        let live = self.live_layouts().to_owned();
        let before = self.typed_with.get_or_insert(live);
        let (before, now) = (first(before), self.layouts());
        self.type_with(now.clone(), out);
        if first(&now) != before && self.layout.is_none() {
            let name = doma_layouts::List::here().name(&self.first_layout());
            let (own, several) = self
                .offer()
                .map_or((false, false), |o| (o.own, o.computers.len() > 1));
            let whose = match (&self.known, self.source) {
                (Some(computer), _) if several => computer.as_str(),
                (_, Source::Repository) => "your repository",
                _ if own => "your repository",
                (_, Source::Drive) => "this desktop",
            };
            self.notice = Some(Notice {
                text: format!("The keyboard layout is {name} from now on, as in {whose}."),
                about: Some(Page::Keyboard),
            });
        }
    }

    /// The live desktop has refused another layout.
    pub(super) fn typing_failed(&mut self) {
        self.notice = Some(Notice {
            text: "The keyboard layout couldn't be changed here. The new computer gets the one you have chosen, so take care with passwords.".into(),
            about: None,
        });
    }
}

fn first(layouts: &str) -> Layout {
    let first = Layout::read_all(layouts).into_iter().next();
    first.unwrap_or_else(|| Layout::new(FIRST, ""))
}

/// The layouts with `chosen` as the first one. In a profile of the owner's `own`, it takes the place of the first, and the others
/// stay. From somebody else's desktop, only those stay that `chosen` is among.
///
/// Nobody could type a login name with a layout without Latin letters, and hardly any passphrase. One with them comes before it
/// then.
fn with_first(mut all: Vec<Layout>, own: bool, chosen: &Layout) -> Vec<Layout> {
    match all.iter().position(|layout| layout == chosen) {
        Some(at) => all[..=at].rotate_right(1),
        None if own && !all.is_empty() => all[0] = chosen.clone(),
        None => all = vec![chosen.clone()],
    }
    let has_latin = |layout: &Layout| Keys::of(layout).is_none_or(|keys| keys.has_latin());
    if !has_latin(chosen) {
        match all.iter().position(has_latin) {
            Some(at) => all[..=at].rotate_right(1),
            None => all.insert(0, Layout::new(FIRST, "")),
        }
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_chosen_one_comes_first_unless_it_has_no_latin_letters() {
        let of = |all: &str, own: bool, chosen: &str| {
            let chosen = &Layout::read_all(chosen)[0];
            Layout::write_all(&with_first(Layout::read_all(all), own, chosen))
        };
        for own in [true, false] {
            assert_eq!(of("us", own, "us"), "us");
            assert_eq!(of("us", own, "de"), "de");
            assert_eq!(of("us,de,fr", own, "fr"), "fr,us,de");
            assert_eq!(of("us,gr", own, "gr"), "us,gr");
        }
        assert_eq!(of("us,de", true, "fr(oss)"), "fr(oss),de");
        assert_eq!(of("us,de", false, "fr(oss)"), "fr(oss)");
        assert_eq!(of("us", false, "gr"), "us,gr");
        assert_eq!(of("us,de", true, "gr"), "de,gr");
        assert_eq!(of("", true, "de"), "de");
    }
}
