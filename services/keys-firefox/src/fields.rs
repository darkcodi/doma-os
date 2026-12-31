//! What the fields of a page are for. The add-on only describes them.

use doma_keys::firefox::Field;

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

/// Words for a password that is there already, in a form that changes it.
const OLD: &[&str] = &[
    "current",
    "existing",
    "oldp",
    "old_p",
    "old-p",
    "old p",
    "aktuelles",
    "altes",
];

/// What it is for, by itself.
fn is_for(field: &Field) -> For {
    let words: Vec<&str> = field.autocomplete.split_ascii_whitespace().collect();
    let says = |word| {
        words
            .iter()
            .any(|one: &&str| one.eq_ignore_ascii_case(word))
    };
    if says("one-time-code") {
        return For::Code;
    }
    if field.r#type == "password" {
        return if says("new-password") {
            For::NewPassword
        } else {
            For::Password
        };
    }
    if says("username") || says("webauthn") {
        return For::User;
    }
    let all = words_of(field);
    let found = WORDS
        .iter()
        .find(|(_, words)| words.iter().any(|word| all.contains(word)));
    match found {
        Some((is, _)) => *is,
        None if says("email") || field.r#type == "email" => For::User,
        None => For::Other,
    }
}

fn words_of(field: &Field) -> String {
    format!("{} {} {}", field.name, field.id, field.label).to_lowercase()
}

/// Whether this is the old password beside a new one.
fn is_old(first: &Field, second: &Field) -> bool {
    let says = |field: &Field, word| {
        let mut words = field.autocomplete.split_ascii_whitespace();
        words.any(|one| one.eq_ignore_ascii_case(word))
    };
    let words = words_of(first);
    says(first, "current-password")
        || !says(first, "new-password")
            && (says(second, "new-password") || OLD.iter().any(|word| words.contains(word)))
}

/// What each is for, seen together. Two passwords are a new one and the same again, unless the first one is the old one. The field before a
/// password is the name.
pub fn sort(fields: &[Field]) -> Vec<For> {
    let mut all: Vec<For> = fields.iter().map(is_for).collect();
    let passwords: Vec<usize> = (0..all.len())
        .filter(|at| matches!(all[*at], For::Password | For::NewPassword))
        .collect();
    if let [first, second] = passwords[..]
        && second == first + 1
    {
        if is_old(&fields[first], &fields[second]) {
            all[first] = For::Password;
        } else {
            all[first] = For::NewPassword;
        }
        all[second] = For::NewPassword;
    } else if passwords.len() == 3 {
        passwords[1..]
            .iter()
            .for_each(|at| all[*at] = For::NewPassword);
    }
    // A box for each digit of a code. Hardly anybody says what they are for.
    let mut at = 0;
    for part in fields.chunk_by(|one, next| one.most == 1 && next.most == 1) {
        if (4..=8).contains(&part.len()) {
            all[at..at + part.len()].fill(For::Code);
        }
        at += part.len();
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

    /// Many sites have a box for each digit of a code, and most of them say so nowhere.
    #[test]
    fn six_boxes_for_one_letter_each_are_a_code() {
        let one = |name: &str| Field {
            most: 1,
            ..field("tel", name, "")
        };
        let mut boxes: Vec<Field> = (1..=6).map(|at| one(&format!("d{at}"))).collect();
        assert_eq!(sort(&boxes), [For::Code; 6]);
        boxes.insert(0, field("text", "name", "username"));
        assert_eq!(sort(&boxes)[..2], [For::User, For::Code]);
        // The first letters of two names, and a middle one.
        assert_eq!(sort(&[one("a"), one("b"), one("c")]), [For::Other; 3]);
    }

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
            // To change a password. The old one is there already, and must not get the new one.
            (
                vec![
                    field("password", "a", "current-password"),
                    field("password", "b", "new-password"),
                ],
                vec![For::Password, For::NewPassword],
            ),
            (
                vec![
                    field("password", "old_password", ""),
                    field("password", "new_password", ""),
                ],
                vec![For::Password, For::NewPassword],
            ),
            (
                vec![
                    field("password", "pw", ""),
                    field("password", "pw2", "new-password"),
                ],
                vec![For::Password, For::NewPassword],
            ),
            // To make an account.
            (
                vec![field("password", "a", ""), field("password", "b", "")],
                vec![For::NewPassword, For::NewPassword],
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
