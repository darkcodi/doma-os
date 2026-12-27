//! A time of day, as people type it.

use jiff::civil::Time;

/// `14:05`, `14.05`, `1405`, `9`, `2:05 pm`, `14:05:30`.
pub fn time(text: &str) -> Option<Time> {
    let text = text
        .trim()
        .to_lowercase()
        .replace(' ', "")
        .replace("m.", "m");
    let (text, afternoon) = match text.strip_suffix("pm").or(text.strip_suffix("p.m")) {
        Some(rest) => (rest, Some(true)),
        None => match text.strip_suffix("am").or(text.strip_suffix("a.m")) {
            Some(rest) => (rest, Some(false)),
            None => (text.as_str(), None),
        },
    };
    let parts: Vec<&str> = text.split([':', '.']).collect();
    let digits = |part: &&str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
    if !parts.iter().all(digits) {
        return None;
    }
    let parts = match parts.as_slice() {
        [both] if matches!(both.len(), 3 | 4) => {
            let (hour, minute) = both.split_at(both.len() - 2);
            vec![hour, minute]
        }
        // Half of a minute is still being typed.
        [_, rest @ ..] if rest.iter().any(|part| part.len() != 2) => return None,
        parts => parts.to_vec(),
    };
    let number = |at: usize| match parts.get(at) {
        Some(part) if part.len() <= 2 => part.parse::<i8>().ok(),
        Some(_) => None,
        None => Some(0),
    };
    let hour = match (number(0)?, afternoon) {
        (hour, None) => hour,
        (0 | 13.., Some(_)) => return None,
        (hour, Some(afternoon)) => hour % 12 + if afternoon { 12 } else { 0 },
    };
    let all = parts.len() <= 3;
    all.then(|| Time::new(hour, number(1)?, number(2)?, 0).ok())?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_of_day_in_every_spelling() {
        let read = |text| time(text).map(|time| time.strftime("%H:%M:%S").to_string());
        for (text, is) in [
            ("14:05", "14:05:00"),
            (" 14.05 ", "14:05:00"),
            ("1405", "14:05:00"),
            ("905", "09:05:00"),
            ("9", "09:00:00"),
            ("0:00", "00:00:00"),
            ("2:05 pm", "14:05:00"),
            ("2:05 p.m.", "14:05:00"),
            ("12 am", "00:00:00"),
            ("12:30PM", "12:30:00"),
            ("14:05:30", "14:05:30"),
        ] {
            assert_eq!(read(text).as_deref(), Some(is), "{text}");
        }
        for wrong in [
            "", "25:00", "14:60", "14:5", "13 pm", "0 am", "noon", "14:05:", "1:2:3:4", "123456",
        ] {
            assert_eq!(read(wrong), None, "{wrong}");
        }
    }
}
