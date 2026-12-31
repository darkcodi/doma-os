//! Which page comes when, and what still has to happen before the next one.

use super::*;
use serde::{Deserialize, Serialize};

/// The pages before anything is written, in their order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Page {
    /// From this drive, or from the owner's repository.
    #[default]
    Desktop,
    /// Before the first password.
    Keyboard,
    Network,
    Repository,
    /// A new one or one from the profile, its name and its apps.
    Computer,
    TimeZone,
    /// Who signs in.
    Account,
    /// 1. Check that the hardware is supported.
    Hardware,
    /// 2. Verify everything, and open what is encrypted.
    Drive,
    /// 3. The disk and the plan for it.
    Disk,
    /// 4. The passphrase, and the last question.
    Confirm,
}

/// One step of the installation, and how far it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outline {
    pub key: &'static str,
    /// The number of the step in docs/INSTALLER.md. The questions before step 1 have none.
    pub number: Option<u8>,
    pub title: &'static str,
    pub mark: Mark,
    pub current: bool,
    /// Its page, if the owner can go there now.
    pub page: Option<Page>,
    /// It writes to the disk.
    pub writes: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    Ahead,
    /// Works beside whatever the owner is doing. With the percentage, if somebody knows it.
    Busy(Option<u8>),
    Done,
    Trouble,
}

impl Mark {
    /// What tests read.
    pub fn value(self) -> &'static str {
        match self {
            Mark::Ahead => "ahead",
            Mark::Busy(_) => "busy",
            Mark::Done => "done",
            Mark::Trouble => "trouble",
        }
    }
}

impl Model {
    pub fn page(&self) -> Page {
        self.page
    }

    pub fn question(&self) -> Option<&Question> {
        self.question.as_ref()
    }

    /// What is true about the disks of this computer. Stands at the bottom of every page.
    pub fn status(&self) -> String {
        match &self.erased {
            Some(disk) => words::erased(disk),
            None => words::UNTOUCHED.into(),
        }
    }

    /// A disk isn't what it was before.
    pub fn has_written(&self) -> bool {
        self.erased.is_some()
    }

    pub fn notice(&self) -> Option<Notice> {
        if self.work.is_some() || self.installed.is_some() {
            return None;
        }
        if self.notice.is_some() {
            return self.notice.clone();
        }
        let stops = self.hardware.ready().is_some_and(stops);
        (stops && self.page < Page::Hardware).then(|| Notice {
            text: "Something about this computer has to change before Doma can be installed."
                .into(),
            about: Some(Page::Hardware),
        })
    }

    /// The pages of this installation, in order.
    pub fn pages(&self) -> Vec<Page> {
        use Page::*;
        let mut pages = vec![Desktop, Keyboard];
        pages.extend(self.needs_network().then_some(Network));
        pages.extend((self.source == Source::Repository).then_some(Repository));
        pages.extend([Computer, TimeZone, Account, Hardware, Drive, Disk, Confirm]);
        pages
    }

    pub fn needs_network(&self) -> bool {
        self.source == Source::Repository
            || self.drive.ready().is_some_and(|drive| drive.missing > 0)
    }

    /// The desktop that was chosen, once it has been read.
    pub fn offer(&self) -> Option<&Offer> {
        match self.source {
            Source::Drive => self.drive.ready().map(|drive| &drive.offer),
            Source::Repository => self.offer.ready(),
        }
    }

    /// How reading the chosen version of the repository is going.
    pub fn repository_offer(&self) -> &Load<Offer> {
        &self.offer
    }

    pub(super) fn computer(&self, name: &str) -> Option<&Computer> {
        self.offer()?
            .computers
            .iter()
            .find(|computer| computer.name == name)
    }

    /// The apps of the computer that was chosen. For a new one, those that all have in common.
    pub fn offered_apps(&self) -> &[App] {
        match &self.known {
            Some(name) => self.computer(name).map_or(&[], |computer| &computer.apps),
            None => self.offer().map_or(&[], |offer| &offer.apps),
        }
    }

