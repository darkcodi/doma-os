//! Search learns: what was chosen before moves up.
//!
//! One choice puts a thing before others of about the same rank, and choosing it again for the same text puts it first.
//! A choice counts half after a month, so an old habit makes room for a new one.

use crate::rank::Query;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Choices beyond this are forgotten, the faintest first.
const MOST: usize = 400;
const HALF_LIFE: f64 = 30.0 * 86_400.0;
/// What choosing a thing for the same text can add. It is enough to lift a file above an app.
const FOR_THE_TEXT: f64 = 600.0;
/// What choosing a thing at all can add. It only decides within one kind.
const AT_ALL: f64 = 90.0;

/// One thing that was chosen after typing one text.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
struct Choice {
    typed: String,
    /// `app:blender`, `file:~/Projects/blocks.blend`.
    key: String,
    /// How often, with older times counting less.
    weight: f64,
    /// The last time, in seconds since 1970.
    at: i64,
}

impl Default for Choice {
    fn default() -> Self {
        Choice {
            typed: String::new(),
            key: String::new(),
            weight: 0.0,
            at: 0,
        }
    }
}

impl Choice {
    fn weight_at(&self, now: i64) -> f64 {
        // A clock that was set back must not make old choices heavier.
        let age = (now - self.at).max(0) as f64;
        self.weight * 0.5f64.powf(age / HALF_LIFE)
    }
}

/// Everything that was chosen. This is part of the saved state.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Learned {
    choices: Vec<Choice>,
}

impl Learned {
    /// Reads what an earlier or a later version saved. What it can't use is left out.
    pub fn read(saved: &serde_json::Value) -> Learned {
        let choices = saved.as_array().into_iter().flatten();
        Learned {
            choices: choices
                .filter_map(|c| serde_json::from_value::<Choice>(c.clone()).ok())
                .filter(|c| !c.key.is_empty() && c.weight.is_finite() && c.weight > 0.0)
                .take(MOST)
                .collect(),
        }
    }

    pub fn save(&self) -> serde_json::Value {
        serde_json::to_value(self).unwrap_or_default()
    }

    /// The owner chose this after typing that.
    pub fn choose(&mut self, query: &Query, key: &str, now: i64) {
        let typed = query.folded();
        match self
            .choices
            .iter_mut()
            .find(|c| c.key == key && c.typed == typed)
        {
            Some(choice) => {
                choice.weight = choice.weight_at(now) + 1.0;
                choice.at = now;
            }
            None => self.choices.push(Choice {
                typed,
                key: key.into(),
                weight: 1.0,
                at: now,
            }),
        }
        if self.choices.len() > MOST {
            let faintest = self
                .choices
                .iter()
                .enumerate()
                .min_by(|(_, a), (_, b)| a.weight_at(now).total_cmp(&b.weight_at(now)));
            if let Some(at) = faintest.map(|(at, _)| at) {
                self.choices.remove(at);
            }
        }
    }

    /// The points for this text, for everything that has any.
    pub fn points(&self, query: &Query, now: i64) -> HashMap<&str, i32> {
        let typed = query.folded();
        let mut weights: HashMap<&str, (f64, f64)> = HashMap::new();
        for choice in &self.choices {
            let weight = choice.weight_at(now);
            // Typing one letter more or less is still the same intention.
            let same = if typed.is_empty() || choice.typed.is_empty() {
                0.0
            } else if choice.typed == typed {
                1.0
            } else if choice.typed.starts_with(&typed) || typed.starts_with(&choice.typed) {
                0.5
            } else {
                0.0
            };
            let (text, all) = weights.entry(&choice.key).or_default();
            *text += weight * same;
            *all += weight;
        }
        let grows = |weight: f64| weight / (weight + 1.0);
        weights
            .into_iter()
            .map(|(key, (text, all))| {
                (
                    key,
                    (FOR_THE_TEXT * grows(text) + AT_ALL * grows(all)) as i32,
                )
            })
            .collect()
    }

