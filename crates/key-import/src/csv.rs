//! The tables of Firefox, Chrome, 1Password, Bitwarden, KeePassXC and others. They have different names for the same
//! columns, and nothing else in common.

use crate::found::{Found, Import};
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

/// The columns that Doma knows, by the names that the programs give them.
const COLUMNS: &[(&str, &[&str])] = &[
    ("title", &["title", "name", "account"]),
    (
        "website",
        &[
            "url",
            "website",
            "login_uri",
            "web site",
            "urls",
            "location",
        ],
    ),
    (
        "user",
        &[
            "username",
            "login_username",
            "user name",
            "login",
            "user",
            "email",
        ],
    ),
    ("password", &["password", "login_password"]),
    (
        "code",
        &["otpauth", "login_totp", "totp", "otp", "one-time code"],
    ),
    ("note", &["notes", "note", "comments", "extra"]),
];

/// Reads a table. `Err` says in words why it can't be one with passwords.
pub fn table(text: &str) -> Result<Import, String> {
    let mut lines = rows(text.trim_start_matches('\u{feff}'));
    let Some(head) = lines.next() else {
        return Err("This file is empty.".into());
    };
    let head: Vec<String> = head.iter().map(|name| name.trim().to_lowercase()).collect();
    let column = |known: &[&str]| {
        let mut names = known.iter();
        names.find_map(|name| head.iter().position(|column| column == name))
    };
    let columns: Vec<(&str, usize)> = COLUMNS
        .iter()
        .filter_map(|(field, names)| Some((*field, column(names)?)))
        .collect();
    if !columns.iter().any(|(field, _)| *field == "password") {
        return Err("The first line of this file has no column for passwords.".into());
    }
    let (guid, realm) = (column(&["guid"]), column(&["httprealm"]));
    let (made, changed) = (column(&["timecreated"]), column(&["timepasswordchanged"]));
    let mut import = Import::default();
    for (number, row) in lines.enumerate() {
        if row.iter().all(|cell| cell.is_empty()) {
            continue;
        }
        let cell = |at: Option<usize>| {
            at.and_then(|at| row.get(at))
                .map_or("", |cell| cell.as_str())
        };
        if row.len() > head.len() {
            // A comma or a quotation mark that the other program hasn't marked. Taking a part of a password over would
            // be worse than none.
            import.left_out.push(format!(
                "Line {} has more columns than the first one.",
                number + 2
            ));
            continue;
        }
        let mut found = Found::new("login", String::new());
        for (field, at) in &columns {
            found.add(field, cell(Some(*at)));
        }
        // Firefox saves its own sign-in in the same table.
        if found.get("website") == Some("chrome://FirefoxAccounts") || !found.has("password") {
            if !found.has("password") {
                let what = found
                    .get("title")
                    .or(found.get("website"))
                    .unwrap_or("Line");
                import
                    .left_out
                    .push(format!("{} has no password.", super::onepux::short(what)));
            }
            continue;
        }
        if !found.has("title") {
            let site = found.get("website").unwrap_or_default().to_owned();
            found.add("title", host(&site));
        }
        found.add("realm", cell(realm));
        // Firefox counts in milliseconds.
        let time = |at| cell(at).parse::<u64>().unwrap_or(0) / 1000;
        (found.made, found.changed) = (time(made), time(changed));
        found.from = match cell(guid) {
            "" => {
                let mut hash = Sha256::new();
                for field in ["title", "website", "user"] {
                    hash.update(found.get(field).unwrap_or_default().as_bytes());
                    hash.update([0]);
                }
                format!("table:{}", hex::encode(&hash.finalize()[..16]))
            }
            guid => format!("firefox:{guid}"),
        };
        import.found.push(found);
    }
    Ok(import)
}

/// `github.com` of `https://github.com/login`.
fn host(address: &str) -> &str {
    let rest = address.split_once("://").map_or(address, |(_, rest)| rest);
    let host = rest.split(['/', '?', '#']).next().unwrap_or(rest);
    host.strip_prefix("www.").unwrap_or(host)
}

