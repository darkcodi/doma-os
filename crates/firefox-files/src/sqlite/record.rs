//! One row as bytes: a head with the kind of each field, and then the fields.

use super::Cell;
use crate::Trouble;
use std::cmp::Ordering;

/// Large numbers first, as everything in these files.
pub(super) fn big(bytes: &[u8]) -> u64 {
    bytes
        .iter()
        .fold(0, |number, byte| (number << 8) | u64::from(*byte))
}

/// Four bytes at a place, if there are that many.
pub(super) fn four(bytes: &[u8], at: usize) -> Result<u32, Trouble> {
    let four = at.checked_add(4).and_then(|end| bytes.get(at..end));
    let four: [u8; 4] = four
        .and_then(|four| four.try_into().ok())
        .ok_or(Trouble::Damaged)?;
    Ok(u32::from_be_bytes(four))
}

/// A number that takes one to nine bytes, and how many it took.
pub(super) fn varint(bytes: &[u8]) -> Result<(u64, usize), Trouble> {
    let mut number = 0;
    for (at, byte) in bytes.iter().take(9).enumerate() {
        if at == 8 {
            return Ok(((number << 8) | u64::from(*byte), 9));
        }
        number = (number << 7) | u64::from(byte & 0x7f);
        if *byte < 0x80 {
            return Ok((number, at + 1));
        }
    }
    Err(Trouble::Damaged)
}

pub(super) fn put_varint(number: u64, out: &mut Vec<u8>) {
    // Seven bits in each byte. If that isn't enough for eight of them, the ninth has eight.
    let (mut rest, last) = match number >> 56 {
        0 => (number, None),
        _ => (number >> 8, Some(number as u8)),
    };
    let mut bytes = [0; 9];
    let mut from = bytes.len();
    loop {
        from -= 1;
        bytes[from] = (rest & 0x7f) as u8 | 0x80;
        rest >>= 7;
        if rest == 0 && (last.is_none() || from == 1) {
            break;
        }
    }
    match last {
        Some(last) => {
            out.extend_from_slice(&bytes[from..]);
            out.push(last);
        }
        None => {
            bytes[8] &= 0x7f;
            out.extend_from_slice(&bytes[from..]);
        }
    }
}

/// What becomes of text that isn't UTF-8.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Odd {
    /// Whoever writes the row again would change it.
    Refused,
    /// U+FFFD, as Firefox shows it.
    Replaced,
}

/// Some fields of a row, by their place in the table, and how many the row has. One that isn't there is `Null`: the table got it later than the row.
pub(super) fn read(row: &[u8], wanted: &[usize], odd: Odd) -> Result<(Vec<Cell>, usize), Trouble> {
    let (head, mut at) = varint(row)?;
    let head = usize::try_from(head)
        .ok()
        .filter(|head| *head <= row.len())
        .ok_or(Trouble::Damaged)?;
    let mut body = head;
    let mut cells = vec![Cell::Null; wanted.len()];
    let mut place = 0;
    while at < head {
        let (kind, long) = varint(&row[at..head])?;
        at += long;
        let long = match kind {
            0 | 8 | 9 => 0,
            1..=4 => kind as usize,
            5 => 6,
            6 | 7 => 8,
            12.. => usize::try_from((kind - 12) / 2).map_err(|_| Trouble::Damaged)?,
            _ => return Err(Trouble::Damaged),
        };
        let end = body.checked_add(long).ok_or(Trouble::Damaged)?;
        let bytes = row.get(body..end).ok_or(Trouble::Damaged)?;
        body = end;
        for (cell, _) in cells
            .iter_mut()
            .zip(wanted)
            .filter(|(_, one)| **one == place)
        {
            *cell = field(kind, bytes, odd)?;
        }
        place += 1;
    }
    Ok((cells, place))
}