    /// Forgets a thing that no longer exists.
    pub fn forget(&mut self, key: &str) {
        self.choices.retain(|c| c.key != key);
    }

    /// Everything of one kind that was chosen, such as all files.
    pub fn keys<'a>(&'a self, start: &'a str) -> impl Iterator<Item = &'a str> {
        self.choices
            .iter()
            .filter_map(move |c| c.key.strip_prefix(start))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rank::{Fit, Kind};
    use serde_json::json;

    const DAY: i64 = 86_400;
    const NOW: i64 = 1_798_000_000;

    fn points(learned: &Learned, typed: &str, key: &str, now: i64) -> i32 {
        let query = Query::new(typed);
        learned.points(&query, now).get(key).copied().unwrap_or(0)
    }

    #[test]
    fn one_choice_helps_and_two_win() {
        let app = Kind::App.points() + Fit::Start.points();
        let file = Kind::File.points() + Fit::Start.points();
        let mut learned = Learned::default();
        let query = Query::new("bl");
        learned.choose(&query, "file:~/blocks.blend", NOW);
        let once = points(&learned, "bl", "file:~/blocks.blend", NOW);
        // Now it is among the apps, but the app still wins if it was ever used at all.
        assert!(file + once >= app && file + once < app + 90);
        learned.choose(&query, "file:~/blocks.blend", NOW + 60);
        let twice = points(&learned, "bl", "file:~/blocks.blend", NOW + 60);
        assert!(file + twice > app + 90);
    }

    #[test]
    fn it_counts_for_the_same_text_and_a_little_for_others() {
        let mut learned = Learned::default();
        learned.choose(&Query::new("Blu"), "setting:bluetooth", NOW);
        let for_text = |typed| points(&learned, typed, "setting:bluetooth", NOW);
        assert!(for_text("blu") > for_text("bl"));
        assert!(for_text("bl") > for_text("x"));
        assert!(for_text("x") > 0 && for_text("x") < 100);
        assert_eq!(for_text(""), for_text("x"));
        assert_eq!(points(&learned, "blu", "app:blender", NOW), 0);
    }

    #[test]
    fn old_habits_fade() {
        let mut learned = Learned::default();
        let query = Query::new("te");
        for day in 0..5 {
            learned.choose(&query, "app:old", NOW + day * DAY);
        }
        let later = NOW + 200 * DAY;
        learned.choose(&query, "app:new", later);
        assert!(
            points(&learned, "te", "app:new", later) > points(&learned, "te", "app:old", later)
        );
        // The clock was set back.
        assert!(points(&learned, "te", "app:new", 0) > 0);
    }

    #[test]
    fn it_never_grows_without_end() {
        let mut learned = Learned::default();
        learned.choose(&Query::new("dear"), "app:dear", NOW);
        learned.choose(&Query::new("dear"), "app:dear", NOW + 1);
        for n in 0..2 * MOST as i64 {
            learned.choose(&Query::new(&format!("q{n}")), "file:~/x", NOW + 2 + n);
        }
        assert_eq!(learned.choices.len(), MOST);
        assert!(points(&learned, "dear", "app:dear", NOW) > 100);
    }

    #[test]
    fn it_survives_a_restart_and_a_broken_file() {
        let mut learned = Learned::default();
        learned.choose(&Query::new("bl"), "app:blender", NOW);
        assert_eq!(Learned::read(&learned.save()), learned);
        assert_eq!(Learned::read(&json!(null)), Learned::default());
        let odd = json!([
            {"typed": "a", "key": "app:a", "weight": 1.0, "at": 5, "from-a-later-version": true},
            {"typed": "b"}, {"key": 7}, "nonsense", {"key": "app:b", "weight": -4.0}
        ]);
        let read = Learned::read(&odd);
        assert_eq!(read.choices.len(), 1);
        learned.forget("app:blender");
        assert_eq!(learned, Learned::default());
    }
}
