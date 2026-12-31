//! Tokens that say by their first letters what they are.

use crate::coding::{base62, bech32_is_right, crc32};
use crate::place::Place;
use crate::random::{is_example, is_random};
use crate::{Hit, Kind, Sure, names};

/// What the letters after the start may be.
#[derive(Clone, Copy)]
enum Of {
    /// Letters and digits.
    Word,
    /// Also `-` and `_`.
    Url,
    /// Also `.`
    Dotted,
    /// Also `+`, `/` and `=`.
    Base64,
    /// Capitals and digits.
    Capital,
    Hex,
}

impl Of {
    fn has(self, byte: u8) -> bool {
        match self {
            Of::Word => byte.is_ascii_alphanumeric(),
            Of::Url => byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'),
            Of::Dotted => byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'),
            Of::Base64 => {
                byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'/' | b'=' | b'-' | b'_')
            }
            Of::Capital => byte.is_ascii_uppercase() || byte.is_ascii_digit(),
            Of::Hex => matches!(byte, b'0'..=b'9' | b'a'..=b'f'),
        }
    }
}

/// What tells a real one from a made-up one, beyond its length.
#[derive(Clone, Copy)]
enum Check {
    /// It looks random.
    Random,
    /// There is a digit in it. It is too short to say more.
    Digit,
    /// The last six letters are a checksum of the others. GitHub and npm have it.
    Sum,
    /// The checksum of age.
    Age,
    /// This is somewhere in it.
    Has(&'static str),
    /// Letters at these places are dots, or whatever the second is.
    At(&'static [usize], u8),
    /// It belongs to a test account, and can do nothing.
    Test,
}

pub struct Shape {
    pub start: &'static str,
    kind: Kind,
    of: Of,
    /// How many letters come after the start, at least and at most.
    long: (usize, usize),
    check: Check,
}

const fn shape(
    start: &'static str,
    kind: Kind,
    of: Of,
    least: usize,
    most: usize,
    check: Check,
) -> Shape {
    Shape {
        start,
        kind,
        of,
        long: (least, most),
        check,
    }
}

use Check::{Age, At, Digit, Has, Random, Sum, Test};
use Of::{Base64, Capital, Dotted, Hex, Url, Word};

/// From the pages of those who make them. A new one is a line here.
pub static SHAPES: &[Shape] = &[
    shape("ghp_", Kind::GitHub, Word, 36, 36, Sum),
    shape("gho_", Kind::GitHub, Word, 36, 36, Sum),
    shape("ghu_", Kind::GitHub, Word, 36, 36, Sum),
    shape("ghs_", Kind::GitHub, Dotted, 36, 2000, Sum),
    shape("ghr_", Kind::GitHub, Word, 36, 80, Sum),
    shape("github_pat_", Kind::GitHub, Url, 82, 82, At(&[22], b'_')),
    shape("npm_", Kind::Npm, Word, 36, 36, Sum),
    shape("cio", Kind::CratesIo, Word, 32, 32, Random),
    shape("pypi-AgEIcHlwaS5vcmc", Kind::PyPi, Url, 50, 1000, Random),
    shape(
        "pypi-AgENdGVzdC5weXBpLm9yZw",
        Kind::PyPi,
        Url,
        50,
        1000,
        Test,
    ),
    shape("glpat-", Kind::GitLab, Dotted, 20, 300, Random),
    shape("gldt-", Kind::GitLab, Dotted, 20, 300, Random),
    shape("glrt-", Kind::GitLab, Dotted, 20, 300, Random),
    shape("glcbt-", Kind::GitLab, Dotted, 20, 300, Random),
    shape("glsoat-", Kind::GitLab, Dotted, 20, 300, Random),
    shape("gloas-", Kind::GitLab, Dotted, 60, 300, Random),
    shape("glagent-", Kind::GitLab, Dotted, 50, 300, Random),
    shape("glptt-", Kind::GitLab, Hex, 40, 40, Random),
    shape("dckr_pat_", Kind::Docker, Url, 27, 27, Random),
    shape("dckr_oat_", Kind::Docker, Url, 32, 32, Random),
    shape("AKIA", Kind::Aws, Capital, 16, 16, Digit),
    shape("ASIA", Kind::Aws, Capital, 16, 16, Digit),
    shape("ABSK", Kind::Aws, Base64, 109, 280, Random),
    shape("AIza", Kind::Google, Url, 35, 35, Random),
    shape("AQ.Ab8", Kind::Google, Url, 40, 100, Random),
    shape("GOCSPX-", Kind::Google, Url, 28, 28, Random),
    shape("ya29.", Kind::Google, Url, 40, 2000, Random),
    shape("1//0", Kind::Google, Url, 60, 200, Random),
    shape("xoxb-", Kind::Slack, Url, 40, 255, Random),
    shape("xoxp-", Kind::Slack, Url, 40, 255, Random),
    shape("xoxa-", Kind::Slack, Url, 40, 255, Random),
    shape("xoxr-", Kind::Slack, Url, 40, 255, Random),
    shape("xoxs-", Kind::Slack, Url, 40, 255, Random),
    shape("xoxc-", Kind::Slack, Url, 40, 255, Random),
    shape("xoxe-", Kind::Slack, Url, 40, 255, Random),
    shape("xoxe.xoxp-", Kind::Slack, Url, 40, 255, Random),
    shape("xapp-1-", Kind::Slack, Url, 40, 255, Random),
    shape(
        "hooks.slack.com/services/T",
        Kind::Slack,
        Base64,
        40,
        60,
        Random,
    ),
    shape("sk_live_", Kind::Stripe, Word, 24, 250, Random),
    shape("rk_live_", Kind::Stripe, Word, 24, 250, Random),
    shape("sk_test_", Kind::Stripe, Word, 24, 250, Test),
    shape("rk_test_", Kind::Stripe, Word, 24, 250, Test),
    shape("whsec_", Kind::Stripe, Base64, 32, 80, Random),
    shape("sk-", Kind::OpenAi, Word, 48, 48, Has("T3BlbkFJ")),
    shape("sk-proj-", Kind::OpenAi, Url, 40, 250, Random),
    shape("sk-svcacct-", Kind::OpenAi, Url, 40, 250, Random),
    shape("sk-admin-", Kind::OpenAi, Url, 40, 250, Random),
    shape("sk-ant-", Kind::Anthropic, Url, 80, 250, Random),
    shape(
        "sk-or-v1-",
        Kind::Other("OpenRouter key"),
        Hex,
        64,
        64,
        Random,
    ),
    shape("gsk_", Kind::Other("Groq key"), Word, 52, 52, Random),
    shape("xai-", Kind::Other("xAI key"), Word, 80, 80, Random),
    shape("pplx-", Kind::Other("Perplexity key"), Word, 48, 64, Random),
    shape(
        "hf_",
        Kind::Other("Hugging Face token"),
        Word,
        34,
        34,
        Random,
    ),
    shape("r8_", Kind::Other("Replicate token"), Word, 37, 37, Random),
    shape("AGE-SECRET-KEY-1", Kind::Age, Capital, 58, 58, Age),
    shape("AGE-SECRET-KEY-PQ-1", Kind::Age, Capital, 58, 70, Age),
    shape(
        "SG.",
        Kind::Other("SendGrid key"),
        Dotted,
        66,
        66,
        At(&[22], b'.'),
    ),
    shape("shpat_", Kind::Other("Shopify token"), Hex, 32, 32, Random),
    shape("shpss_", Kind::Other("Shopify token"), Hex, 32, 32, Random),
    shape("shpca_", Kind::Other("Shopify token"), Hex, 32, 32, Random),
    shape(
        "dop_v1_",
        Kind::Other("DigitalOcean token"),
        Hex,
        64,
        64,
        Random,
    ),
    shape(
        "doo_v1_",
        Kind::Other("DigitalOcean token"),
        Hex,
        64,
        64,
        Random,
    ),
    shape(
        "dor_v1_",
        Kind::Other("DigitalOcean token"),
        Hex,
        64,
        64,
        Random,
    ),
    shape("dp.pt.", Kind::Other("Doppler token"), Word, 40, 44, Random),
    shape("lin_api_", Kind::Other("Linear key"), Word, 40, 40, Random),
    shape("ntn_", Kind::Other("Notion token"), Word, 46, 46, Random),
    shape("figd_", Kind::Other("Figma token"), Url, 40, 45, Random),
    shape(
        "ATATT3xFfGF0",
        Kind::Other("Atlassian token"),
        Base64,
        100,
        250,
        Random,
    ),
    shape(
        "glsa_",
        Kind::Other("Grafana token"),
        Url,
        41,
        41,
        At(&[32], b'_'),
    ),
    shape(
        "glc_eyJ",
        Kind::Other("Grafana token"),
        Base64,
        60,
        400,
        Random,
    ),
    shape("hvs.", Kind::Other("Vault token"), Url, 24, 200, Random),
    shape("hvb.", Kind::Other("Vault token"), Url, 100, 300, Random),
    shape("dapi", Kind::Other("Databricks token"), Hex, 32, 32, Random),
    shape(
        "fm2_",
        Kind::Other("Fly.io token"),
        Base64,
        100,
        2000,
        Random,
    ),
    shape("HRKU-", Kind::Other("Heroku key"), Url, 36, 60, Random),
    shape(
        "rubygems_",
        Kind::Other("RubyGems key"),
        Hex,
        48,
        48,
        Random,
    ),
    shape("oy2", Kind::Other("NuGet key"), Word, 43, 43, Random),
    shape(
        "sntrys_",
        Kind::Other("Sentry token"),
        Base64,
        60,
        400,
        Random,
    ),
    shape("sntryu_", Kind::Other("Sentry token"), Hex, 64, 64, Random),
    shape(
        "NRAK-",
        Kind::Other("New Relic key"),
        Capital,
        27,
        27,
        Random,
    ),
    shape("PMAK-", Kind::Other("Postman key"), Url, 59, 59, Random),
    shape(
        "pscale_pw_",
        Kind::Other("PlanetScale password"),
        Url,
        32,
        64,
        Random,
    ),
    shape(
        "pscale_tkn_",
        Kind::Other("PlanetScale token"),
        Url,
        32,
        64,
        Random,
    ),
    shape("pul-", Kind::Other("Pulumi token"), Hex, 40, 40, Random),
    shape("sbp_", Kind::Other("Supabase token"), Hex, 40, 40, Random),
    shape(
        "sb_secret_",
        Kind::Other("Supabase key"),
        Url,
        31,
        60,
        Random,
    ),
    shape(
        "tskey-auth-",
        Kind::Other("Tailscale key"),
        Url,
        20,
        80,
        Random,
    ),
    shape(
        "tskey-api-",
        Kind::Other("Tailscale key"),
        Url,
        20,
        80,
        Random,
    ),
    shape(
        "tskey-client-",
        Kind::Other("Tailscale key"),
        Url,
        20,
        80,
        Random,
    ),
    shape(
        "ops_eyJ",
        Kind::Other("1Password token"),
        Base64,
        250,
        2000,
        Random,
    ),
    shape(
        "discord.com/api/webhooks/",
        Kind::Other("Discord address"),
        Base64,
        80,
        100,
        Random,
    ),
];

pub fn look(shape: &Shape, bytes: &[u8], at: usize, place: &Place) -> Option<Hit> {
    let body = at + shape.start.len();
    // The search is the same for `akia` and `AKIA`.
    if bytes[at..body] != *shape.start.as_bytes() || !begins_here(bytes, at) {
        return None;
    }
    let most = bytes.len().min(body + shape.long.1 + 1);
    let long = bytes[body..most]
        .iter()
        .take_while(|b| shape.of.has(**b))
        .count();
    // A full stop at the end belongs to the sentence.
    let end = body + long
        - bytes[body..body + long]
            .iter()
            .rev()
            .take_while(|b| **b == b'.')
            .count();
    let rest = &bytes[body..end];
    let next = bytes.get(body + long).copied().unwrap_or(b' ');
    if rest.len() < shape.long.0
        || long > shape.long.1
        || next.is_ascii_alphanumeric()
        || is_example(rest)
    {
        return None;
    }
    let is_test = place.test
        || place.tests_from.is_some_and(|from| from <= at)
        || names::is_for_test(bytes, at);
    let is_likely = |yes: bool| yes.then_some(if is_test { Sure::Unsure } else { Sure::Likely });
    let sure = match shape.check {
        Sum if rest.len() == 36 => {
            let (own, sum) = rest.split_at(30);
            match base62(crc32(own)) == sum {
                // Nobody gets that right by accident, so it is a real one, even in a test.
                true if is_test => Sure::Likely,
                true => Sure::Certain,
                false => Sure::Unsure,
            }
        }
        Age if !is_test && bech32_is_right(shape.start.trim_end_matches('1'), rest) => {
            Sure::Certain
        }
        Age => Sure::Unsure,
        Test => Sure::Unsure,
        Random | Sum => is_likely(is_random(rest))?,
        Digit => is_likely(rest.iter().any(u8::is_ascii_digit))?,
        Has(part) => is_likely(rest.windows(part.len()).any(|w| w == part.as_bytes()))?,
        At(places, what) => {
            is_likely(places.iter().all(|at| rest[*at] == what) && is_random(rest))?
        }
    };
    Some(Hit {
        kind: shape.kind,
        sure,
        locked: false,
        range: at..end,
        shape: true,
    })
}

/// Whether nothing before it belongs to the same word. `\n` in a string is a line break and not an `n`.
fn begins_here(bytes: &[u8], at: usize) -> bool {
    let before = |back: usize| at.checked_sub(back).map(|at| bytes[at]);
    match before(1) {
        Some(b) if b.is_ascii_alphanumeric() => {
            before(2) == Some(b'\\') && matches!(b, b'n' | b't' | b'r')
        }
        Some(b'_' | b'-' | b'.' | b'+') => false,
        _ => true,
    }
}
