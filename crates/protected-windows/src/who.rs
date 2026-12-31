//! The programs that may open something, with a box for each.
//!
//! A program that is on Doma's own list keeps its line without a tick, so that it can come back with a click. One that the owner has added
//! is gone once that counts.

use doma_guard::files::{Allowed, FOR_FOLDERS, Program, Row, Rules, Seen, Step, Thing, in_words};
use doma_toolkit::{Align, Event, Part, Value, View, What, check_box, column, label, scroll};
use std::collections::BTreeSet;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    pub name: String,
    pub icon: String,
    /// For `ssh`, these are three.
    pub programs: Vec<Program>,
    pub on: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Who {
    pub choices: Vec<Choice>,
}

impl Who {
    /// Of something on the list.
    pub fn of(row: &Row, rules: &Rules) -> Who {
        let allowed = |allowed: &Allowed| Choice {
            name: allowed.name.clone(),
            icon: allowed.icon.clone(),
            programs: allowed.programs.clone(),
            on: true,
        };
        let mut choices: Vec<Choice> = row.programs.iter().map(allowed).collect();
        let refused = rules.things.get(&row.id).map(|change| &change.refuse);
        let usual = Thing::of(&row.id).map(|thing| thing.programs);
        for (at, (name, programs)) in usual.unwrap_or_default().iter().enumerate() {
            let programs = programs.iter().map(|program| Program::from(*program));
            let is_refused = |program: &Program| refused.is_some_and(|all| all.contains(program));
            let gone: Vec<Program> = programs.filter(is_refused).collect();
            if !gone.is_empty() && choices.iter().all(|choice| choice.name != *name) {
                let choice = Choice {
                    name: (*name).into(),
                    icon: row.icon.clone(),
                    programs: gone,
                    on: false,
                };
                choices.insert(at.min(choices.len()), choice);
            }
        }
        Who { choices }
    }

    /// For a folder that isn't protected yet: who has something open in there, and the parts of Doma that open what somebody has picked.
    /// Whoever can't be allowed for good is left out.
    pub fn suggested(using: &[Seen]) -> Who {
        let mut who = Who::default();
        for seen in using {
            who.add(seen);
        }
        for (name, icon, program) in FOR_FOLDERS {
            who.add(&Seen {
                name: name.into(),
                icon: icon.into(),
                program: Some(program.into()),
                ..Seen::default()
            });
        }
        who
    }

    /// Ticks this program, on a line of its own if it has none. `false` if it can't be allowed for good.
    pub fn add(&mut self, seen: &Seen) -> bool {
        let Some(program) = &seen.program else {
            return false;
        };
        let has = |choice: &&mut Choice| choice.programs.contains(program);
        match self.choices.iter_mut().find(has) {
            Some(choice) => choice.on = true,
            None => self.choices.push(Choice {
                name: seen.name.clone(),
                icon: seen.icon.clone(),
                programs: vec![program.clone()],
                on: true,
            }),
        }
        true
    }

    /// Those with a tick.
    pub fn programs(&self) -> BTreeSet<Program> {
        let ticked = self.choices.iter().filter(|choice| choice.on);
        ticked
            .flat_map(|choice| &choice.programs)
            .cloned()
            .collect()
    }

    /// What makes these of `before`.
    pub fn steps_from(&self, before: &Who, thing: &str) -> Vec<Step> {
        let (was, is) = (before.programs(), self.programs());
        let refuse = was.difference(&is).map(|program| Step::Refuse {
            thing: thing.into(),
            program: program.clone(),
        });
        let allow = is.difference(&was).map(|program| Step::Allow {
            thing: thing.into(),
            program: program.clone(),
        });
        refuse.chain(allow).collect()
    }

    /// A white list with a box for each. The IDs are `<id>.0` and so on.
    pub fn view(&self, id: &str, enabled: bool) -> View {
        let boxes = self.choices.iter().enumerate().map(|(at, choice)| {
            check_box(format!("{id}.{at}"), choice.name.as_str(), choice.on)
                .enabled(enabled)
                .rigid()
        });
        let mut lines: Vec<View> = boxes.collect();
        if lines.is_empty() && enabled {
            let words = "Only you, in Explorer. Every program is refused.";
            lines.push(label(format!("{id}.nobody"), words).soft().wrapped());
        }
        let inside = column(lines).gap(4.0).paddings(5.0, 6.0, 5.0, 6.0);
        column([scroll(id, inside).bar_when_needed().grow()])
            .align(Align::Stretch)
            .surface(Part::Sunk)
    }

    /// A click on one of the boxes. Returns whether it was that.
    pub fn event(&mut self, id: &str, event: &Event) -> bool {
        let What::Change(Value::Bool(on)) = &event.what else {
            return false;
        };
        let at = event
            .id
            .strip_prefix(id)
            .and_then(|at| at.strip_prefix('.'));
        let choice = at
            .and_then(|at| at.parse().ok())
            .and_then(|at: usize| self.choices.get_mut(at));
        choice.map(|choice| choice.on = *on).is_some()
    }
}

/// Above the list: `Only these may open your SSH keys. You can always do so in Explorer.`
pub fn about(thing: &str, is_file: bool) -> String {
    let what = crate::what(&in_words(thing), is_file);
    format!("Only these may open {what}. You can always do so in Explorer.")
}

#[cfg(test)]
mod tests {
    use super::*;
    use doma_guard::files::rows;

    fn who(rules: &Rules, thing: &str) -> Who {
        let rows = rows(rules);
        Who::of(rows.iter().find(|row| row.id == thing).unwrap(), rules)
    }

    fn names(who: &Who) -> Vec<(&str, bool)> {
        let all = who.choices.iter();
        all.map(|choice| (choice.name.as_str(), choice.on))
            .collect()
    }

    #[test]
    fn one_of_domas_list_stays_without_its_tick_and_comes_back() {
        let mut rules = Rules::default();
        let before = who(&rules, "ssh-keys");
        let mut now = before.clone();
        now.choices[0].on = false;
        now.add(&Seen {
            name: "restic".into(),
            program: Some("restic:bin/restic".into()),
            ..Seen::default()
        });
        assert!(!now.add(&Seen::default()), "it can't be allowed for good");
        for step in now.steps_from(&before, "ssh-keys") {
            assert!(rules.apply(&step), "{step:?}");
        }
        let before = who(&rules, "ssh-keys");
        assert_eq!(names(&before), [("ssh", false), ("restic", true)]);
        let mut now = before.clone();
        now.choices[0].on = true;
        now.choices[1].on = false;
        for step in now.steps_from(&before, "ssh-keys") {
            assert!(rules.apply(&step), "{step:?}");
        }
        assert_eq!(rules, Rules::default());
        assert_eq!(names(&who(&rules, "ssh-keys")), [("ssh", true)]);
    }

    #[test]
    fn a_new_folder_begins_with_who_uses_it() {
        let seen = |name: &str, program: Option<&str>| Seen {
            name: name.into(),
            program: program.map(Program::from),
            ..Seen::default()
        };
        let using = [
            seen("LibreOffice", Some("libreoffice:*")),
            seen("bash", None),
            seen("Notepad", Some("doma-notepad:bin/doma-notepad")),
        ];
        let who = Who::suggested(&using);
        assert_eq!(names(&who)[0], ("LibreOffice", true));
        assert_eq!(names(&who)[1], ("Notepad", true));
        assert_eq!(who.choices.len(), 1 + FOR_FOLDERS.len());
        assert_eq!(who.programs().len(), who.choices.len());
    }
}
