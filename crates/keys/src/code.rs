//! One-time codes that change every half a minute ([RFC 6238](https://www.rfc-editor.org/rfc/rfc6238)).

use crate::Secret;
use hmac::{Hmac, KeyInit, Mac};
use sha1::Sha1;
use sha2::{Sha256, Sha512};
use std::fmt::Write;
use zeroize::Zeroizing;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Hash {
    Sha1,
    Sha256,
    Sha512,
}

/// What the field `code` says, taken apart.
#[derive(Clone, PartialEq, Eq)]
pub struct Code {
    secret: Zeroizing<Vec<u8>>,
    hash: Hash,
    digits: u32,
    /// In seconds.
    period: u32,
}

impl std::fmt::Debug for Code {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Code({} digits, {} s)", self.digits, self.period)
    }
}

/// The code of this moment.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Digits {
    /// `492031`, without the gap that a window puts in the middle.
    pub digits: Secret,
    /// So many seconds it counts, this one included.
    pub left: u32,
    pub period: u32,
}

impl Code {
    /// Reads an address (`otpauth://totp/…?secret=…`), or only the secret as sites show it: `JBSW Y3DP EHPK 3PXP`. `Err` is a sentence
    /// for whoever has typed it.
    pub fn parse(text: &str) -> Result<Code, &'static str> {
        let text = text.trim();
        let mut code = Code {
            secret: Zeroizing::default(),
            hash: Hash::Sha1,
            digits: 6,
            period: 30,
        };
        let Some(rest) = strip(text, "otpauth://") else {
            code.secret = base32(text)?;
            return Ok(code);
        };
        let rest = strip(rest, "totp/").ok_or(
            "Doma Keys knows only codes that change with the time, and this is another kind.",
        )?;
        let (_, query) = rest.split_once('?').ok_or(NO_SECRET)?;
        const ODD: &str = "This code has settings that Doma Keys doesn't know.";
        for part in query.split('&') {
            let (name, value) = part.split_once('=').unwrap_or((part, ""));
            let number = || value.parse::<u32>().map_err(|_| ODD);
            match name.to_ascii_lowercase().as_str() {
                "secret" => code.secret = base32(&plain(value))?,
                "digits" => code.digits = number()?,
                "period" => code.period = number()?,
                "algorithm" => {
                    let name = value.to_ascii_uppercase().replace('-', "");
                    code.hash = match name.strip_prefix("HMAC").unwrap_or(&name) {
                        "SHA1" => Hash::Sha1,
                        "SHA256" => Hash::Sha256,
                        "SHA512" => Hash::Sha512,
                        _ => return Err(ODD),
                    }
                }
                // KeePassXC writes `encoder=steam`. A code of six digits would be a wrong one there.
                "encoder" => return Err(ODD),
                _ => {}
            }
        }
        if !(6..=8).contains(&code.digits) || !(5..=300).contains(&code.period) {
            return Err(ODD);
        }
        if code.secret.is_empty() {
            return Err(NO_SECRET);
        }
        Ok(code)
    }

    /// The same text for the same code, whether it was an address or only the secret. To compare two of them, and not to be read.
    pub fn to_compare(&self) -> Secret {
        let mut text = Zeroizing::new(String::with_capacity(self.secret.len() * 2 + 32));
        let _ = write!(text, "{:?} {} {} ", self.hash, self.digits, self.period);
        for byte in self.secret.iter() {
            let _ = write!(text, "{byte:02x}");
        }
        text.into()
    }

    /// `now` is in seconds since 1970.
    pub fn at(&self, now: u64) -> Digits {
        let period = u64::from(self.period);
        let counter = (now / period).to_be_bytes();
        let sum = match self.hash {
            Hash::Sha1 => sum::<Hmac<Sha1>>(&self.secret, &counter),
            Hash::Sha256 => sum::<Hmac<Sha256>>(&self.secret, &counter),
            Hash::Sha512 => sum::<Hmac<Sha512>>(&self.secret, &counter),
        };
        // The last byte says from where the four bytes come.
        let from = usize::from(sum[sum.len() - 1] & 15);
        let number = u32::from_be_bytes([
            sum[from] & 0x7f,
            sum[from + 1],
            sum[from + 2],
            sum[from + 3],
        ]);
        let mut digits = Zeroizing::new(String::with_capacity(8));
        let width = self.digits as usize;
        let _ = write!(digits, "{:0width$}", number % 10u32.pow(self.digits));
        Digits {
            digits: digits.into(),
            left: (period - now % period) as u32,
            period: self.period,
        }
    }
}

const NO_SECRET: &str = "There is no secret in this code.";

fn sum<M: Mac + KeyInit>(secret: &[u8], counter: &[u8]) -> Zeroizing<Vec<u8>> {
    let mut mac = <M as KeyInit>::new_from_slice(secret).expect("a key of any length will do");
    mac.update(counter);
    Zeroizing::new(mac.finalize().into_bytes().to_vec())
}

