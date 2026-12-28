//! Numbers as people say them.

use crate::fetch::Progress;
use std::time::Duration;

const GB: f64 = 1e9;

/// `1.9 GB`, `4 GB`, `118 GB`.
pub fn gigabytes(bytes: u64) -> String {
    let number = bytes as f64 / GB;
    if number >= 10.0 {
        return format!("{number:.0} GB");
    }
    let text = format!("{number:.1}");
    format!("{} GB", text.trim_end_matches(".0"))
}

/// `16 GB`. For what is more than enough, nobody has to know it exactly.
pub fn whole_gigabytes(bytes: u64) -> String {
    match bytes as f64 / GB {
        number if number >= 1.0 => format!("{number:.0} GB"),
        _ => megabytes(bytes),
    }
}

/// `820 MB`, and `1.2 GB` from there on.
pub fn megabytes(bytes: u64) -> String {
    match bytes.div_ceil(1_000_000) {
        number if number < 1000 => format!("{number} MB"),
        _ => gigabytes(bytes),
    }
}

/// `820 MB of 1.9 GB, about 3 minutes left`.
pub fn progress(progress: &Progress) -> String {
    let much = format!(
        "{} of {}",
        megabytes(progress.have),
        gigabytes(progress.size)
    );
    match progress.left {
        Some(left) => format!("{much}, {} left", about(left)),
        None => much,
    }
}

fn about(time: Duration) -> String {
    let minutes = (time.as_secs() + 30) / 60;
    match minutes {
        0 => "less than a minute".into(),
        1 => "about 1 minute".into(),
        2..90 => format!("about {minutes} minutes"),
        _ => format!("about {} hours", (minutes + 30) / 60),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_and_times_are_said_as_people_do() {
        assert_eq!(gigabytes(1_934_000_000), "1.9 GB");
        assert_eq!(gigabytes(4_012_000_000), "4 GB");
        assert_eq!(gigabytes(118_300_000_000), "118 GB");
        assert_eq!(whole_gigabytes(16_300_000_000), "16 GB");
        assert_eq!(megabytes(819_200_001), "820 MB");
        assert_eq!(megabytes(1_240_000_000), "1.2 GB");
        let at = |have, left| {
            progress(&Progress {
                have,
                size: 1_900_000_000,
                left: Some(Duration::from_secs(left)),
            })
        };
        assert_eq!(
            at(820_000_000, 170),
            "820 MB of 1.9 GB, about 3 minutes left"
        );
        assert_eq!(
            at(1_800_000_000, 12),
            "1.8 GB of 1.9 GB, less than a minute left"
        );
        assert_eq!(
            at(5_000_000, 3 * 3600),
            "5 MB of 1.9 GB, about 3 hours left"
        );
    }
}
