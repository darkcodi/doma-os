//! What apps send along with a question. Anything of the wrong kind is as if it weren't there.

use std::{collections::HashMap, ffi::OsString, os::unix::ffi::OsStringExt, path::PathBuf};

use zbus::OwnedVariant;

use crate::dialogs::{Choice, Filter, Pattern};

pub type Options = HashMap<String, OwnedVariant>;

/// A name, and patterns that are either 0 for `*.png` or 1 for `image/png`.
pub type RawFilter = (String, Vec<(u32, String)>);

pub fn get<T: TryFrom<OwnedVariant>>(options: &Options, name: &str) -> Option<T> {
    let value = options.get(name)?.try_clone().ok()?;
    T::try_from(value).ok()
}

pub fn is_on(options: &Options, name: &str) -> bool {
    get(options, name).unwrap_or(false)
}

/// Bytes with a zero at the end, as file names are sent.
fn name(mut bytes: Vec<u8>) -> Option<OsString> {
    if let Some(end) = bytes.iter().position(|byte| *byte == 0) {
        bytes.truncate(end);
    }
    (!bytes.is_empty()).then(|| OsString::from_vec(bytes))
}

pub fn path(options: &Options, key: &str) -> Option<PathBuf> {
    let path = PathBuf::from(name(get(options, key)?)?);
    path.is_absolute().then_some(path)
}

pub fn names(options: &Options, key: &str) -> Vec<OsString> {
    let names: Vec<Vec<u8>> = get(options, key).unwrap_or_default();
    names.into_iter().filter_map(name).collect()
}

/// The filters, and which one is on at first.
pub fn filters(options: &Options) -> (Vec<RawFilter>, Option<usize>) {
    let mut filters: Vec<RawFilter> = get(options, "filters").unwrap_or_default();
    let current: Option<RawFilter> = get(options, "current_filter");
    let index = current.and_then(|current| {
        let index = filters.iter().position(|filter| *filter == current);
        // Without a list, it is the only one. With a list, it has to be in there.
        if index.is_none() && filters.is_empty() {
            filters.push(current);
            return Some(0);
        }
        index
    });
    (filters, index)
}

pub fn filter((name, patterns): &RawFilter) -> Filter {
    Filter {
        name: name.clone(),
        patterns: patterns
            .iter()
            .filter_map(|(kind, text)| match kind {
                0 => Some(Pattern::Glob(text.clone())),
                1 => Some(Pattern::Mime(text.clone())),
                _ => None,
            })
            .collect(),
    }
}

/// Questions that the app adds: ID, label, the possible answers and the one that is chosen at first.
pub fn choices(options: &Options) -> Vec<Choice> {
    type Raw = (String, String, Vec<(String, String)>, String);
    let choices: Vec<Raw> = get(options, "choices").unwrap_or_default();
    choices
        .into_iter()
        .map(|(id, label, options, value)| Choice {
            id,
            label,
            options,
            value,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::value;

    fn options(list: Vec<(&str, OwnedVariant)>) -> Options {
        list.into_iter()
            .map(|(name, value)| (name.to_owned(), value))
            .collect()
    }

    #[test]
    fn file_names_end_at_the_zero_and_need_not_be_text() {
        let options = options(vec![
            ("folder", value(b"/home/ana/\xff\0junk".to_vec())),
            ("relative", value(b"Documents\0".to_vec())),
            ("empty", value(vec![0_u8])),
            ("text", value("/home/ana")),
            ("files", value(vec![b"a.txt\0".to_vec(), vec![0]])),
        ]);
        let folder = path(&options, "folder").unwrap();
        assert_eq!(folder.into_os_string().into_vec(), b"/home/ana/\xff");
        for nothing in ["relative", "empty", "text", "missing"] {
            assert_eq!(path(&options, nothing), None, "{nothing}");
        }
        assert_eq!(names(&options, "files"), ["a.txt"]);
    }

    #[test]
    fn the_filter_that_is_on_has_to_be_one_of_the_list() {
        let png = || ("Pictures".to_owned(), vec![(1_u32, "image/png".to_owned())]);
        let all = || {
            (
                "All".to_owned(),
                vec![(0_u32, "*".to_owned()), (7, "?".to_owned())],
            )
        };
        let both = value(vec![all(), png()]);
        let on = options(vec![("filters", both), ("current_filter", value(png()))]);
        assert_eq!(filters(&on), (vec![all(), png()], Some(1)));
        let other = options(vec![
            ("filters", value(vec![all()])),
            ("current_filter", value(png())),
        ]);
        assert_eq!(filters(&other).1, None);
        let alone = options(vec![("current_filter", value(png()))]);
        assert_eq!(filters(&alone), (vec![png()], Some(0)));
        assert_eq!(filter(&all()).patterns, [Pattern::Glob("*".into())]);
    }

    #[test]
    fn a_value_of_the_wrong_kind_is_no_value() {
        let options = options(vec![("multiple", value("yes")), ("choices", value(3_u32))]);
        assert!(!is_on(&options, "multiple"));
        assert_eq!(choices(&options), []);
    }
}
