//! The tables of Firefox, Chrome, 1Password, Bitwarden, KeePassXC and others. They have different names for the same
//! columns, and nothing else in common.

use crate::found::{Found, short};
use crate::{Import, Source};
use doma_keys::{Kind, field};
use jiff::Timestamp;
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

/// What a column has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Column {
    Title,
    Website,
    User,
    Password,
    Code,
    Note,
    Tag,
    /// Something that is on or off, and a tag if it is on.
    Mark(&'static str),
    Made,
    Changed,
    Guid,
    Realm,
    /// It says nothing about an entry that Doma Keys has a place for.
    Nothing,
    /// Nobody here knows it. It is kept, and hidden, because it could be a secret.
    Other,
}

/// The columns by the names that the programs give them. In a table that has several of one sort, the one that comes first here counts.
const COLUMNS: &[(Column, &[&str])] = &[
    (Column::Title, &["title", "name", "account"]),
    (
        Column::Website,
        &[
            "url",
            "website",
            "login_uri",
            "web site",
            "urls",
            "login url",
            "location",
        ],
    ),
    (
        Column::User,
        &[
            "username",
            "login_username",
            "user name",
            "login name",
            "login",
            "user",
            "email",
            "username2",
            "username3",
        ],
    ),
    (Column::Password, &["password", "login_password"]),
    (
        Column::Code,
        &[
            "otpauth",
            "login_totp",
            "totp",
            "otp",
            "otpsecret",
            "otpurl",
            "one-time code",
        ],
    ),
    (Column::Note, &["notes", "note", "comments", "extra"]),
    (
        Column::Tag,
        &[
            "folder",
            "group",
            "grouping",
            "vault",
            "category",
            "collections",
            "tags",
        ],
    ),
    (Column::Mark("Favorite"), &["favorite", "fav"]),
    (Column::Mark("Archived"), &["archived"]),
    (Column::Made, &["timecreated", "createtime", "created"]),
    (
        Column::Changed,
        &["timepasswordchanged", "modifytime", "last modified"],
    ),
    (Column::Guid, &["guid"]),
    (Column::Realm, &["httprealm"]),
    (
        Column::Nothing,
        &[
            "type",
            "reprompt",
            "icon",
            "formactionorigin",
            "timelastused",
        ],
    ),
];

fn column(name: &str) -> (Column, usize) {
    for (column, names) in COLUMNS {
        if let Some(at) = names.iter().position(|own| *own == name) {
            return (*column, at);
        }
    }
    (Column::Other, 0)
}