    /// Whether this app goes onto the computer.
    pub fn has_app(&self, name: &str) -> bool {
        self.known.is_some() || !self.without.contains(name)
    }

    pub(super) fn find_zones(&mut self, query: String) {
        if let Some(zones) = &self.zones {
            self.zone_rows = zones.find(&query);
        }
        self.zone_query = query;
    }

    pub fn zone_at(&self, row: usize) -> Option<&doma_toolkit::zones::Zone> {
        self.zones.as_ref()?.at(*self.zone_rows.get(row)?)
    }

    pub fn zone_row(&self) -> Option<usize> {
        let zones = self.zones.as_ref()?;
        let zone = zones.get(self.time_zone.as_deref()?)?;
        self.zone_rows
            .iter()
            .position(|&at| zones.at(at) == Some(zone))
    }

    pub fn saved_zone(&self) -> Option<&str> {
        let offer = self.offer()?;
        if !offer.own {
            return None;
        }
        let computer = self.known.as_deref().and_then(|name| self.computer(name));
        Some(computer.map_or(&offer.time_zone, |computer| &computer.time_zone))
    }

    pub fn computer_name(&self) -> &str {
        self.known.as_deref().unwrap_or(&self.computer_name.text)
    }

    pub fn computer_name_problem(&self) -> Option<String> {
        if self.known.is_some() {
            return None;
        }
        let name = self.computer_name();
        if name.is_empty() {
            return Some("Give this computer a name.".into());
        }
        if self.computer(name).is_some() {
            return Some(format!(
                "“{name}” is in your profile already. Choose it above, or take another name."
            ));
        }
        doma_profile::check_computer_name(name)
            .is_err()
            .then(|| "Small letters, digits and “-” are fine, such as “thinkpad”.".into())
    }

    pub fn selected(&self) -> Option<&Computer> {
        self.known.as_deref().and_then(|name| self.computer(name))
    }

    /// Somebody has typed the 24 words since the last connection.
    pub fn has_new_words(&self) -> bool {
        !self.words.is_empty() && matches!(self.keys, Load::Idle)
    }

    /// Whether the entries of Doma Keys come along, if there are some. Those that a stranger could have made only if the owner says so.
    pub fn wants_keys(&self) -> bool {
        let there = self.keys.ready().and_then(Option::as_ref);
        self.brings_them
            .unwrap_or(there.is_none_or(|there| there.is_vouched))
    }

    pub(super) fn brings_keys(&self) -> bool {
        self.source == Source::Repository
            && self.wants_keys()
            && matches!(self.keys.ready(), Some(Some(_)))
    }

    pub fn locked_secrets(&self) -> bool {
        self.selected().map_or_else(
            || {
                self.offer()
                    .is_some_and(|o| !o.independent && o.locked_secrets)
            },
            |c| c.locked_secrets,
        )
    }

    fn account(&self) -> Option<(&str, &str)> {
        let (login, full_name) = if let Some(computer) = self.selected() {
            (&computer.login, &computer.full_name)
        } else {
            let root = self.offer().filter(|o| !o.independent)?;
            (&root.login, &root.full_name)
        };
        Some((login.as_deref()?, full_name.as_deref().unwrap_or_default()))
    }

    /// The profile says who signs in, so there is nothing to choose.
    pub fn account_is_known(&self) -> bool {
        self.account().is_some()
    }

    pub fn full_name(&self) -> &str {
        self.account().map_or(&self.full_name, |(_, name)| name)
    }

    pub fn login(&self) -> &str {
        self.account().map_or(&self.login.text, |(login, _)| login)
    }

    pub fn login_problem(&self) -> Option<String> {
        if self.account_is_known() {
            None
        } else {
            words::login_problem(self.login())
        }
    }

