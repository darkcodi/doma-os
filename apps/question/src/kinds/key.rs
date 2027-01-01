//! A program wants to use a key. The service of Doma Keys asks this through the guard. The words come from `crates/keys/src/uses.rs`: what is
//! certain is in the title and in the sentence, and what the program says is in lines of their own.

use super::{allow_or_not, choices, facts, plain, sentence, time, waiting};
use crate::sheet::{Kind, Reply, Sheet};
use doma_guard::{Answer, Shown};
use serde_json::Value;

pub struct Key(pub Shown);

impl Key {
    /// How far a yes goes, and what each of them says. Without words for what it covers, those of root have to do.
    fn ways(&self) -> Vec<(String, Answer)> {
        let question = &self.0.question;
        let covers = doma_guard::clean(&question.covers, 200);
        let time = time(question.minutes).filter(|_| !covers.is_empty() && !question.can_be_theirs);
        let Some(time) = time else {
            return choices(&self.0)
                .into_iter()
                .zip([Answer::Once, Answer::Until])
                .collect();
        };
        let mut ways = vec![
            ("Once".into(), Answer::Once),
            (format!("For {time}: {covers}"), Answer::Until),
        ];
        if self.0.always {
            let who = self.who();
            ways.push((
                format!("Always: the same, whenever {who} wants it"),
                Answer::Always,
            ));
        }
        ways
    }

    fn who(&self) -> String {
        doma_ask::words::program(&self.0.by.name)
    }
}

impl Kind for Key {
    fn sheet(&self) -> Sheet {
        let question = &self.0.question;
        let or = |own: &str, other: &str| if own.is_empty() { other } else { own }.to_owned();
        Sheet {
            title: or(&doma_guard::clean(&question.title, 60), "Doma Keys"),
            icon: or(&question.icon, "key"),
            head: sentence(&self.0) + ".",
            body: [facts(&self.0, false)]
                .into_iter()
                .chain(waiting(&self.0))
                .collect(),
            note: match self.ways().last() {
                Some((_, Answer::Always)) => format!(
                    "Every program of yours can start {}, and so use this key. You take it back in Doma Keys.",
                    self.who()
                ),
                _ => String::new(),
            },
            choices: self.ways().into_iter().map(|(words, _)| words).collect(),
            buttons: allow_or_not(),
        }
    }

    fn click(&mut self, button: &str, choice: usize) -> Reply {
        let ways = self.ways();
        let way = ways.get(choice).map_or(Answer::Once, |(_, answer)| *answer);
        Reply::Answer(plain(if button == "allow" { way } else { Answer::No }))
    }

    fn closed(&self) -> Value {
        plain(Answer::No)
    }
}