/// The lines of a table as RFC 4180 has them. A cell in quotation marks can have line breaks.
fn rows(text: &str) -> impl Iterator<Item = Vec<Zeroizing<String>>> + '_ {
    let mut rest = text;
    std::iter::from_fn(move || {
        if rest.is_empty() {
            return None;
        }
        let mut row = Vec::new();
        loop {
            let mut cell = Zeroizing::new(String::new());
            if let Some(quoted) = rest.strip_prefix('"') {
                rest = quoted;
                loop {
                    let end = rest.find('"').unwrap_or(rest.len());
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
            let end = rest.find([',', '\n']).unwrap_or(rest.len());
            cell.push_str(rest[..end].trim_end_matches('\r'));
            let stop = rest[end..].chars().next();
            rest = rest.get(end + 1..).unwrap_or_default();
            row.push(cell);
            if stop != Some(',') {
                return Some(row);
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What Firefox 140 writes with **Export Passwords…**.
    const FIREFOX: &str = "\"url\",\"username\",\"password\",\"httpRealm\",\"formActionOrigin\",\"guid\",\"timeCreated\",\"timeLastUsed\",\"timePasswordChanged\"\r\n\
        \"https://github.com\",\"sam\",\"a,\"\"b\"\"\nc\",,\"https://github.com\",\"{11111111-2222-3333-4444-555555555555}\",\"1700000000000\",\"1700000005000\",\"1710000000000\"\r\n\
        \"https://router.example\",\"\",\"x\",\"Router\",,\"{2}\",\"1\",\"1\",\"1\"\r\n";

    #[test]
    fn firefox() {
        let import = table(FIREFOX).unwrap();
        assert!(import.left_out.is_empty());
        let [github, router] = import.found.as_slice() else {
            panic!("{import:?}")
        };
        assert_eq!(github.get("title"), Some("github.com"));
        assert_eq!(github.get("password"), Some("a,\"b\"\nc"));
        assert_eq!(github.changed, 1_710_000_000);
        assert_eq!(
            github.from,
            "firefox:{11111111-2222-3333-4444-555555555555}"
        );
        assert_eq!(router.get("realm"), Some("Router"));
        assert!(!router.has("user"));
    }

    #[test]
    fn others() {
        for text in [
            "Title,Url,Username,Password,OTPAuth,Favorite,Archived,Tags,Notes\nnpm,https://npmjs.com,sam,pw,otpauth://totp/x?secret=ABC,false,false,,hi\n",
            "folder,favorite,type,name,notes,fields,reprompt,login_uri,login_username,login_password,login_totp\n,,login,npm,hi,,0,https://npmjs.com,sam,pw,otpauth://totp/x?secret=ABC\n",
            "\"Group\",\"Title\",\"Username\",\"Password\",\"URL\",\"Notes\",\"TOTP\",\"Icon\",\"Last Modified\",\"Created\"\n\"Root\",\"npm\",\"sam\",\"pw\",\"https://npmjs.com\",\"hi\",\"otpauth://totp/x?secret=ABC\",\"0\",\"\",\"\"\n",
        ] {
            let import = table(text).unwrap();
            let found = &import.found[0];
            let get = |field| found.get(field);
            assert_eq!(get("title"), Some("npm"), "{text}");
            assert_eq!(get("website"), Some("https://npmjs.com"));
            assert_eq!(get("user"), Some("sam"));
            assert_eq!(get("password"), Some("pw"));
            assert_eq!(get("code"), Some("otpauth://totp/x?secret=ABC"));
            assert_eq!(get("note"), Some("hi"));
        }
        let chrome =
            table("name,url,username,password,note\ngithub.com,https://github.com/,sam,pw,\n");
        assert_eq!(chrome.unwrap().found.len(), 1);
    }

    #[test]
    fn what_isnt_whole_is_named() {
        assert!(table("").is_err());
        assert!(table("a,b\n1,2\n").is_err());
        let import = table("url,username,password\nx,sam,a,b\ny,sam,\nz,sam,\"open").unwrap();
        assert_eq!(import.found.len(), 1);
        assert_eq!(import.left_out.len(), 2, "{:?}", import.left_out);
    }
}
