//! Which sort of file it is, by what is in it.

use crate::{Import, Question, Source, Trouble, Unread, csv, env, is_ssh_key, onepux, ssh_key};
use doma_keys::{Kind, NewEntry, field};
use std::io::{Read, Seek, SeekFrom};
use zeroize::Zeroizing;

/// Nobody has a longer table, `.env` or key. An export of 1Password can be larger, because the attached files are in it, too.
pub const LARGEST: u64 = 64 << 20;
/// With all of its values. Every entry is one file on its way to the other computer, and those have a limit.
const LARGEST_ENTRY: usize = 256 << 10;

/// Reads a file right here. [`crate::reader::read`] is the same in a program of its own, and the one for a window.
pub fn read_here(file: impl Read + Seek, question: &Question) -> Result<Import, Trouble> {
    let mut import = read_any(file, question)?;
    let size = |entry: &NewEntry| -> usize {
        let fields = entry.fields.iter().map(|(name, text)| (name, text));
        let earlier = entry.earlier.iter().map(|(name, text, _)| (name, text));
        let all = fields.chain(earlier);
        all.map(|(name, text)| name.len() + text.reveal().len())
            .sum()
    };
    let left_out = &mut import.left_out;
    import.entries.retain(|entry| {
        let fits = size(entry) <= LARGEST_ENTRY;
        if !fits {
            let title = crate::found::short(entry.plain(field::TITLE));
            left_out.push(format!("{title} is too large."));
        }
        fits
    });
    Ok(import)
}

fn read_any(mut file: impl Read + Seek, question: &Question) -> Result<Import, Trouble> {
    let mut first = [0; 4];
    let is_zip = file.read_exact(&mut first).is_ok() && first == *b"PK\x03\x04";
    let unread = |_| Trouble::Other("This file can't be read.".into());
    let length = file.seek(SeekFrom::End(0)).map_err(unread)?;
    file.seek(SeekFrom::Start(0)).map_err(unread)?;
    if is_zip {
        return Ok(onepux::onepux(std::io::BufReader::new(file))?);
    }
    if length > LARGEST {
        return Err(Trouble::Other(
            "This file is far too large for passwords.".into(),
        ));
    }
    let mut bytes = Zeroizing::new(Vec::with_capacity(length as usize + 1));
    let mut some = file.take(LARGEST);
    some.read_to_end(&mut bytes).map_err(unread)?;
    let text = std::str::from_utf8(&bytes)
        .ok()
        .filter(|text| !text.contains('\0'));
    let text =
        text.ok_or_else(|| Trouble::Other("Doma Keys can't read this kind of file.".into()))?;
    let text = text.trim_start_matches('\u{feff}');
    if text.trim().is_empty() {
        return Err(Trouble::Other("This file is empty.".into()));
    }
    if text.starts_with("PuTTY-User-Key-File") {
        return Err(Trouble::Other(
            "This key is from PuTTY. There, “Export OpenSSH key” writes a file that Doma Keys can read.".into(),
        ));
    }
    let is_env = question.name.starts_with(".env") || question.name.ends_with(".env");
    if is_env {
        let read = env::env(question, text);
        return match read.entries.is_empty() {
            true if !read.remarks.is_empty() => Err(Trouble::Other(
                "All values of this file are in Doma Keys already.".into(),
            )),
            true => Err(Trouble::Other("There are no values in this file.".into())),
            false => Ok(read),
        };
    }
    // A key can stand in the middle of something else, such as in the notes of a login. So a table goes first.
    let table = csv::table(text);
    let begins = text.trim_start().starts_with("-----BEGIN ");
    if (begins || table.is_err()) && is_ssh_key(text) {
        return key(text, question);
    }
    Ok(table?)
}