/// Reads a table. `Err` says in words why it can't be one with passwords.
pub fn table(text: &str) -> Result<Import, String> {
    let first = text.lines().next().unwrap_or_default();
    // A German Excel writes semicolons.
    let between = [',', ';', '\t'].into_iter().find(|c| first.contains(*c));
    let mut lines = rows(text, between.unwrap_or(','));
    let Some(Row { cells: head, .. }) = lines.next() else {
        return Err("This file is empty.".into());
    };
    let head: Vec<String> = head.iter().map(|name| name.trim().to_owned()).collect();
    let mut columns: Vec<(Column, usize, usize)> = head
        .iter()
        .enumerate()
        .map(|(at, name)| {
            let (column, rank) = column(&name.to_lowercase());
            (column, rank, at)
        })
        .collect();
    // The best name for a thing first. The order between the sorts doesn't matter.
    columns.sort_by_key(|(_, rank, at)| (*rank, *at));
    if !columns
        .iter()
        .any(|(column, ..)| *column == Column::Password)
    {
        return Err("The first line of this file has no column for passwords.".into());
    }
    let is_firefox = columns.iter().any(|(column, ..)| *column == Column::Guid);
    let mut import = Import {
        source: if is_firefox {
            Source::Firefox
        } else {
            Source::Table
        },
        ..Import::default()
    };
    let mut known = std::collections::BTreeSet::new();
    for (number, Row { cells, is_whole }) in lines.enumerate() {
        if cells.iter().all(|cell| cell.is_empty()) {
            continue;
        }
        let number = number + 2;
        if !is_whole {
            import
                .left_out
                .push(format!("Row {number}: the file breaks off in it."));
            continue;
        }
        if cells.len() > head.len() {
            // A comma or a quotation mark that the other program hasn't marked. Taking a part of a password over would
            // be worse than none.
            import
                .left_out
                .push(format!("Row {number} has more columns than the first one."));
            continue;
        }
        let of = |wanted: Column| {
            let these = columns.iter().filter(move |(column, ..)| *column == wanted);
            let cells = &cells;
            let texts = these.filter_map(move |(_, _, at)| Some((*at, cells.get(*at)?.as_str())));
            texts.filter(|(_, text)| !text.trim().is_empty())
        };
        // Firefox saves its own sign-in in the same table.
        let site = of(Column::Website).next().map_or("", |(_, site)| site);
        if site == "chrome://FirefoxAccounts" {
            continue;
        }
        // LastPass has its notes in there with this address.
        let is_note = site == "http://sn"
            || [
                Column::Password,
                Column::User,
                Column::Code,
                Column::Website,
            ]
            .into_iter()
            .all(|column| of(column).next().is_none());
        let mut found = Found::new(
            if is_note { Kind::Note } else { Kind::Login },
            String::new(),
        );
        for (_, title) in of(Column::Title).take(1) {
            found.add(field::TITLE, title);
        }
        let shown = short(found.get(field::TITLE).unwrap_or(doma_keys::host(site)));
        let has_something = [Column::Password, Column::User, Column::Code, Column::Note]
            .into_iter()
            .any(|column| of(column).next().is_some());
        if !has_something {
            let shown = match shown.is_empty() {
                true => format!("Row {number}"),
                false => shown,
            };
            import.left_out.push(format!("{shown} has no password."));
            continue;
        }
        if !is_note {
            for (_, sites) in of(Column::Website) {
                // Bitwarden puts several into one cell.
                let several = sites.split(',').all(|site| site.contains("://"));
                match several {
                    true => sites
                        .split(',')
                        .for_each(|site| found.add(field::WEBSITE, site)),
                    false => found.add(field::WEBSITE, sites),
                }
            }
        }
        for (column, main, more) in [
            (Column::User, field::USER, field::MORE),
            (Column::Password, field::PASSWORD, field::HIDDEN),
            (Column::Note, field::NOTE, field::MORE),
        ] {
            for (at, text) in of(column) {
                match found.has(main) {
                    false => found.add(main, text),
                    true if found.get(main) == Some(text) => {}
                    true => found.add(&format!("{more}{}", head[at]), text),
                }
            }
        }
        for (_, code) in of(Column::Code) {
            found.add_code(code, &shown, &mut import.remarks);
        }
        for (_, tag) in of(Column::Tag) {
            found.add(field::TAG, tag);
        }
        for (_, realm) in of(Column::Realm) {
            found.add(&format!("{}Realm", field::MORE), realm);
        }
        for (column, _, at) in &columns {
            let text = cells.get(*at).map_or("", |cell| cell.as_str());
            match column {
                Column::Mark(tag) if matches!(text.to_lowercase().as_str(), "1" | "true") => {
                    found.add(field::TAG, tag);
                }
                Column::Other => found.add(&format!("{}{}", field::HIDDEN, head[*at]), text),
                _ => {}
            }
        }
        if !found.has(field::TITLE) {
            let site = doma_keys::host(site);
            let site = site.strip_prefix("www.").unwrap_or(site).to_owned();
            let user = found.get(field::USER).unwrap_or("Login").to_owned();
            found.add(field::TITLE, if site.is_empty() { &user } else { &site });
        }
        let when = |column| of(column).next().map_or(0, |(_, text)| time(text));
        (found.made, found.changed) = (when(Column::Made), when(Column::Changed));
        let from = match of(Column::Guid).next() {
            Some((_, guid)) => format!("firefox:{guid}"),
            None => {
                let mut hash = Sha256::new();
                for field in [field::TITLE, field::WEBSITE, field::USER] {
                    hash.update(found.get(field).unwrap_or_default().as_bytes());
                    hash.update([0]);
                }
                format!("table:{}", hex::encode(&hash.finalize()[..16]))
            }
        };
        // Two of them can have the same name, site and user, and still another password.
        let mut free = from.clone();
        for number in 2.. {
            if known.insert(free.clone()) {
                break;
            }
            free = format!("{from} {number}");
        }
        found.from = free;
        import.entries.push(found.entry());
    }
    Ok(import)
}

/// Firefox counts in milliseconds, others in seconds, and KeePassXC writes a date.
fn time(text: &str) -> u64 {
    match text.parse::<u64>() {
        Ok(number) if number > 100_000_000_000 => number / 1000,
        Ok(number) => number,
        Err(_) => {
            let time = text.parse::<Timestamp>().ok();
            time.map_or(0, |time| u64::try_from(time.as_second()).unwrap_or(0))
        }
    }
}

