//! Shows where an address leads, so that one that only looks like a known one can be told from it.

use doma_toolkit::RichText;

use crate::links;

/// The name of a computer, for the window about a paste.
#[derive(Debug, PartialEq)]
pub struct Host {
    /// As it was pasted, in small letters.
    pub name: String,
    /// As computers look it up, if that is written otherwise.
    pub code: Option<String>,
    /// Which one it could be mistaken for.
    pub like: Option<String>,
}

/// From where people often install something. Only used to say that a name isn't one of these.
const KNOWN: [&str; 41] = [
    "anthropic.com",
    "apple.com",
    "astral.sh",
    "brew.sh",
    "bun.sh",
    "claude.ai",
    "claude.com",
    "cloudflare.com",
    "debian.org",
    "deno.land",
    "docker.com",
    "example.com",
    "fedoraproject.org",
    "flathub.org",
    "get.k3s.io",
    "github.com",
    "github.io",
    "githubusercontent.com",
    "gitlab.com",
    "golang.org",
    "google.com",
    "googleapis.com",
    "kernel.org",
    "microsoft.com",
    "mozilla.org",
    "nixos.org",
    "nodejs.org",
    "nodesource.com",
    "npmjs.com",
    "ollama.com",
    "openai.com",
    "pnpm.io",
    "python.org",
    "python-poetry.org",
    "rust-lang.org",
    "rustup.rs",
    "starship.rs",
    "tailscale.com",
    "ubuntu.com",
    "visualstudio.com",
    "determinate.systems",
];

/// Letters of other alphabets, or with something small on them, that look like ours.
const ALIKE: [(char, &str); 21] = [
    ('a', "аαɑạ"),
    ('b', "ЬƄ"),
    ('c', "сϲᴄ"),
    ('d', "ԁɗ"),
    ('e', "еẹҽ"),
    ('g', "ɡց"),
    ('h', "һհ"),
    ('i', "іιıị"),
    ('j', "јϳ"),
    ('k', "кκ"),
    ('l', "ӏⅼḷ"),
    ('m', "мⅿṃ"),
    ('n', "ոпṇ"),
    ('o', "оοօọ"),
    ('p', "рρ"),
    ('r', "гᴦ"),
    ('s', "ѕṣ"),
    ('u', "υսụ"),
    ('v', "ѵνᴠ"),
    ('x', "хχ"),
    ('y', "уγỵ"),
];

fn ours(sign: char) -> Option<char> {
    match sign {
        'ԝ' | 'ա' => Some('w'),
        'т' | 'τ' => Some('t'),
        'ԛ' => Some('q'),
        'ᴢ' => Some('z'),
        _ => ALIKE
            .iter()
            .find(|(_, all)| all.contains(sign))
            .map(|(own, _)| *own),
    }
}

/// A name in which everything that looks alike is the same.
fn blurred(name: &str) -> String {
    let name = name
        .replace("rn", "m")
        .replace("vv", "w")
        .replace("cl", "d");
    let same = |sign| match sign {
        '0' => 'o',
        '1' | 'i' | '|' => 'l',
        '5' => 's',
        other => other,
    };
    name.chars().map(same).collect()
}

/// `None` without a name.
pub fn host(name: &str) -> Option<Host> {
    let name = name.trim_end_matches('.').to_lowercase();
    if name.is_empty() {
        return None;
    }
    let code = links::looked_up(&name);
    let latin: String = name
        .chars()
        .map(|sign| ours(sign).unwrap_or(sign))
        .collect();
    // All of it is ours then, but it wasn't before.
    let mut like = (latin.is_ascii() && !name.is_ascii()).then_some(latin);
    if like.is_none() && name.is_ascii() {
        like = known(&name);
    }
    Some(Host {
        code: (code != name).then_some(code),
        name,
        like,
    })
}

fn known(name: &str) -> Option<String> {
    let labels: Vec<&str> = name.split('.').collect();
    let find = |known: &&&str| {
        let count = known.split('.').count();
        let Some(front) = labels.len().checked_sub(count) else {
            return false;
        };
        let end = labels[front..].join(".");
        // `github.com.example.org` belongs to `example.org`.
        let is_front = name.contains(&format!("{known}.")) && !end.eq(**known);
        is_front || end != ***known && blurred(&end) == blurred(known)
    };
    KNOWN.iter().find(find).map(|known| known.to_string())
}

impl Host {
    /// With every letter marked that isn't one of ours, but looks so.
    pub fn marked(&self) -> RichText {
        let is_odd = |sign: char| self.like.is_some() && ours(sign).is_some();
        let mut text = RichText::new();
        for sign in self.name.chars() {
            let own = sign.to_string();
            text = match is_odd(sign) {
                true => text.odd(&own),
                false => text.plain(&own),
            };
        }
        match &self.code {
            Some(code) => text.plain(&format!(" ({code})")),
            None => text,
        }
    }

    /// Says that it is another one.
    pub fn warning(&self) -> Option<String> {
        let like = self.like.as_ref()?;
        let odd = self.name.chars().find(|sign| ours(*sign).is_some());
        Some(match odd {
            Some(odd) => format!("This isn’t {like}. The “{odd}” is a letter of another alphabet."),
            None => format!("This isn’t {like}. It only looks like it."),
        })
    }
}

trait Odd {
    fn odd(self, sign: &str) -> Self;
}

impl Odd for RichText {
    fn odd(self, sign: &str) -> RichText {
        use doma_toolkit::{Paint, Type};
        self.piece(sign, Some(Type::Strong), Some(Paint::No), true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_that_looks_like_another_one_says_so() {
        for (name, like) in [
            ("get.exarnple.com", Some("example.com")),
            ("raw.glthubusercontent.com", Some("githubusercontent.com")),
            ("g1thub.com", Some("github.com")),
            ("github.com.install.example", Some("github.com")),
            ("nix0s.org", Some("nixos.org")),
            ("github.com", None),
            ("raw.githubusercontent.com", None),
            ("get.example.com", None),
            ("mygithub.com", None),
            ("modern.example.org", None),
            ("localhost", None),
        ] {
            let own = host(name).unwrap();
            assert_eq!((own.like.as_deref(), own.code), (like, None), "{name}");
        }
        // With a Russian `а`, and a word that is all Russian.
        let own = host("get.exаmple.com").unwrap();
        assert_eq!(own.like.as_deref(), Some("get.example.com"));
        assert_eq!(own.code.as_deref(), Some("get.xn--exmple-4nf.com"));
        assert!(own.warning().unwrap().contains("“а”"));
        assert_eq!(
            host("аррӏе.com").unwrap().like.as_deref(),
            Some("apple.com")
        );
        // Other languages aren't a trick.
        for name in ["münchen.de", "日本語.jp", "пример.рф"] {
            let own = host(name).unwrap();
            assert!(own.like.is_none() && own.code.is_some(), "{own:?}");
        }
        assert_eq!(host(""), None);
    }
}