fn field(kind: u64, bytes: &[u8], odd: Odd) -> Result<Cell, Trouble> {
    Ok(match kind {
        0 => Cell::Null,
        8 | 9 => Cell::Number(kind as i64 - 8),
        1..=6 => {
            // The first bit says whether it is less than nothing.
            let unused = 64 - 8 * bytes.len() as u32;
            Cell::Number(((big(bytes) << unused) as i64) >> unused)
        }
        7 => match f64::from_bits(big(bytes)) {
            // SQLite has no such number.
            number if number.is_nan() => Cell::Null,
            number => Cell::Real(number),
        },
        _ if kind % 2 == 1 => Cell::Text(match odd {
            Odd::Refused => std::str::from_utf8(bytes)
                .map_err(|_| Trouble::Damaged)?
                .into(),
            Odd::Replaced => String::from_utf8_lossy(bytes).into_owned(),
        }),
        _ => Cell::Bytes(bytes.into()),
    })
}

pub(super) fn write(row: &[Cell]) -> Vec<u8> {
    let mut kinds = Vec::new();
    let mut body = Vec::new();
    for cell in row {
        match cell {
            Cell::Null => put_varint(0, &mut kinds),
            Cell::Number(number @ 0..=1) => put_varint(8 + *number as u64, &mut kinds),
            Cell::Number(number) => {
                let (kind, long) = match number {
                    -0x80..=0x7f => (1, 1),
                    -0x8000..=0x7fff => (2, 2),
                    -0x80_0000..=0x7f_ffff => (3, 3),
                    -0x8000_0000..=0x7fff_ffff => (4, 4),
                    -0x8000_0000_0000..=0x7fff_ffff_ffff => (5, 6),
                    _ => (6, 8),
                };
                put_varint(kind, &mut kinds);
                body.extend_from_slice(&number.to_be_bytes()[8 - long..]);
            }
            Cell::Real(number) => {
                put_varint(7, &mut kinds);
                body.extend_from_slice(&number.to_be_bytes());
            }
            Cell::Text(text) => {
                put_varint(13 + 2 * text.len() as u64, &mut kinds);
                body.extend_from_slice(text.as_bytes());
            }
            Cell::Bytes(bytes) => {
                put_varint(12 + 2 * bytes.len() as u64, &mut kinds);
                body.extend_from_slice(bytes);
            }
        }
    }
    // The length of the head counts itself, too.
    let mut out = Vec::new();
    let mut own = 1;
    loop {
        out.clear();
        put_varint((kinds.len() + own) as u64, &mut out);
        if out.len() == own {
            break;
        }
        own += 1;
    }
    out.extend(kinds);
    out.extend(body);
    out
}

/// The order of an index: nothing, numbers, text, bytes.
pub(super) fn order(one: &[Cell], other: &[Cell]) -> Ordering {
    let class = |cell: &Cell| match cell {
        Cell::Null => 0,
        Cell::Number(_) | Cell::Real(_) => 1,
        Cell::Text(_) => 2,
        Cell::Bytes(_) => 3,
    };
    let field = |one: &Cell, other: &Cell| match (one, other) {
        (Cell::Number(one), Cell::Number(other)) => one.cmp(other),
        (Cell::Real(one), Cell::Real(other)) => one.partial_cmp(other).unwrap_or(Ordering::Equal),
        (Cell::Number(one), Cell::Real(other)) => mixed(*one, *other),
        (Cell::Real(one), Cell::Number(other)) => mixed(*other, *one).reverse(),
        (Cell::Text(one), Cell::Text(other)) => one.as_bytes().cmp(other.as_bytes()),
        (Cell::Bytes(one), Cell::Bytes(other)) => one.cmp(other),
        _ => class(one).cmp(&class(other)),
    };
    let fields = one.iter().zip(other).map(|(one, other)| field(one, other));
    fields
        .fold(Ordering::Equal, Ordering::then)
        .then(one.len().cmp(&other.len()))
}