struct Row {
    cells: Vec<Zeroizing<String>>,
    /// A quotation mark was open when the file ended.
    is_whole: bool,
}

/// The lines of a table as RFC 4180 has them. A cell in quotation marks can have line breaks.
fn rows(text: &str, between: char) -> impl Iterator<Item = Row> + '_ {
    let mut rest = text;
    std::iter::from_fn(move || {
        if rest.is_empty() {
            return None;
        }
        let (mut cells, mut is_whole) = (Vec::new(), true);
        loop {
            let mut cell = Zeroizing::new(String::new());
            if let Some(quoted) = rest.strip_prefix('"') {
                rest = quoted;
                loop {
                    let end = rest.find('"');
                    is_whole &= end.is_some();
                    let end = end.unwrap_or(rest.len());
                    cell.push_str(&rest[..end]);
                    rest = rest.get(end + 1..).unwrap_or_default();
                    match rest.strip_prefix('"') {
                        Some(more) => {
                            cell.push('"');
                            rest = more;
                        }
                        None => break,
                    }
                }
            }
            let end = rest.find([between, '\n']).unwrap_or(rest.len());
            cell.push_str(rest[..end].trim_end_matches('\r'));
            let stop = rest[end..].chars().next();
            rest = rest.get(end + 1..).unwrap_or_default();
            cells.push(cell);
            if stop != Some(between) {
                return Some(Row { cells, is_whole });
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use doma_keys::NewEntry;

    fn get<'a>(entry: &'a NewEntry, name: &str) -> Option<&'a str> {
        entry.get(name).map(|text| text.reveal())
    }

    /// What Firefox 140 writes with **Export Passwords…**.
    const FIREFOX: &str = "\"url\",\"username\",\"password\",\"httpRealm\",\"formActionOrigin\",\"guid\",\"timeCreated\",\"timeLastUsed\",\"timePasswordChanged\"\r\n\
        \"https://github.com\",\"sam\",\"a,\"\"b\"\"\nc\",,\"https://github.com\",\"{11111111-2222-3333-4444-555555555555}\",\"1700000000000\",\"1700000005000\",\"1710000000000\"\r\n\
        \"chrome://FirefoxAccounts\",\"5f\",\"{}\",\"Firefox Accounts credentials\",,\"{3}\",\"1\",\"1\",\"1\"\r\n\
        \"https://www.router.example\",\"\",\"x\",\"Router\",,\"{2}\",\"1\",\"1\",\"1\"\r\n";

    #[test]
    fn firefox() {
        let import = table(FIREFOX).unwrap();
        assert!(import.left_out.is_empty());
        assert_eq!(import.source, Source::Firefox);
        let [github, router] = import.entries.as_slice() else {
            panic!("{import:?}")
        };
        assert_eq!(get(github, "title"), Some("github.com"));
        assert_eq!(get(github, "password"), Some("a,\"b\"\nc"));
        assert_eq!(github.changed.unwrap().as_second(), 1_710_000_000);
        assert_eq!(github.made.unwrap().as_second(), 1_700_000_000);
        assert_eq!(
            github.plain(field::FROM),
            "firefox:{11111111-2222-3333-4444-555555555555}"
        );
        assert_eq!(get(router, "title"), Some("router.example"));
        assert_eq!(get(router, "more/Realm"), Some("Router"));
        assert!(router.get("user").is_none());
    }

    #[test]
    fn others() {
        for text in [
            // 1Password
            "Title,Url,Username,Password,OTPAuth,Favorite,Archived,Tags,Notes\nnpm,https://npmjs.com,sam,pw,otpauth://totp/x?secret=JBSWY3DP,false,false,,hi\n",
            // Bitwarden
            "folder,favorite,type,name,notes,fields,reprompt,login_uri,login_username,login_password,login_totp\n,,login,npm,hi,,0,https://npmjs.com,sam,pw,otpauth://totp/x?secret=JBSWY3DP\n",
            // KeePassXC
            "\"Group\",\"Title\",\"Username\",\"Password\",\"URL\",\"Notes\",\"TOTP\",\"Icon\",\"Last Modified\",\"Created\"\n\"Root\",\"npm\",\"sam\",\"pw\",\"https://npmjs.com\",\"hi\",\"otpauth://totp/x?secret=JBSWY3DP\",\"0\",\"2026-01-02T03:04:05Z\",\"2025-01-02T03:04:05Z\"\n",
            // LastPass
            "url,username,password,totp,extra,name,grouping,fav\nhttps://npmjs.com,sam,pw,otpauth://totp/x?secret=JBSWY3DP,hi,npm,,0\n",
            // Proton Pass
            "type,name,url,email,username,password,note,totp,createTime,modifyTime,vault\nlogin,npm,https://npmjs.com,,sam,pw,hi,otpauth://totp/x?secret=JBSWY3DP,1700000000,1700000000,Personal\n",
            // Dashlane
            "username,username2,username3,title,password,note,url,category,otpUrl\nsam,,,npm,pw,hi,https://npmjs.com,,otpauth://totp/x?secret=JBSWY3DP\n",
            // With semicolons, as some spreadsheets write it again.
            "title;url;username;password;otpauth;notes\nnpm;https://npmjs.com;sam;pw;otpauth://totp/x?secret=JBSWY3DP;hi\n",
        ] {
            let import = table(text).unwrap();
            assert!(import.remarks.is_empty() && import.left_out.is_empty());
            let entry = &import.entries[0];
            assert_eq!(entry.kind, Kind::Login);
            assert_eq!(get(entry, "title"), Some("npm"), "{text}");
            assert_eq!(get(entry, "website"), Some("https://npmjs.com"));
            assert_eq!(get(entry, "user"), Some("sam"));
            assert_eq!(get(entry, "password"), Some("pw"));
            assert_eq!(get(entry, "code"), Some("otpauth://totp/x?secret=JBSWY3DP"));
            assert_eq!(get(entry, "note"), Some("hi"));
        }
        let chrome =
            table("name,url,username,password,note\ngithub.com,https://github.com/,sam,pw,\n");
        assert_eq!(chrome.unwrap().entries.len(), 1);
    }

    #[test]
    fn nothing_that_a_table_has_gets_lost() {
        let import = table(
            "folder,favorite,type,name,notes,fields,login_uri,login_username,login_password,login_totp\n\
             Work,1,login,Mail,,PIN: 77,\"https://a.example,https://b.example\",sam,pw,steam://ABCDEFGH\n\
             ,,note,Door,the code is 5,,,,,\n\
             ,,login,Only a name,,,https://c.example,sam,,\n\
             ,,login,Nothing,,,https://d.example,,,\n",
        )
        .unwrap();
        let [mail, door, name] = import.entries.as_slice() else {
            panic!("{import:?}")
        };
        for (field, value) in [
            ("tag", "Work"),
            ("tag 2", "Favorite"),
            ("website", "https://a.example"),
            ("website 2", "https://b.example"),
            ("hidden/fields", "PIN: 77"),
            ("hidden/One-time code", "steam://ABCDEFGH"),
        ] {
            assert_eq!(get(mail, field), Some(value), "{field}");
        }
        assert!(
            import.remarks[0].starts_with("Mail: "),
            "{:?}",
            import.remarks
        );
        assert_eq!(
            (&door.kind, get(door, "note")),
            (&Kind::Note, Some("the code is 5"))
        );
        assert_eq!(get(name, "user"), Some("sam"));
        assert_eq!(import.left_out, ["Nothing has no password."]);
        let lastpass = "url,username,password,totp,extra,name,grouping,fav\nhttp://sn,,,,secret text,Safe,,0\n";
        let safe = &table(lastpass).unwrap().entries[0];
        assert_eq!((&safe.kind, safe.get("website")), (&Kind::Note, None));
    }

    /// One of them would otherwise change the other with each import.
    #[test]
    fn two_accounts_with_the_same_name_stay_two() {
        let text = "name,url,username,password\nx,https://x.example,sam,one\nx,https://x.example,sam,two\n";
        let import = table(text).unwrap();
        let from = |at: usize| import.entries[at].plain(field::FROM).to_owned();
        assert_eq!(from(1), format!("{} 2", from(0)));
    }

    #[test]
    fn what_isnt_whole_is_named() {
        assert!(table("").is_err());
        assert!(table("a,b\n1,2\n").is_err());
        let import = table("url,username,password\nx,sam,a,b\ny,sam,pw\nz,sam,\"open").unwrap();
        assert_eq!(import.entries.len(), 1);
        assert_eq!(
            import.left_out,
            [
                "Row 2 has more columns than the first one.",
                "Row 4: the file breaks off in it."
            ]
        );
    }
}
