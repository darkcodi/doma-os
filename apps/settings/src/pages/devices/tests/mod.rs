//! The pages against systems that answer at once, late, never or with a refusal.

mod bluetooth;
mod displays;
mod system;
mod wifi;
mod wifi_page;

/// How a system behind a page answers.
#[derive(Debug, Clone, PartialEq)]
enum Mood {
    Prompt,
    /// Only once the test says so.
    Late,
    Refusing(&'static str),
    /// Takes every request and never says a word again.
    Silent,
}
