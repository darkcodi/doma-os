//! Who an app is, for the passwords that apps save. **It has to be the same name after an update, from the Start menu and in a terminal,**
//! or an app has to ask for its own password. A path in the Nix store is another one after each update, so it is never a part of this.
//!
//! It is no wall. Every program of the owner can start Chromium itself, or hear on the session bus what Chromium gets.

use doma_guard::Who;
use std::collections::BTreeMap;

/// The name under which something is saved.
///
/// 1. The ID of the app from its group, which the session manager makes: `app-doma-org.signal.Signal-4123.scope`.
/// 2. Without one, such as in a terminal: the name of the program or of the script, as the guard has it. For Python, Node and Electron
///    that is the script, because their own name says nothing.
pub fn name(who: &Who) -> String {
    let own = || who.programs.first().map(|program| program.name.as_str());
    let name = of_group(&who.unit).or_else(own).unwrap_or_default();
    name.to_lowercase()
}

/// `firefox`, from `app-doma-firefox-4123.scope`.
fn of_group(unit: &str) -> Option<&str> {
    let name = unit.strip_prefix("app-doma-")?.strip_suffix(".scope")?;
    let (name, number) = name.rsplit_once('-')?;
    let is_number = !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit());
    (is_number && !name.is_empty()).then_some(name)
}

/// Whether what oo7 had saved with these attributes was made by this app. Nobody has written down who made it, so only a name that fits gets
/// it without a question, and only once. Everybody else asks. What belongs to a part of Doma goes only to the real one.
pub fn fits(who: &Who, attributes: &BTreeMap<String, String>) -> bool {
    let said = ["application", "app_id", "service", "xdg:schema"];
    let Some(said) = said.iter().find_map(|name| attributes.get(*name)) else {
        return false;
    };
    if said.starts_with("doma-") || said.starts_with("os.doma") {
        return who.part == *said;
    }
    let name = name(who);
    // `Signal Safe Storage`, `gh:github.com`, `chrome_libsecret_os_crypt_password_v2`
    let first = words(said).next().unwrap_or_default().to_lowercase();
    first.len() > 1 && words(&name).any(|word| word == first)
}

fn words(text: &str) -> impl Iterator<Item = &str> {
    let parts = text.split(|c: char| !c.is_alphanumeric());
    parts.filter(|word| !word.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use doma_guard::Program;

    fn who(name: &str, unit: &str) -> Who {
        let program = Program {
            name: name.into(),
            ..Program::default()
        };
        Who {
            unit: unit.into(),
            programs: vec![program],
            ..Who::default()
        }
    }

    #[test]
    fn an_app_has_one_name_wherever_it_was_started() {
        assert_eq!(
            name(&who("chromium", "app-doma-chromium-4123.scope")),
            "chromium"
        );
        assert_eq!(name(&who("chromium", "session-2.scope")), "chromium");
        // Signal's program is called `electron`.
        let signal = who("electron", "app-doma-org.signal.Signal-77.scope");
        assert_eq!(name(&signal), "org.signal.signal");
        assert_eq!(name(&who("x", "app-doma-a-b.scope")), "x");
        assert_eq!(name(&Who::default()), "");
    }

    #[test]
    fn only_the_app_itself_gets_what_oo7_had() {
        let said = |name: &str, value: &str| BTreeMap::from([(name.to_owned(), value.to_owned())]);
        let chromium = said("application", "chromium");
        assert!(fits(&who("chromium", ""), &chromium));
        assert!(!fits(&who("curl", ""), &chromium));
        assert!(!fits(&who("python3", ""), &chromium));
        let signal = who("electron", "app-doma-signal-desktop-9.scope");
        assert!(fits(&signal, &said("application", "Signal")));
        assert!(fits(&who("gh", ""), &said("service", "gh:github.com")));
        assert!(!fits(&who("gh", ""), &said("account", "gh")));
        // A program that only calls itself like that isn't Mail.
        let mail = said("application", "doma-mail");
        assert!(!fits(&who("doma-mail", "app-doma-mail-1.scope"), &mail));
        let real = Who {
            part: "doma-mail".into(),
            ..who("doma-mail", "")
        };
        assert!(fits(&real, &mail));
    }
}