fn strip<'a>(text: &'a str, start: &str) -> Option<&'a str> {
    let head = text.get(..start.len())?;
    head.eq_ignore_ascii_case(start)
        .then(|| &text[start.len()..])
}

/// `%3D` is a `=` in an address, and `+` is a space.
fn plain(value: &str) -> Zeroizing<String> {
    let mut text = Zeroizing::new(String::with_capacity(value.len()));
    let mut rest = value;
    while let Some(letter) = rest.chars().next() {
        rest = &rest[letter.len_utf8()..];
        let code = (letter == '%').then(|| rest.get(..2)).flatten();
        match code.and_then(|code| u8::from_str_radix(code, 16).ok()) {
            Some(byte) => {
                text.push(char::from(byte));
                rest = &rest[2..];
            }
            None => text.push(if letter == '+' { ' ' } else { letter }),
        }
    }
    text
}

fn base32(text: &str) -> Result<Zeroizing<Vec<u8>>, &'static str> {
    let mut bytes = Zeroizing::new(Vec::with_capacity(text.len()));
    let (mut held, mut bits) = (0u32, 0);
    for letter in text.bytes() {
        let value = match letter.to_ascii_uppercase() {
            letter @ b'A'..=b'Z' => letter - b'A',
            digit @ b'2'..=b'7' => digit - b'2' + 26,
            // As sites show it, and what stands at the end or in an address.
            b' ' | b'-' | b'=' => continue,
            _ => return Err("A secret for codes has only letters and the digits 2 to 7."),
        };
        held = (held << 5) | u32::from(value);
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            bytes.push((held >> bits) as u8);
        }
    }
    if bytes.is_empty() {
        return Err(NO_SECRET);
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The examples of RFC 6238, appendix B.
    #[test]
    fn the_codes_are_those_of_the_standard() {
        // `12345678901234567890`, and as much more of it as the other two want.
        let short = "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ";
        let long = |bytes: usize| {
            let text: Vec<u8> = b"1234567890".iter().copied().cycle().take(bytes).collect();
            let mut code = Code::parse(short).unwrap();
            code.secret = Zeroizing::new(text);
            code.digits = 8;
            code
        };
        let (mut sha256, mut sha512) = (long(32), long(64));
        (sha256.hash, sha512.hash) = (Hash::Sha256, Hash::Sha512);
        for (now, one, two, three) in [
            (59, "94287082", "46119246", "90693936"),
            (1_111_111_109, "07081804", "68084774", "25091201"),
            (20_000_000_000, "65353130", "77737706", "47863826"),
        ] {
            assert_eq!(long(20).at(now).digits.reveal(), one);
            assert_eq!(sha256.at(now).digits.reveal(), two);
            assert_eq!(sha512.at(now).digits.reveal(), three);
        }
        let six = Code::parse(short).unwrap().at(59);
        assert_eq!((six.digits.reveal(), six.left), ("287082", 1));
    }

    #[test]
    fn it_reads_what_sites_show() {
        let plain = Code::parse("JBSW Y3DP EHPK 3PXP").unwrap();
        let address = "otpauth://totp/GitHub:sam?secret=jbswy3dpehpk3pxp&issuer=GitHub";
        assert_eq!(Code::parse(address), Ok(plain.clone()));
        // `====` at the end, as an address has it, and spaces in both ways.
        for address in [
            "otpauth://totp/x?secret=JBSWY3DPEHPK3PXP%3D%3D%3D%3D&algorithm=HmacSHA1",
            "otpauth://totp/x?secret=JBSW+Y3DP%20EHPK+3PXP&algorithm=SHA-1",
        ] {
            assert_eq!(Code::parse(address).as_ref(), Ok(&plain), "{address}");
        }
        let odd =
            Code::parse("otpauth://totp/x?secret=JBSWY3DP&digits=8&period=60&algorithm=SHA512");
        let odd = odd.unwrap();
        assert_eq!((odd.digits, odd.period, odd.hash), (8, 60, Hash::Sha512));
        for wrong in [
            "",
            "hello, world",
            "otpauth://hotp/x?secret=JBSWY3DP&counter=1",
            "otpauth://totp/x",
            "otpauth://totp/x?digits=6",
            "otpauth://totp/x?secret=JBSWY3DP&digits=40",
            "otpauth://totp/x?secret=JBSWY3DP&period=0",
            "otpauth://totp/x?secret=JBSWY3DP&algorithm=MD5",
            "otpauth://totp/x?secret=JBSWY3DP&encoder=steam",
            "otpauth://totp/x?secret=%zz%",
            "steam://JBSWY3DP",
        ] {
            assert!(Code::parse(wrong).is_err(), "{wrong}");
        }
    }
}
