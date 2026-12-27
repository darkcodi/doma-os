//! What the list shows: the lines that were read, where the same one many times in a row is one row that opens.

use crate::line::Line;
use std::collections::BTreeSet;
use std::ops::Range;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    /// The lines in it. The first one is the one that shows.
    pub lines: Range<usize>,
    /// `None` if there is nothing to open.
    pub open: Option<bool>,
}

#[derive(Debug, Default)]
pub struct Rows {
    pub all: Vec<Row>,
    /// The first lines of those that somebody has opened.
    opened: BTreeSet<usize>,
}

impl Rows {
    /// Makes them anew, after lines were added at the end or somebody has opened one.
    pub fn arrange(&mut self, lines: &[Line], folds: bool) {
        self.all.clear();
        let mut from = 0;
        while from < lines.len() {
            let same = lines[from..]
                .iter()
                .take_while(|line| line.repeats(&lines[from]));
            let until = if folds { from + same.count() } else { from + 1 };
            let is_open = self.opened.contains(&from);
            let first = if is_open { from + 1 } else { until };
            let open = (until - from > 1).then_some(is_open);
            self.all.push(Row {
                lines: from..if is_open { from + 1 } else { until },
                open,
            });
            self.all.extend((first..until).map(|line| Row {
                lines: line..line + 1,
                open: None,
            }));
            from = until;
        }
    }

    pub fn turn(&mut self, row: usize) {
        let Some(from) = self.all.get(row).map(|row| row.lines.start) else {
            return;
        };
        if !self.opened.remove(&from) {
            self.opened.insert(from);
        }
    }

    pub fn clear(&mut self) {
        self.all.clear();
        self.opened.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::line::{Kind, Log};

    fn lines(texts: &[&str]) -> Vec<Line> {
        let line = |(at, text): (usize, &&str)| Line {
            at: -(at as i64),
            kind: Kind::Info,
            said: None,
            log: Log::System,
            source: "kernel".into(),
            text: text.to_string(),
        };
        texts.iter().enumerate().map(line).collect()
    }

    #[test]
    fn the_same_line_in_a_row_is_one_that_opens() {
        let lines = lines(&["a", "b", "b", "b", "a"]);
        let mut rows = Rows::default();
        let shown = |rows: &Rows| -> Vec<_> {
            rows.all
                .iter()
                .map(|row| (row.lines.clone(), row.open))
                .collect()
        };
        rows.arrange(&lines, true);
        assert_eq!(
            shown(&rows),
            [(0..1, None), (1..4, Some(false)), (4..5, None)]
        );
        rows.turn(1);
        rows.arrange(&lines, true);
        let open = [
            (0..1, None),
            (1..2, Some(true)),
            (2..3, None),
            (3..4, None),
            (4..5, None),
        ];
        assert_eq!(shown(&rows), open);
        rows.arrange(&lines, false);
        assert_eq!(rows.all.len(), 5);
        assert!(rows.all.iter().all(|row| row.open.is_none()));
    }
}
