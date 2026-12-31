//! `losing.rs`, at random: from a quiet state, some entries change, **each only on one side,** while networks break and the power fails. So it
//! is known exactly how all three have to look afterwards. 150 stories take 20 seconds, `DOMA_SEEDS=3000` tries more, `DOMA_SEED=7,50` tells these.

#[allow(dead_code)]
mod world;

use doma_keys::one_password::{Key, Sort, Trouble};
use doma_keys::{Id, Secret, field};
use doma_one_password::{Kept, Known};
use std::collections::{BTreeMap, BTreeSet};
use world::{OWN, Pc, Phone, SECOND, meet, piece, value};

const IDENT: &str = "hidden/ident";

struct Random(u64);

impl Random {
    fn below(&mut self, below: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1);
        (self.0 >> 33) as usize % below
    }
    fn one_in(&mut self, of: usize) -> bool {
        self.below(of) == 0
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Login {
    title: String,
    user: String,
    password: String,
    note: String,
    code: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Is {
    There,
    /// In the archive, because the phone has put it there.
    Archived,
    /// Deleted on a computer, and so it is in the archive there.
    DeletedHere,
    DeletedThere,
}

#[derive(Debug, Clone)]
struct One {
    login: Login,
    is: Is,
}

struct World {
    phone: Phone,
    pcs: Vec<Pc>,
    model: BTreeMap<String, One>,
    typed: Vec<String>,
    story: Vec<String>,
    random: Random,
    made: usize,
    backup: Option<(BTreeMap<Id, world::Own>, Known)>,
    /// What the findings in `losing.rs` are about already.
    without_known: bool,
}

fn code(number: usize) -> String {
    let letters = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
    let text: String = (0..8)
        .map(|at| letters[(number * 7 + at * at * 3 + number / 32) % 32] as char)
        .collect();
    format!("otpauth://totp/a?secret={text}")
}

fn ident(item: &doma_keys::one_password::Item) -> &str {
    let piece = item
        .pieces
        .iter()
        .find(|piece| piece.label == "ident" || piece.id == "ident");
    piece
        .and_then(|piece| piece.value.as_ref())
        .map(Secret::reveal)
        .unwrap_or_default()
}

impl World {
    fn new(seed: u64, without_known: bool) -> World {
        let mut random = Random(seed * 7919 + 1);
        let is_alone = random.one_in(3);
        let mut pcs = vec![Pc::new("pc")];
        if !is_alone {
            pcs.push(Pc::new("laptop"));
        }
        let mut phone = Phone::new();
        // One that nobody touches. Without it, everything can be gone, and then nothing goes on at all.
        phone.login("Always", "https://always.example", "sam", "always");
        World {
            phone,
            pcs,
            model: BTreeMap::new(),
            typed: Vec::new(),
            story: Vec::new(),
            random,
            made: 0,
            backup: None,
            without_known,
        }
    }

    fn tell(&mut self, what: String) {
        self.story.push(what);
    }

    /// The item that counts for this one.
    fn key(&self, name: &str) -> Key {
        let mut all: Vec<&world::Thing> = self
            .phone
            .things
            .values()
            .filter(|thing| ident(&thing.item) == name)
            .collect();
        // The one in use. If there is none, the last one of a move, or the one that was made anew after another went into the archive.
        let number = |key: &Key| key.item()["item".len()..].parse::<u32>().unwrap();
        let is_in_use = |thing: &world::Thing| !thing.is_deleted && !thing.item.is_archived;
        all.sort_by_key(|thing| (is_in_use(thing), number(&thing.item.key)));
        all.last().unwrap().item.key.clone()
    }

    fn id(&self, which: usize, name: &str) -> Option<Id> {
        let pc = &self.pcs[which];
        let mut all: Vec<&Id> = pc
            .entries
            .iter()
            .filter(|(_, own)| own.entry.get(IDENT) == Some(name))
            .map(|(id, _)| id)
            .collect();
        // With an old backup, one from the archive can stand beside the one in use.
        all.sort_by_key(|id| {
            (
                pc.entries[*id].entry.deleted().is_none(),
                !pc.is_put_away(id),
            )
        });
        all.last().map(|id| (*id).clone())
    }

    fn on_phone(&mut self, vault: &str, login: &Login, site: &str, name: &str) -> Key {
        let mut pieces = vec![
            piece("username", Sort::User, &login.user),
            piece("password", Sort::Password, &login.password),
            piece("notesPlain", Sort::Note, &login.note),
            piece("ident", Sort::Hidden, name),
        ];
        if !login.code.is_empty() {
            pieces.push(piece(&format!("TOTP_{name}"), Sort::Code, &login.code));
        }
        let key = self.phone.add(vault, "LOGIN", &login.title, pieces);
        let thing = self.phone.things.get_mut(&key).unwrap();
        thing.item.websites = vec![site.into()];
        thing.passkey = Some(name.into());
        key
    }

    fn make(&mut self, which: Option<usize>) {
        self.made += 1;
        let number = self.made;
        let name = format!("i{number}");
        let login = Login {
            title: format!("Login {number}"),
            user: format!("user {number}"),
            password: format!("new {number}"),
            note: String::new(),
            code: if self.random.one_in(3) {
                code(number)
            } else {
                String::new()
            },
        };
        let site = format!("https://{number}.example");
        self.typed.push(login.password.clone());
        match which {
            None => {
                let vault = if self.random.one_in(4) { SECOND } else { OWN };
                self.on_phone(vault, &login, &site, &name);
            }
            Some(which) => {
                let pc = &mut self.pcs[which];
                let id = pc.login(
                    &mut self.phone,
                    &login.title,
                    &site,
                    &login.user,
                    &login.password,
                );
                pc.set(&mut self.phone, &id, IDENT, Some(&name));
                if !login.code.is_empty() {
                    pc.set(&mut self.phone, &id, field::CODE, Some(&login.code));
                }
            }
        }
        self.tell(format!("  {name} is made on {which:?}"));
        self.model.insert(
            name,
            One {
                login,
                is: Is::There,
            },
        );
    }

    /// Something happens to this one, on one side only.
    fn touch(&mut self, name: &str, tag: &str) {
        let one = self.model[name].clone();
        let what = self.random.below(14);
        let which = self.random.below(self.pcs.len());
        let mut new = one.clone();
        let text = format!("{tag} of {name}");
        let phone_can = matches!(one.is, Is::There);
        match (what, one.is) {
            (0, Is::There) => {
                let key = self.key(name);
                self.phone.set(&key, "password", &text);
                new.login.password = text.clone();
                self.typed.push(text);
            }
            (1, Is::There) => {
                let key = self.key(name);
                self.phone.change(&key, |thing| {
                    for piece in &mut thing.item.pieces {
                        match piece.sort {
                            Sort::User => piece.value = Some(Secret::new(format!("u {text}"))),
                            Sort::Password => piece.value = Some(Secret::new(&text)),
                            _ => {}
                        }
                    }
                });
                new.login.user = format!("u {text}");
                new.login.password = text.clone();
                self.typed.push(text);
            }
            (2, Is::There) if phone_can => {
                let key = self.key(name);
                self.phone.set(&key, "notesPlain", &text);
                new.login.note = text;
            }
            (3, Is::There) => {
                let key = self.key(name);
                let archives = self.random.one_in(2);
                match archives {
                    true => self.phone.archive(&key, true),
                    false => self.phone.delete(&key, true),
                }
                new.is = if archives {
                    Is::Archived
                } else {
                    Is::DeletedThere
                };
            }
            (3 | 4, Is::Archived | Is::DeletedHere) => {
                let key = self.key(name);
                self.phone.archive(&key, false);
                new.is = Is::There;
            }
            (3 | 4, Is::DeletedThere) => {
                let key = self.key(name);
                self.phone.delete(&key, false);
                new.is = Is::There;
            }
            (4, Is::There) => {
                let key = self.key(name);
                let vault = if key.vault() == OWN { SECOND } else { OWN };
                self.phone.move_to(&key, vault);
            }
            (5, Is::There) => {
                // A copy for a second account.
                let key = self.key(name);
                let copy = self.phone.copy(&key);
                self.made += 1;
                let other = format!("i{}", self.made);
                let login = Login {
                    title: format!("Login {}", self.made),
                    user: format!("user {}", self.made),
                    password: format!("copy {}", self.made),
                    ..one.login.clone()
                };
                self.phone.change(&copy, |thing| {
                    thing.item.title.clone_from(&login.title);
                    for piece in &mut thing.item.pieces {
                        match piece.sort {
                            Sort::User => piece.value = Some(Secret::new(&login.user)),
                            Sort::Password => piece.value = Some(Secret::new(&login.password)),
                            _ if piece.label == "ident" => piece.value = Some(Secret::new(&other)),
                            _ => {}
                        }
                    }
                    thing.passkey = None;
                });
                self.typed.push(login.password.clone());
                self.tell(format!("  {other} is a copy of {name}"));
                self.model.insert(
                    other,
                    One {
                        login,
                        is: Is::There,
                    },
                );
            }
            (6, Is::There) => {
                let key = self.key(name);
                let title = format!("Login {name} {tag}");
                self.phone
                    .change(&key, |thing| thing.item.title.clone_from(&title));
                new.login.title = title;
            }
            (7 | 8, Is::There) => {
                let Some(id) = self.id(which, name) else {
                    return;
                };
                self.pcs[which].set(&mut self.phone, &id, field::PASSWORD, Some(&text));
                new.login.password = text.clone();
                self.typed.push(text);
            }
            (9, Is::There) => {
                let Some(id) = self.id(which, name) else {
                    return;
                };
                let clears = self.random.one_in(3);
                self.pcs[which].set(
                    &mut self.phone,
                    &id,
                    field::NOTE,
                    (!clears).then_some(text.as_str()),
                );
                new.login.note = if clears { String::new() } else { text };
            }
            (10, Is::There | Is::Archived) => {
                let Some(id) = self.id(which, name) else {
                    return;
                };
                self.pcs[which].delete(&mut self.phone, &id, true);
                new.is = Is::DeletedHere;
            }
            (11, Is::DeletedThere | Is::DeletedHere) => {
                // Made anew there. What is in the archive stays there.
                let Some(id) = self.id(which, name) else {
                    return;
                };
                if self.pcs[which].entries[&id]
                    .entry
                    .get(field::PASSWORD)
                    .is_none()
                {
                    return;
                }
                // With a backup, it can be here again already.
                let pc = &self.pcs[which];
                if pc.entries[&id].entry.deleted().is_none() {
                    return;
                }
                // An old backup doesn't know the last one, and 1Password doesn't say what is in Recently Deleted.
                let knows = |name, text: &str| pc.text(&id, name) == text;
                let login = &one.login;
                if !knows(field::PASSWORD, &login.password)
                    || !knows(field::TITLE, &login.title)
                    || !knows(field::USER, &login.user)
                    || !knows(field::NOTE, &login.note)
                    || !knows(field::CODE, &login.code)
                {
                    return;
                }
                self.pcs[which].delete(&mut self.phone, &id, false);
                new.is = Is::There;
            }
            (12, Is::There) => {
                let Some(id) = self.id(which, name) else {
                    return;
                };
                self.pcs[which].set(
                    &mut self.phone,
                    &id,
                    field::USER,
                    Some(&format!("u {text}")),
                );
                new.login.user = format!("u {text}");
            }
            (13, Is::There) => {
                let Some(id) = self.id(which, name) else {
                    return;
                };
                self.pcs[which]
                    .entries
                    .get_mut(&id)
                    .unwrap()
                    .entry
                    .forget_earlier();
                // What is forgotten may be gone.
                self.typed.clear();
            }
            _ => return,
        }
        self.tell(format!(
            "  {name}: {what} on {which}, {:?} to {:?}",
            one, new
        ));
        self.model.insert(name.into(), new);
    }

    fn look(&mut self, which: usize, breaks: bool) {
        if breaks {
            match self.random.below(8) {
                0 => self.phone.fails = Some((self.random.below(6), Trouble::NoNetwork)),
                1 => self.phone.loses_answer = true,
                2 => self.pcs[which].dies = Some(self.random.below(5)),
                3 => self.phone.fails = Some((self.random.below(6), Trouble::TooMany)),
                4 if !self.without_known => {
                    let keys: Vec<Key> = self.phone.things.keys().cloned().collect();
                    if !keys.is_empty() {
                        let key = keys[self.random.below(keys.len())].clone();
                        self.phone.hiccups.insert(key);
                    }
                }
                _ => {}
            }
        }
        let pc = &mut self.pcs[which];
        pc.known.agreed = pc.entries.keys().cloned().collect();
        let (before, dies) = (pc.known.clone(), pc.dies);
        let done = pc.look(&mut self.phone);
        if dies.is_some() && pc.dies.is_none() {
            // The power has failed. What was only in memory is gone.
            (pc.known, pc.kept) = (before, Kept::new());
        }
        pc.dies = None;
        let done = done.map(|done| (done.came, done.went, done.waits, done.trouble));
        let name = pc.name.clone();
        self.tell(format!("    {name} looks: {done:?}"));
    }

    fn meets(&mut self) -> bool {
        match &mut self.pcs[..] {
            [pc, laptop] => meet(pc, laptop),
            _ => false,
        }
    }

    fn settle(&mut self) -> Result<(), String> {
        self.phone.fails = None;
        self.phone.loses_answer = false;
        self.phone.hiccups.clear();
        self.phone.clock += 3600;
        let mut quiet = 0;
        for _ in 0..25 {
            let mut has_changed = false;
            for which in 0..self.pcs.len() {
                let (steps, writes) = (self.pcs[which].steps, self.phone.writes.len());
                self.look(which, false);
                has_changed |= self.pcs[which].steps != steps || self.phone.writes.len() != writes;
            }
            has_changed |= self.meets();
            quiet = if has_changed { 0 } else { quiet + 1 };
            if quiet == 2 {
                return Ok(());
            }
        }
        Err("it never gets quiet".into())
    }

    /// Everything about the entries that aren't as they should be.
    fn about(&self, names: &[String]) -> String {
        let mut text = String::new();
        let is_named = |name: &str| names.iter().any(|own| own == name);
        let phone = self.phone.things.values();
        let phone = phone.filter(|thing| is_named(ident(&thing.item)));
        let phone: Vec<&world::Thing> = phone.collect();
        for thing in &phone {
            let pieces: Vec<String> = thing
                .item
                .pieces
                .iter()
                .map(|piece| {
                    format!(
                        "{}={}",
                        piece.id,
                        piece.value.as_ref().map(Secret::reveal).unwrap_or("-")
                    )
                })
                .collect();
            text.push_str(&format!(
                "\n  phone {} v{} deleted {} archived {}: {}",
                thing.item.key,
                thing.item.version,
                thing.is_deleted,
                thing.item.is_archived,
                pieces.join(", ")
            ));
        }
        for pc in &self.pcs {
            for (id, own) in pc.entries.iter().filter(|(id, own)| {
                own.entry.get(IDENT).is_some_and(is_named)
                    || phone
                        .iter()
                        .any(|thing| Some(&thing.item.key) == pc.key(id).as_ref())
            }) {
                let fields: Vec<String> = own
                    .entry
                    .fields()
                    .map(|(name, values)| {
                        format!(
                            "{name}={:?}",
                            values
                                .iter()
                                .map(|value| value.text.as_deref().unwrap_or("-"))
                                .collect::<Vec<_>>()
                        )
                    })
                    .collect();
                text.push_str(&format!(
                    "\n  {} {} deleted {}, {:?} {:?}: {}",
                    pc.name,
                    id,
                    own.entry.deleted().is_some(),
                    own.notes.get(doma_one_password::STATE),
                    own.notes.get(doma_one_password::ITEM),
                    fields.join(", ")
                ));
            }
        }
        text
    }

    fn check(&self) -> Result<(), String> {
        self.looks_right()
            .map_err(|(why, names)| format!("{why}{}", self.about(&names)))
    }

    fn looks_right(&self) -> Result<(), (String, Vec<String>)> {
        let model: Vec<(String, Login)> = self
            .model
            .iter()
            .filter(|(_, one)| one.is == Is::There)
            .map(|(name, one)| (name.clone(), one.login.clone()))
            .collect();
        let there = self.phone.there().map(|thing| {
            let text = |id| value(&thing.item, id).to_owned();
            let code = thing
                .item
                .pieces
                .iter()
                .find(|piece| piece.sort == Sort::Code);
            let code = code
                .and_then(|piece| piece.value.as_ref())
                .map(|code| code.reveal().to_owned());
            (
                ident(&thing.item).to_owned(),
                Login {
                    title: thing.item.title.clone(),
                    user: text("username"),
                    password: text("password"),
                    note: text("notesPlain"),
                    code: code.unwrap_or_default(),
                },
            )
        });
        let mut there: Vec<(String, Login)> =
            there.filter(|(_, login)| login.title != "Always").collect();
        there.sort();
        let mut model = model;
        model.sort();
        differs("the phone", &there, &model)?;
        for pc in &self.pcs {
            let own = pc
                .there()
                .filter(|(id, _)| !pc.is_put_away(id))
                .map(|(_, entry)| {
                    let text = |name| entry.get(name).unwrap_or_default().to_owned();
                    (
                        text(IDENT),
                        Login {
                            title: text(field::TITLE),
                            user: text(field::USER),
                            password: text(field::PASSWORD),
                            note: text(field::NOTE),
                            code: text(field::CODE),
                        },
                    )
                });
            let mut own: Vec<(String, Login)> =
                own.filter(|(_, login)| login.title != "Always").collect();
            own.sort();
            differs(&pc.name, &own, &model)?;
        }
        for thing in self.phone.there() {
            if let Some(passkey) = &thing.passkey
                && passkey != ident(&thing.item)
            {
                return Err((
                    format!("a passkey is at {}", ident(&thing.item)),
                    vec![ident(&thing.item).to_owned()],
                ));
            }
        }
        for password in &self.typed {
            let here = self
                .pcs
                .iter()
                .flat_map(|pc| pc.entries.values())
                .any(|own| {
                    own.entry.fields().any(|(_, values)| {
                        values
                            .iter()
                            .any(|value| value.text.as_deref() == Some(password))
                    })
                });
            let there = self.phone.things.values().any(|thing| {
                value(&thing.item, "password") == password
                    || thing
                        .item
                        .earlier
                        .iter()
                        .any(|text| text.reveal() == password)
            });
            if !here && !there {
                return Err((format!("{password} is nowhere"), Vec::new()));
            }
        }
        Ok(())
    }

    fn round(&mut self, round: usize) -> Result<(), String> {
        self.tell(format!("round {round}"));
        if self.random.one_in(12) {
            self.tell("  a month goes by".into());
            self.phone.clock += 31 * 24 * 3600;
            for pc in &mut self.pcs {
                for own in pc
                    .entries
                    .values_mut()
                    .filter(|own| own.entry.deleted().is_some())
                {
                    own.entry.erase();
                    own.notes.retain(|name, _| !name.starts_with("common/"));
                }
            }
            // Nobody has to have those any more.
            self.typed.clear();
        }
        if self.random.one_in(9) {
            self.tell("  the pc forgets what it knows".into());
            self.pcs[0].known = Known {
                has_begun: true,
                ..Known::default()
            };
            self.pcs[0].kept = Kept::new();
        }
        if self.random.one_in(9) {
            self.backup = Some((self.pcs[0].entries.clone(), self.pcs[0].known.clone()));
            self.tell("  a backup of the pc".into());
        } else if self.random.one_in(9)
            && let Some((entries, known)) = self.backup.clone()
        {
            self.tell("  the backup comes back".into());
            (self.pcs[0].entries, self.pcs[0].known) = (entries, known);
            // The vault remembers when it has heard from the others.
            self.pcs[0].is_behind = self.pcs.len() > 1;
            self.pcs[0].kept = Kept::new();
            if self.random.one_in(2) {
                self.settle()?;
                self.check()
                    .map_err(|why| format!("after the backup: {why}"))?;
            } else {
                // Nobody has looked since.
                self.meets();
                self.look(0, false);
                self.look(0, false);
            }
        }
        let names: Vec<String> = self.model.keys().cloned().collect();
        let mut done = BTreeSet::new();
        for step in 0..1 + self.random.below(5) {
            match self.random.below(7) {
                0 => self.make(None),
                1 => {
                    let which = self.random.below(self.pcs.len());
                    self.make(Some(which));
                }
                _ if !names.is_empty() => {
                    let name = &names[self.random.below(names.len())];
                    if done.insert(name.clone()) {
                        self.touch(name, &format!("r{round}.{step}"));
                    }
                }
                _ => {}
            }
            for _ in 0..self.random.below(3) {
                match self.random.below(4) {
                    0 => {
                        self.meets();
                        self.tell("    they meet".into());
                    }
                    _ => {
                        let which = self.random.below(self.pcs.len());
                        self.look(which, true);
                    }
                }
            }
        }
        self.settle()?;
        self.check()
    }
}

fn differs(
    who: &str,
    own: &[(String, Login)],
    model: &[(String, Login)],
) -> Result<(), (String, Vec<String>)> {
    if own == model {
        return Ok(());
    }
    let only = |one: &[(String, Login)], other: &[(String, Login)]| {
        one.iter()
            .filter(|login| !other.contains(login))
            .map(|login| format!("{login:?}"))
            .collect::<Vec<_>>()
            .join("\n      ")
    };
    let names = own
        .iter()
        .filter(|login| !model.contains(login))
        .chain(model.iter().filter(|login| !own.contains(login)));
    let twice = own
        .iter()
        .filter(|(name, _)| own.iter().filter(|(other, _)| other == name).count() > 1);
    let names = names.chain(twice);
    let names = names.map(|(name, _)| name.clone()).collect();
    Err((
        format!(
            "{who}: {} and not {}\n  has\n      {}\n  should have\n      {}",
            own.len(),
            model.len(),
            only(own, model),
            only(model, own)
        ),
        names,
    ))
}

fn story(seed: u64, without_known: bool) -> Result<(), (String, Vec<String>)> {
    let mut world = World::new(seed, without_known);
    for round in 0..14 {
        if let Err(why) = world.round(round) {
            return Err((why, world.story));
        }
    }
    Ok(())
}

#[test]
fn each_change_on_one_side_gets_everywhere_and_nothing_else_happens() {
    let wish = |name| std::env::var(name).ok();
    let some: Option<Vec<u64>> =
        wish("DOMA_SEED").map(|some| some.split(',').flat_map(str::parse).collect());
    let shown = if some.is_some() { 30 } else { 4 };
    let seeds = some.unwrap_or_else(|| {
        let many = wish("DOMA_SEEDS").and_then(|many| many.parse().ok());
        (0..many.unwrap_or(150)).collect()
    });
    let tells = |seed: &u64| {
        story(*seed, true)
            .err()
            .map(|(why, story)| (*seed, why, story))
    };
    let threads = std::thread::available_parallelism().map_or(1, |all| all.get().min(8));
    let mut failed: Vec<(u64, String, Vec<String>)> = std::thread::scope(|scope| {
        let some = (0..threads).map(|first| {
            let seeds = seeds.iter().skip(first).step_by(threads);
            scope.spawn(move || seeds.filter_map(tells).collect::<Vec<_>>())
        });
        let some: Vec<_> = some.collect();
        some.into_iter()
            .flat_map(|some| some.join().unwrap())
            .collect()
    });
    failed.sort_by_key(|(_, _, story)| story.len());
    for (seed, why, _) in failed.iter().take(30) {
        println!("---- seed {seed}: {why}");
    }
    for (seed, why, story) in failed.iter().take(shown) {
        println!("==== seed {seed}\n{}\n{why}", story.join("\n"));
    }
    assert!(
        failed.is_empty(),
        "{} of {}: {:?}",
        failed.len(),
        seeds.len(),
        failed.iter().map(|(seed, ..)| seed).collect::<Vec<_>>()
    );
}