/// A whole number and another one. Neither may be rounded, or an index would be in another order than SQLite has it.
fn mixed(whole: i64, real: f64) -> Ordering {
    const END: f64 = 9_223_372_036_854_775_808.0;
    if real >= END {
        return Ordering::Less;
    }
    if real < -END {
        return Ordering::Greater;
    }
    let rest = 0.0_f64.total_cmp(&(real.fract() + 0.0));
    whole.cmp(&(real as i64)).then(rest)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_number_takes_as_little_room_as_it_can() {
        let mut lengths = Vec::new();
        for bits in 0..64 {
            for number in [1 << bits, (1 << bits) - 1, u64::MAX >> bits] {
                let mut bytes = Vec::new();
                put_varint(number, &mut bytes);
                assert_eq!(varint(&bytes), Ok((number, bytes.len())), "{number:x}");
                assert_eq!(varint(&bytes[..bytes.len() - 1]), Err(Trouble::Damaged));
                lengths.push((number, bytes.len()));
            }
        }
        lengths.sort_unstable();
        assert!(lengths.is_sorted_by_key(|(_, long)| *long));
        assert_eq!((lengths[0].1, lengths.last().unwrap().1), (1, 9));
        assert!(lengths.contains(&(0x7f, 1)) && lengths.contains(&(0x80, 2)));
    }

    #[test]
    fn a_row_is_the_same_afterwards() {
        let mut row = vec![
            Cell::Null,
            Cell::Real(-1.25),
            Cell::Text("Größe".into()),
            Cell::Text(String::new()),
            Cell::Bytes(vec![0, 255]),
            // The head gets longer than one byte can say.
            Cell::Text("x".repeat(40_000)),
        ];
        for bits in 0..64 {
            let number = 1_i64 << bits;
            let numbers = [number, number.wrapping_neg(), number.wrapping_sub(1)];
            row.extend(numbers.map(Cell::Number));
        }
        let bytes = write(&row);
        let all: Vec<usize> = (0..row.len()).collect();
        assert_eq!(
            read(&bytes, &all, Odd::Refused),
            Ok((row.clone(), row.len()))
        );
        let some = read(&bytes, &[2, 0, 999], Odd::Refused).unwrap().0;
        assert_eq!(some, [row[2].clone(), Cell::Null, Cell::Null]);
        for end in 0..bytes.len().min(300) {
            assert!(read(&bytes[..end], &all, Odd::Refused).is_err());
        }
    }

    #[test]
    fn text_that_is_none_is_only_replaced_for_whoever_reads() {
        let odd = [2, 17, 0xff, b'a'];
        assert_eq!(read(&odd, &[0], Odd::Refused), Err(Trouble::Damaged));
        let read = read(&odd, &[0], Odd::Replaced).unwrap().0;
        assert_eq!(read, [Cell::Text("\u{fffd}a".into())]);
    }

    #[test]
    fn an_index_has_the_order_of_sqlite() {
        let row = |cell| vec![cell];
        let sorted = [
            row(Cell::Null),
            row(Cell::Real(-1e300)),
            row(Cell::Number(i64::MIN)),
            row(Cell::Real(-1.5)),
            row(Cell::Number(-1)),
            row(Cell::Real(-0.5)),
            row(Cell::Number(0)),
            row(Cell::Real(0.5)),
            row(Cell::Number(1)),
            row(Cell::Real(1_798_745_434.5)),
            row(Cell::Number(1_798_745_435)),
            // The same if somebody rounds.
            row(Cell::Real(9_007_199_254_740_992.0)),
            row(Cell::Number(9_007_199_254_740_993)),
            row(Cell::Number(i64::MAX)),
            row(Cell::Real(9_223_372_036_854_775_808.0)),
            row(Cell::Text("A".into())),
            row(Cell::Text("a".into())),
            row(Cell::Text("ä".into())),
            row(Cell::Bytes(vec![0])),
        ];
        for (at, one) in sorted.iter().enumerate() {
            for (other_at, other) in sorted.iter().enumerate() {
                assert_eq!(order(one, other), at.cmp(&other_at), "{one:?} {other:?}");
            }
        }
        assert_eq!(
            order(&row(Cell::Number(1)), &row(Cell::Real(1.0))),
            Ordering::Equal
        );
        assert_eq!(
            order(&row(Cell::Number(0)), &row(Cell::Real(-0.0))),
            Ordering::Equal
        );
    }
}
