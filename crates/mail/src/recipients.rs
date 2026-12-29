//! Only the two visible address fields can add people to a reply. Never
//! propagate hidden recipients or copy a raw header from the original.
use crate::{Error, Message, Result};
use mail_parser::{HeaderName, Message as Parsed};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Recipients {
    pub to: String,
    pub cc: String,
}

fn address(s: &str) -> bool {
    s.len() <= 254
        && s.is_ascii()
        && !s.chars().any(|c| c.is_control() || c.is_whitespace())
        && !s.contains(['<', '>', ',', ';'])
        && s.parse::<lettre::Address>().is_ok()
}

fn field(mail: &Parsed<'_>, name: HeaderName<'_>) -> Result<String> {
    let mut fields = mail.header_values(name);
    let Some(value) = fields.next() else {
        return Ok(String::new());
    };
    if fields.next().is_some() {
        return Err(Error::Complex);
    }
    let mut values = Vec::new();
    for entry in value.as_address().ok_or(Error::Complex)?.iter() {
        let email = entry
            .address()
            .filter(|s| address(s))
            .ok_or(Error::Complex)?;
        if values.len() >= 500 {
            return Err(Error::Complex);
        }
        values.push(email);
    }
    Ok(values.join(", "))
}

impl Recipients {
    pub(crate) fn parse(mail: &Parsed<'_>) -> Result<Self> {
        Ok(Self {
            to: field(mail, HeaderName::To)?,
            cc: field(mail, HeaderName::Cc)?,
        })
    }

    /// Accept bare addresses separated by commas or semicolons. Normalize
    /// spaces before comparing to a copy read back from Gmail.
    pub fn checked(&self) -> Result<Self> {
        let mut seen = HashSet::new();
        let mut list = |text: &str| {
            let mut values = Vec::new();
            if !text.trim().is_empty() {
                for part in text.split([',', ';']) {
                    let email = part.trim();
                    if part.chars().any(char::is_control)
                        || !address(email)
                        || seen.len() >= 500
                        || !seen.insert(email.to_ascii_lowercase())
                    {
                        return Err(Error::Recipient);
                    }
                    values.push(email.to_string());
                }
            }
            Ok(values.join(", "))
        };
        let to = list(&self.to)?;
        if to.is_empty() {
            return Err(Error::Recipient);
        }
        Ok(Self {
            to,
            cc: list(&self.cc)?,
        })
    }
}

impl Message {
    pub fn recipients(&self, all: bool) -> Recipients {
        let mut result = Recipients {
            to: self.reply_to.clone(),
            cc: String::new(),
        };
        if all {
            let mut seen = HashSet::from([
                self.header.id.account.to_ascii_lowercase(),
                self.reply_to.to_ascii_lowercase(),
            ]);
            for (input, output) in [
                (&self.addresses.to, &mut result.to),
                (&self.addresses.cc, &mut result.cc),
            ] {
                for email in input.split(", ") {
                    if address(email) && seen.insert(email.to_ascii_lowercase()) {
                        if !output.is_empty() {
                            output.push_str(", ");
                        }
                        output.push_str(email);
                    }
                }
            }
        }
        result
    }
}