    pub fn password_problem(&self) -> Option<&'static str> {
        if self.password.is_empty() {
            Some("Choose a password.")
        } else {
            repeated(&self.password, &self.password_again, "password")
        }
    }

    pub fn encrypted(&self) -> bool {
        !self.unencrypted
    }

    pub fn passphrase_problem(&self) -> Option<&'static str> {
        if self.unencrypted {
            None
        } else if self.passphrase.is_empty() {
            Some("Choose a passphrase for the disk.")
        } else {
            repeated(&self.passphrase, &self.passphrase_again, "passphrase")
        }
    }

    /// The owner's repository is the source, so this computer can be added to it.
    pub fn can_push(&self) -> bool {
        self.source == Source::Repository
    }

    pub fn pushes(&self) -> bool {
        !self.not_pushed
    }

    /// The message of the version that the installation adds to the owner's repository. `None` if it pushes nothing.
    pub fn pushed_version(&self) -> Option<String> {
        (self.can_push() && self.pushes()).then(|| match &self.known {
            None => format!("Add {}", self.computer_name()),
            Some(name) => format!("Install Doma on {name} again"),
        })
    }

    pub fn is_online(&self) -> bool {
        // A network of one's own can have a Git host without the rest of the internet.
        let online = self.network.as_ref().map(|network| network.online);
        matches!(online, Some(Online::Yes | Online::Local | Online::SignIn))
    }

    pub fn wifi_networks(&self) -> &[WifiNetwork] {
        &self.networks
    }

    pub fn wifi_network(&self, id: &str) -> Option<&WifiNetwork> {
        self.wifi_networks().iter().find(|network| network.id == id)
    }

    /// The network that is picked in the list.
    pub fn picked(&self) -> Option<&WifiNetwork> {
        self.wifi_network(self.picked_network.as_deref()?)
    }

    pub fn can_join(&self) -> bool {
        self.picked().is_some_and(|network| {
            network.link == Link::Off
                && !self.joining.is_waiting()
                && match network.security {
                    Security::Open => true,
                    Security::Password => network.saved || !self.network_password.is_empty(),
                    // Doma can use one that is set up already, and can't set one up.
                    Security::Login => network.saved,
                }
        })
    }

    /// The disk that was chosen, as long as it is there and can be used.
    pub fn disk(&self) -> Option<&Disk> {
        let id = self.disk.as_ref()?;
        self.disks
            .ready()?
            .iter()
            .find(|disk| disk.id == *id && disk.refused.is_none())
    }

    pub(super) fn wanted(&self) -> Option<Wanted> {
        let desktop = match self.source {
            Source::Drive => Desktop::Drive,
            Source::Repository => Desktop::Repository {
                address: self.address.trim().into(),
                version: self.version.clone()?,
            },
        };
        self.offer()?;
        let which = match &self.known {
            Some(name) => Which::Known { name: name.clone() },
            None => Which::New {
                name: self.computer_name().into(),
                without: self.without.iter().cloned().collect(),
            },
        };
        let time_zone = self.time_zone.clone()?;
        self.computer_name_problem().is_none().then(|| Wanted {
            desktop,
            which,
            keyboard: self.wanted_layouts(),
            time_zone,
        })
    }

    /// What keeps the owner on this page, as a sentence.
    pub fn obstacle_on(&self, page: Page) -> Option<String> {
        let text = match page {
            Page::Desktop => match (&self.source, &self.drive) {
                (Source::Repository, _) => return None,
                (_, Load::Ready(_)) => return None,
                (_, Load::Failed(trouble)) => trouble.message.clone(),
                _ => "Reading the drive…".into(),
            },
            Page::Keyboard => return None,
            Page::Network if self.is_online() => return None,
            Page::Network => "Connect to a network first.".into(),
            Page::Repository
                if self.versions.ready().is_some()
                    && !self.words.is_empty()
                    && self.keys.ready().is_none() =>
            {
                "Connect with your 24 words, or leave them empty.".into()
            }
            Page::Repository => match (&self.versions, &self.offer) {
                (Load::Ready(versions), _) if versions.is_empty() => {
                    "This repository has no versions yet.".into()
                }
                (Load::Ready(_), Load::Ready(_)) => return None,
                (Load::Ready(_), Load::Failed(trouble)) | (Load::Failed(trouble), _) => {
                    trouble.message.clone()
                }
                (Load::Idle, _) => "Connect to your repository first.".into(),
                _ => "Reading your repository…".into(),
            },
            Page::Computer => return self.computer_name_problem(),
            Page::TimeZone if self.time_zone.is_some() => return None,
            Page::TimeZone => "Choose a time zone.".into(),
            Page::Account => {
                return self
                    .login_problem()
                    .or(self.password_problem().map(Into::into));
            }
            Page::Hardware => match &self.hardware {
                Load::Ready(hardware) if !stops(hardware) => return None,
                Load::Ready(_) => "Doma can't be installed like this.".into(),
                Load::Failed(trouble) => trouble.message.clone(),
                _ => "Checking the hardware…".into(),
            },
            Page::Drive => match &self.verified {
                Load::Ready(()) => return self.secrets_obstacle(),
                Load::Failed(trouble) => trouble.message.clone(),
                _ => "This has to finish first. Nothing is written to a disk of this computer."
                    .into(),
            },
            Page::Disk => match (self.disk(), &self.plan) {
                (None, _) => "Choose a disk.".into(),
                (_, Load::Ready(_)) => return None,
                (_, Load::Failed(trouble)) => trouble.message.clone(),
                _ => "Working out the plan…".into(),
            },
            Page::Confirm => return self.passphrase_problem().map(Into::into),
        };
        Some(text)
    }

    fn secrets_obstacle(&self) -> Option<String> {
        let typed = self.locked_secrets() && !self.recovery_key.is_empty();
        (typed && self.secrets.ready().is_none())
            .then(|| "Open the secrets with the recovery key, or leave it empty.".into())
    }

    /// The first thing that has to happen before the page after this one.
    pub fn obstacle(&self) -> Option<String> {
        let upto = self
            .pages()
            .into_iter()
            .take_while(|page| *page <= self.page);
        upto.into_iter().find_map(|page| self.obstacle_on(page))
    }

    /// Whether the owner can go there now.
    pub fn reachable(&self, page: Page) -> bool {
        // Nothing has to be filled in to see what the check of the hardware found.
        let known =
            page == Page::Hardware && matches!(self.hardware, Load::Ready(_) | Load::Failed(_));
        self.pages().contains(&page)
            && self.work.is_none()
            && self.installed.is_none()
            && (known || self.is_its_turn(page))
    }

    /// Everything before this page is done.
    fn is_its_turn(&self, page: Page) -> bool {
        let mut before = self.pages().into_iter().take_while(|p| *p < page);
        before.all(|page| self.obstacle_on(page).is_none())
    }

    pub(super) fn go(&mut self, page: Page) {
        let back = self.came_from.unwrap_or(self.page);
        let early = !self.is_its_turn(page) && back < page;
        self.turn_to(page);
        self.came_from = early.then_some(back);
    }

    pub(super) fn next(&mut self) {
        // The page itself decides, not one before it: a list that is being read again must not hold up everything.
        if self.obstacle_on(self.page).is_some() {
            return;
        }
        if let Some(page) = self.came_from {
            self.turn_to(page);
            return;
        }
        let online = self.is_online();
        let next = self
            .pages()
            .into_iter()
            .find(|page| *page > self.page && !(online && *page == Page::Network));
        if let Some(next) = next {
            self.turn_to(next);
        }
    }

    pub(super) fn back(&mut self) {
        if let Some(page) = self.came_from {
            self.turn_to(page);
            return;
        }
        let online = self.is_online();
        let before = |page: &Page| *page < self.page && !(online && *page == Page::Network);
        if let Some(back) = self.pages().into_iter().rfind(before) {
            self.turn_to(back);
        }
    }

    pub(super) fn turn_to(&mut self, page: Page) {
        self.page = page;
        if page == Page::TimeZone {
            self.find_zones(String::new());
            if self.time_zone.is_none() {
                self.time_zone = self
                    .saved_zone()
                    .filter(|key| jiff::tz::TimeZone::get(key).is_ok())
                    .map(str::to_owned);
            }
        }
        self.came_from = None;
        self.notice = None;
    }

    pub fn has_back(&self) -> bool {
        self.page != Page::Desktop
    }

    /// How far each step is. The first three have no number, because docs/INSTALLER.md starts counting after them. The page
    /// that shows the work lists the last three.
    pub fn outline(&self) -> Vec<Outline> {
        let checking = match self.source {
            Source::Drive if !self.needs_network() => "Check the drive",
            _ => "Download and check",
        };
        let before = [
            ("desktop", None, "Desktop", Page::Desktop),
            ("computer", None, "Computer", Page::Computer),
            ("account", None, "Account", Page::Account),
            ("hardware", Some(1), "Check the hardware", Page::Hardware),
            ("drive", Some(2), checking, Page::Drive),
            ("disk", Some(3), "Choose the disk", Page::Disk),
            ("confirm", Some(4), "Confirm", Page::Confirm),
        ];
        let running = self.work.is_some() || self.installed.is_some();
        let mut lines: Vec<Outline> = Vec::with_capacity(10);
        for (key, number, title, page) in before {
            let here = match self.page {
                Page::Keyboard | Page::Network | Page::Repository => Page::Desktop,
                Page::TimeZone => Page::Computer,
                page => page,
            };
            lines.push(Outline {
                key,
                number,
                title,
                mark: if running { Mark::Done } else { self.mark(page) },
                current: !running && page == here,
                page: self.reachable(page).then_some(page),
                writes: false,
            });
        }
        let writing = [
            ("partition", 5, Step::Partition),
            ("set-up", 6, Step::SetUp),
            ("install", 7, Step::Install),
        ];
        for (key, number, step) in writing {
            let (mark, current) = match &self.work {
                _ if self.installed.is_some() => (Mark::Done, false),
                None => (Mark::Ahead, false),
                Some(work) if step < work.step => (Mark::Done, false),
                Some(work) if step > work.step => (Mark::Ahead, false),
                Some(work) if work.failed.is_some() => (Mark::Trouble, true),
                Some(work) => (Mark::Busy(work.progress.percent), true),
            };
            lines.push(Outline {
                key,
                number: Some(number),
                title: words::step(step),
                mark,
                current,
                page: None,
                writes: true,
            });
        }
        lines
    }

    fn mark(&self, page: Page) -> Mark {
        // These two work ahead, beside whatever the owner is filling in.
        match page {
            Page::Hardware => match &self.hardware {
                Load::Ready(hardware) if stops(hardware) => return Mark::Trouble,
                Load::Ready(_) => return Mark::Done,
                Load::Failed(_) => return Mark::Trouble,
                Load::Waiting(_, progress) => return Mark::Busy(progress.percent),
                Load::Idle => return Mark::Ahead,
            },
            Page::Drive => match &self.verified {
                Load::Failed(_) => return Mark::Trouble,
                Load::Waiting(_, progress) => return Mark::Busy(progress.percent),
                Load::Ready(()) if self.secrets_obstacle().is_none() => return Mark::Done,
                _ => return Mark::Ahead,
            },
            _ => {}
        }
        let mut parts = self.pages().into_iter().filter(|p| match page {
            Page::Desktop => *p <= Page::Repository,
            page => *p == page,
        });
        let so_far = self.came_from.unwrap_or(self.page);
        let done = page < so_far && parts.all(|page| self.obstacle_on(page).is_none());
        if done { Mark::Done } else { Mark::Ahead }
    }
}

fn stops(hardware: &Hardware) -> bool {
    hardware
        .checks
        .iter()
        .any(|check| check.verdict == Verdict::Stops)
}

fn repeated(first: &Secret, again: &Secret, what: &'static str) -> Option<&'static str> {
    let password = what == "password";
    if again.is_empty() {
        Some(if password {
            "Type the password again."
        } else {
            "Type the passphrase again."
        })
    } else if first != again {
        Some(if password {
            "The two passwords differ."
        } else {
            "The two passphrases differ."
        })
    } else {
        None
    }
}
