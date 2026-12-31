//! Whether a password is in the leaks of others: [Have I Been Pwned](https://haveibeenpwned.com/API/v3#SearchingPwnedPasswordsByRange) gives
//! the rest of every checksum that begins with five letters, about two thousand of them. **Nothing here goes to the internet.** The window
//! does, with the questions, and brings the answers as they are.

use super::{passwords, since};
use crate::core::Open;
use doma_keys::Refusal;
use sha1::{Digest, Sha1};
use std::collections::{BTreeMap, BTreeSet};

/// How long a question is.
const LETTERS: usize = 5;

/// The checksum, as the list has it.
fn sum(password: &str) -> String {
    hex::encode_upper(Sha1::digest(password))
}

/// Each question once and in the order of the alphabet. So the order says nothing about the entries.
pub fn questions(open: &Open) -> Vec<String> {
    let all = passwords(open).map(|(_, _, password)| sum(password)[..LETTERS].to_owned());
    all.collect::<BTreeSet<String>>().into_iter().collect()
}

/// Writes down for each password behind this question whether it is in the answer.
pub fn answered(open: &mut Open, question: &str, answer: &str) -> Result<(), Refusal> {
    let is_one = question.len() == LETTERS && question.bytes().all(|b| b.is_ascii_hexdigit());
    // An error page of a server isn't an answer that says no.
    let is_list = |line: &str| {
        let rest = line
            .split_once(':')
            .map(|(rest, count)| (rest.len(), count));
        rest.is_some_and(|(length, count)| length == 40 - LETTERS && count.parse::<u32>().is_ok())
    };
    if !is_one || !answer.lines().next().is_some_and(is_list) {
        let why = "The list of leaked passwords has answered something that Doma Keys doesn't understand.";
        return Err(Refusal::Other(why.into()));
    }
    let question = question.to_ascii_uppercase();
    let list = answer.lines().filter_map(|line| line.split_once(':'));
    // The server adds made-up ones with a zero, so that nobody can tell from the length of the answer what the question was.
    let list = list.filter_map(|(rest, count)| Some((rest, count.trim().parse::<u32>().ok()?)));
    let list: BTreeMap<&str, u32> = list.collect();
    let looked: Vec<_> = passwords(open)
        .filter_map(|(id, entry, password)| {
            let sum = sum(password);
            let rest = sum.strip_prefix(&question)?;
            let count = list.get(rest).copied().unwrap_or(0);
            Some((id.as_str().to_owned(), (since(entry), count)))
        })
        .collect();
    let there: BTreeSet<String> = passwords(open)
        .map(|(id, ..)| id.as_str().to_owned())
        .collect();
    let leaked = &mut open.here.leaked;
    leaked.retain(|id, _| there.contains(id));
    leaked.extend(looked);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::tests::*;
    use super::super::{hints, more};
    use super::*;
    use doma_keys::{About, Hint, Id, Reply, Request, field};

    #[test]
    fn only_five_letters_go_out_and_the_answer_finds_the_right_one() {
        // `password`: 5BAA6 1E4C9B93F3F0682250B6CF8331B7EE68FD8
        assert_eq!(sum("password"), "5BAA61E4C9B93F3F0682250B6CF8331B7EE68FD8");
        let (_folder, mut open) = empty();
        let strong = "x7Kq9mPzT4-vRw2b";
        bring(
            &mut open,
            vec![
                login("a", "sam", "password"),
                login("b", "sam", strong),
                login("c", "bot", "password"),
            ],
        );
        let Ok(Reply::Leaks(questions)) = more(&mut open, Request::LeakQuestions) else {
            panic!()
        };
        assert_eq!(questions.len(), 2, "the same password is one question");
        assert!(questions.iter().all(|question| question.len() == 5));
        assert!(questions.contains(&"5BAA6".to_owned()));

        let answer = "003D68EB55068C33ACE09247EE4C639306B:3\r\n\
            1E4C9B93F3F0682250B6CF8331B7EE68FD8:10434004\r\n\
            1E4C9B93F3F0682250B6CF8331B7EE68FD9:7\r\n";
        let ask = |question: &str, answer: &str| Request::Leaked {
            question: question.into(),
            answer: answer.into(),
        };
        assert_eq!(more(&mut open, ask("5BAA6", answer)), Ok(Reply::Done));
        // A made-up line of the server.
        let own = sum(strong);
        let padded = format!("{}:0\r\n", &own[5..]);
        assert_eq!(more(&mut open, ask(&own[..5], &padded)), Ok(Reply::Done));
        assert_eq!(open.here.leaked.len(), 3, "looked up, all of them");
        let leaked = |open: &Open| -> Vec<Id> {
            let all = hints(open, now()).into_iter();
            let leaked = all.filter(|hint| hint.about == About::Leaked(10_434_004));
            leaked.filter_map(|hint| hint.id).collect()
        };
        let mut both = [find(&open, "a"), find(&open, "c")];
        both.sort();
        let mut found = leaked(&open);
        found.sort();
        assert_eq!(found, both);

        // Another password, and the answer from before says nothing about it.
        let a = find(&open, "a");
        change(&mut open, &a, field::PASSWORD, "u6Wn3cYhB8-kZe5r");
        assert_eq!(leaked(&open), [find(&open, "c")]);
        // The number may grow without bothering anybody again.
        open.here.ignored = hints(&open, now());
        let more_often = answer.replace("10434004", "10434005");
        assert_eq!(more(&mut open, ask("5BAA6", &more_often)), Ok(Reply::Done));
        assert_eq!(hints(&open, now()), []);
        // Whoever looks anew hears of it all the same.
        let found = Hint {
            id: Some(find(&open, "c")),
            about: About::Leaked(10_434_005),
        };
        assert_eq!(
            more(&mut open, Request::FoundLeaks),
            Ok(Reply::Hints(vec![found]))
        );
    }

    #[test]
    fn what_isnt_an_answer_is_refused() {
        let (_folder, mut open) = empty();
        bring(&mut open, vec![login("a", "sam", "password")]);
        for (question, answer) in [
            ("5BAA6", ""),
            ("5BAA6", "<html>Too many requests</html>"),
            ("5BAA", "1E4C9B93F3F0682250B6CF8331B7EE68FD8:1"),
            ("5BAA61", "E4C9B93F3F0682250B6CF8331B7EE68FD80:1"),
            ("ü5BA", "1E4C9B93F3F0682250B6CF8331B7EE68FD8:1"),
        ] {
            let request = Request::Leaked {
                question: question.into(),
                answer: answer.into(),
            };
            assert!(more(&mut open, request).is_err(), "{question}: {answer}");
        }
        assert!(open.here.leaked.is_empty());
    }
}