fn key(text: &str, question: &Question) -> Result<Import, Trouble> {
    let read = ssh_key(text, question.passphrase.as_ref()).map_err(|why| match why {
        Unread::Locked => Trouble::Locked,
        Unread::WrongPassphrase => Trouble::WrongPassphrase,
        why => Trouble::Other(why.to_string()),
    })?;
    let entry = NewEntry::new(Kind::SshKey, &crate::found::short(&question.name))
        .with(field::FROM, &read.origin())
        .with(field::PUBLIC_KEY, &read.public)
        .with(field::NOTE, &crate::found::short(&read.comment))
        .moved_from(&question.path)
        .with_secret(field::PRIVATE_KEY, read.file);
    Ok(Import {
        source: Source::SshKey,
        entries: vec![entry],
        ..Import::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn read(name: &str, text: &[u8]) -> Result<Import, Trouble> {
        let question = Question {
            name: name.into(),
            folder: "/home/sam/Projects/shop".into(),
            path: format!("~/Projects/shop/{name}"),
            passphrase: None,
        };
        read_here(Cursor::new(text.to_vec()), &question)
    }

    #[test]
    fn a_file_is_known_by_what_is_in_it() {
        let key = crate::ssh::tests::of_1password(&[3; 32]);
        for (name, text, source) in [
            (
                "x.csv",
                "\u{feff}url,username,password\na.example,sam,pw\n",
                Source::Table,
            ),
            (".env", "PORT=1\n", Source::Env),
            ("prod.env", "PORT=1\n", Source::Env),
            ("id_old", key.as_str(), Source::SshKey),
        ] {
            let read = read(name, text.as_bytes()).unwrap();
            assert_eq!((read.source, read.entries.len()), (source, 1), "{name}");
        }
        let own = &read("id_old", key.as_bytes()).unwrap().entries[0];
        assert_eq!(own.plain(field::TITLE), "id_old");
        assert_eq!(own.plain(field::WAS_IN), "~/Projects/shop/id_old");
        assert!(own.plain(field::FROM).starts_with("ssh:SHA256:"));
    }

    /// An app of GitHub has its private key in the `.env`, and somebody keeps one in the notes of a login.
    #[test]
    fn a_key_in_the_middle_of_a_file_isnt_the_whole_file() {
        let key = crate::ssh::tests::of_1password(&[3; 32]);
        let env = format!("PORT=1\nPEM=\"{key}\"\nTOKEN=abc\n");
        let own = read(".env", env.as_bytes()).unwrap();
        assert_eq!(own.source, Source::Env);
        let get = |name: &str| own.entries[0].get(name).map(|text| text.reveal());
        assert_eq!(get("env/TOKEN"), Some("abc"));
        assert_eq!(get("env/PEM"), Some(key.as_str()));
        let table = format!(
            "name,url,username,password,note\nServer,https://a.example,sam,pw,\"{key}\"\nShop,https://b.example,sam,pw 2,\n"
        );
        let own = read("a.csv", table.as_bytes()).unwrap();
        assert_eq!((own.source, own.entries.len()), (Source::Table, 2));
        // What `openssl pkcs12` writes in front of a key.
        let bag = format!(
            "Bag Attributes\n    friendlyName: sam\nKey Attributes: <No Attributes>\n{key}"
        );
        assert_eq!(
            read("id_old", bag.as_bytes()).unwrap().source,
            Source::SshKey
        );
    }

    #[test]
    fn an_entry_as_large_as_a_book_is_left_out() {
        let table = format!(
            "name,url,username,password,note\nsmall,https://a.example,sam,pw,\nlarge,https://b.example,sam,pw,{}\n",
            "x".repeat(300 << 10)
        );
        let read = read("a.csv", table.as_bytes()).unwrap();
        assert_eq!(read.entries.len(), 1);
        assert_eq!(read.left_out, ["large is too large."]);
    }

    #[test]
    fn what_nobody_knows_is_refused_in_a_sentence_without_a_part_of_it() {
        for (name, text) in [
            ("x.kdbx", &b"\x03\xd9\xa2\x9a\0\0"[..]),
            ("x.zip", b"PK\x03\x04hunter2"),
            ("x.csv", b""),
            ("x.txt", b"hunter2\nhunter3\n"),
            (".env", b"# hunter2\n"),
            ("latin1.csv", b"url,password\nx,hunter2\xfc\n"),
            ("key.ppk", b"PuTTY-User-Key-File-3: ssh-ed25519\nhunter2"),
        ] {
            let Err(Trouble::Other(why)) = read(name, text) else {
                panic!("{name}")
            };
            assert!(why.ends_with('.') && !why.contains("hunter"), "{why}");
        }
    }
}
