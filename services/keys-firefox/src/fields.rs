//! What the fields of a page are for. The add-on only describes them.

use serde::Deserialize;

/// As the page has it, so none of it is true just because it says so. Only `seen` is the add-on's own word.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Field {
    pub r#type: String,
    pub autocomplete: String,
    pub name: String,
    pub id: String,
    pub label: String,
    pub filled: bool,
    pub seen: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum For {
    User,
    Password,
    NewPassword,
    Code,
    Other,
}

/// Words in the name, ID and label of a field, and what they stand for. The first that fits counts.
const WORDS: &[(For, &[&str])] = &[
    (
        For::Other,
        &[
            "search",
            "coupon",
            "captcha",
            "zip",
            "city",
            "street",
            "firstname",
            "lastname",
            "first name",
            "last name",
        ],
    ),
    (
        For::Code,
        &[
            "otp",
            "totp",
            "2fa",
            "mfa",
            "onetime",
            "one-time",
            "one time",
            "verification code",
            "authenticator",
            "security code",
        ],
    ),
    (
        For::User,
        &[
            "user",
            "login",
            "email",
            "e-mail",
            "account",
            "identifier",
            "signin",
            "sign-in",
            "benutzer",
            "anmelde",
            "phone",
            "username",
            "acct",
        ],
    ),
];

impl Field {
    /// What it is for, by itself.
    pub fn is_for(&self) -> For {
        let words: Vec<&str> = self.autocomplete.split_ascii_whitespace().collect();
        let says = |word| {
            words
                .iter()
                .any(|one: &&str| one.eq_ignore_ascii_case(word))
        };
        if says("one-time-code") {
            return For::Code;
        }
        if self.r#type == "password" {
            return if says("new-password") {
                For::NewPassword
            } else {
                For::Password
            };
        }
        if says("username") || says("webauthn") {
            return For::User;
        }
        let all = format!("{} {} {}", self.name, self.id, self.label).to_lowercase();
        let found = WORDS
            .iter()
            .find(|(_, words)| words.iter().any(|word| all.contains(word)));
        match found {
            Some((is, _)) => *is,
            None if says("email") || self.r#type == "email" => For::User,
            None => For::Other,
        }
    }
}

/// What each is for, seen together. Two empty passwords are a new one and the same again. The field before a password is the name.
pub fn sort(fields: &[Field]) -> Vec<For> {
    let mut all: Vec<For> = fields.iter().map(Field::is_for).collect();
    let passwords: Vec<usize> = (0..all.len())
        .filter(|at| matches!(all[*at], For::Password | For::NewPassword))
        .collect();
    if passwords.len() == 2 && passwords[1] == passwords[0] + 1 {
        passwords.iter().for_each(|at| all[*at] = For::NewPassword);
    } else if passwords.len() == 3 {
        passwords[1..]
            .iter()
            .for_each(|at| all[*at] = For::NewPassword);
    }
    if let [first, ..] = passwords[..]
        && !all.contains(&For::User)
        && first > 0
        && all[first - 1] == For::Other
    {
        all[first - 1] = For::User;
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    fn field(kind: &str, name: &str, autocomplete: &str) -> Field {
        Field {
            r#type: kind.into(),
            name: name.into(),
            autocomplete: autocomplete.into(),
            seen: true,
            ..Field::default()
        }
    }

    #[test]
    fn fields_are_told_apart() {
        for (fields, all) in [
            (
                vec![field("text", "x1", ""), field("password", "x2", "")],
                vec![For::User, For::Password],
            ),
            (
                vec![field("email", "identifier", "username webauthn")],
                vec![For::User],
            ),
            (
                vec![field("text", "q", ""), field("text", "search", "")],
                vec![For::Other, For::Other],
            ),
            (
                vec![
                    field("text", "login", "username"),
                    field("password", "a", "new-password"),
                    field("password", "b", "new-password"),
                ],
                vec![For::User, For::NewPassword, For::NewPassword],
            ),
            (
                vec![
                    field("password", "old", ""),
                    field("password", "new", ""),
                    field("password", "again", ""),
                ],
                vec![For::Password, For::NewPassword, For::NewPassword],
            ),
            (
                vec![field("text", "app_totp", "one-time-code")],
                vec![For::Code],
            ),
        ] {
            assert_eq!(sort(&fields), all, "{fields:?}");
        }
    }
}
