//! Searching in what is on the screen and in what has scrolled by.

use alacritty_terminal::{
    Term,
    grid::Dimensions,
    index::{Boundary, Column, Direction, Line, Point, Side},
    term::search::{Match, RegexIter, RegexSearch},
};
use unicode_width::UnicodeWidthChar;

/// What is searched for, and where it was found last.
pub struct Search {
    pub text: String,
    how: Option<RegexSearch>,
    pub now: Option<Match>,
}

impl Search {
    pub fn new() -> Search {
        Search {
            text: String::new(),
            how: None,
            now: None,
        }
    }

    /// Looks for something else from now on. Small letters also find large ones.
    pub fn set<T>(&mut self, text: &str, term: &Term<T>, from: Point) {
        self.text = text.to_string();
        self.how = (!text.is_empty())
            .then(|| RegexSearch::new(&literally(text)).ok())
            .flatten();
        // Whoever goes on typing stays where they are, as long as that is right.
        // One more letter may still fit where the last ones did. It begins there and is longer now.
        let long: usize = text.chars().filter_map(|sign| sign.width()).sum();
        let end = |now: &Match| {
            now.start()
                .add(term, Boundary::Grid, long.saturating_sub(1))
        };
        let from = self.now.as_ref().map_or(from, end);
        self.now = None;
        self.now = self.next_from(term, from, Direction::Left);
    }

    /// The next one, towards older lines or towards newer ones. After the last one comes the first one.
    pub fn go<T>(&mut self, term: &Term<T>, from: Point, older: bool) {
        let from = match (&self.now, older) {
            (Some(now), true) => now.start().sub(term, Boundary::None, 1),
            (Some(now), false) => now.end().add(term, Boundary::None, 1),
            (None, _) => from,
        };
        let way = if older {
            Direction::Left
        } else {
            Direction::Right
        };
        self.now = self.next_from(term, from, way);
    }

    fn next_from<T>(&mut self, term: &Term<T>, from: Point, way: Direction) -> Option<Match> {
        let side = if way == Direction::Left {
            Side::Right
        } else {
            Side::Left
        };
        term.search_next(self.how.as_mut()?, from, way, side, None)
    }

    /// All that is in these rows.
    pub fn within<T>(&mut self, term: &Term<T>, first: Line, last: Line) -> Vec<Match> {
        let Some(how) = &mut self.how else {
            return Vec::new();
        };
        let first = first.max(term.topmost_line());
        let last = last.min(term.bottommost_line());
        let (start, end) = (
            Point::new(first, Column(0)),
            Point::new(last, term.last_column()),
        );
        RegexIter::new(start, end, Direction::Right, term, how).collect()
    }

    /// What was found may be gone by now, because a program has written over it. Another one is the present one then.
    pub fn refresh<T>(&mut self, term: &Term<T>, first: Line, last: Line) {
        let Some(now) = self.now.clone() else { return };
        let (start, end) = (now.start().line, now.end().line);
        if (first..=last).contains(&start) && !self.within(term, start, end).contains(&now) {
            self.again(term);
        }
    }

    /// Begins at the end again.
    pub fn again<T>(&mut self, term: &Term<T>) {
        let end = Point::new(term.bottommost_line(), term.last_column());
        self.now = self.next_from(term, end, Direction::Left);
    }

    /// Lines move up while a program writes, and what was found moves with them.
    pub fn moved<T>(&mut self, term: &Term<T>, by: i32) {
        if by == 0 {
            return;
        }
        let Some(now) = self.now.take() else { return };
        let up = |point: &Point| Point::new(point.line - by, point.column);
        let (start, end) = (up(now.start()), up(now.end()));
        self.now = (start.line >= term.topmost_line()).then_some(start..=end);
    }
}

fn literally(text: &str) -> String {
    let mut exact = String::with_capacity(text.len());
    for sign in text.chars() {
        if sign.is_ascii_punctuation() {
            exact.push('\\');
        }
        exact.push(sign);
    }
    exact
}

#[cfg(test)]
mod tests {
    use alacritty_terminal::{
        event::VoidListener,
        term::{Config, test::TermSize},
        vte::ansi::{Processor, StdSyncHandler},
    };

    use super::*;

    fn screen() -> Term<VoidListener> {
        let mut term = Term::new(Config::default(), &TermSize::new(20, 4), VoidListener);
        let lines = (0..30).map(|at| {
            format!(
                "line {at} a.b*c {}\r\n",
                if at % 10 == 0 { "Ten" } else { "" }
            )
        });
        Processor::<StdSyncHandler>::new().advance(&mut term, lines.collect::<String>().as_bytes());
        term
    }

    fn bottom(term: &Term<VoidListener>) -> Point {
        Point::new(term.bottommost_line(), term.last_column())
    }

    fn said(term: &Term<VoidListener>, found: &Option<Match>) -> String {
        found.as_ref().map_or(String::new(), |found| {
            let line = found.start().line;
            term.bounds_to_string(Point::new(line, Column(0)), *found.end())
        })
    }

    #[test]
    fn it_begins_at_the_end_and_goes_round() {
        let term = screen();
        let mut search = Search::new();
        search.set("ten", &term, bottom(&term));
        assert_eq!(said(&term, &search.now), "line 20 a.b*c Ten");
        search.go(&term, bottom(&term), true);
        assert_eq!(said(&term, &search.now), "line 10 a.b*c Ten");
        search.go(&term, bottom(&term), true);
        search.go(&term, bottom(&term), true);
        assert_eq!(said(&term, &search.now), "line 20 a.b*c Ten");
        search.go(&term, bottom(&term), false);
        assert_eq!(said(&term, &search.now), "line 0 a.b*c Ten");
    }

    #[test]
    fn one_more_letter_stays_at_what_was_found() {
        let term = screen();
        let mut search = Search::new();
        for (text, line) in [("2", 2), ("29", 2), ("2", 2), ("28", 1), ("2", 1)] {
            search.set(text, &term, bottom(&term));
            let now = search.now.as_ref().map(|now| now.start().line);
            assert_eq!(now, Some(Line(line)), "{text}");
        }
    }

    #[test]
    fn signs_mean_themselves_and_large_letters_only_large_ones() {
        let term = screen();
        let mut search = Search::new();
        search.set("a.b*", &term, bottom(&term));
        assert!(search.now.is_some());
        search.set("axb", &term, bottom(&term));
        assert_eq!(search.now, None);
        search.set("TEN", &term, bottom(&term));
        assert_eq!(search.now, None);
        search.set("", &term, bottom(&term));
        assert_eq!(search.now, None);
        assert!(search.within(&term, Line(-30), Line(3)).is_empty());
    }

    #[test]
    fn everything_in_sight_is_marked() {
        let term = screen();
        let mut search = Search::new();
        search.set("line", &term, bottom(&term));
        assert_eq!(search.within(&term, Line(-10), Line(-1)).len(), 10);
        // Something else is there now.
        let found = search.now.clone();
        let mut other = screen();
        Processor::<StdSyncHandler>::new().advance(&mut other, b"\x1b[3A\x1b[2Kgone\r\n");
        search.now = Some(Point::new(Line(0), Column(0))..=Point::new(Line(0), Column(3)));
        search.refresh(&other, Line(0), Line(3));
        assert_eq!(
            search.now.as_ref().map(|now| now.start().line),
            Some(Line(2))
        );
        search.now = found;
        search.moved(&term, 0);
        search.moved(&term, 5);
        assert_eq!(search.now.as_ref().unwrap().start().line, Line(2 - 5));
    }
}
