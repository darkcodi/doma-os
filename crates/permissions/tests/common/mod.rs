//! Short words for requests and lines.

// Every test file uses another part of this.
#![allow(dead_code)]

use doma_permissions::*;

pub const NOW: i64 = 1_800_000_000;

pub fn verdict(app: &App, request: &Request) -> Verdict {
    app.verdict(&Everywhere::default(), request)
}

pub fn site(name: &str) -> Request {
    Request::Internet {
        name: Some(name.into()),
        ip: None,
        port: Some(443),
    }
}

pub fn number(ip: &str) -> Request {
    Request::Internet {
        name: None,
        ip: Some(ip.parse().unwrap()),
        port: Some(443),
    }
}

pub fn device(name: Option<&str>, ip: Option<&str>) -> Request {
    Request::Home {
        name: name.map(Into::into),
        ip: ip.map(|ip| ip.parse().unwrap()),
        port: Some(631),
    }
}

pub fn read(path: &str) -> Request {
    Request::File {
        path: path.into(),
        is_folder: false,
        change: false,
    }
}

pub fn write(path: &str) -> Request {
    Request::File {
        path: path.into(),
        is_folder: false,
        change: true,
    }
}

pub fn program(program: &str, from: From) -> Request {
    Request::Program {
        program: program.into(),
        from,
        command: format!("{program} --version"),
    }
}

pub fn link(with: &str) -> Request {
    Request::Open {
        with: with.into(),
        name: with.to_uppercase(),
        target: "https://example.org/".into(),
    }
}

pub fn address(address: &str, allow: bool) -> Address {
    Address {
        address: address.into(),
        allow,
        last_used: None,
        until_closed: false,
    }
}

pub fn line(path: &str, may: May) -> FileRule {
    FileRule {
        path: path.into(),
        may,
        is_folder: true,
        last_used: None,
        until_closed: false,
    }
}

pub fn started(program: &str, from: From, answer: Option<Level>) -> Program {
    Program {
        program: program.into(),
        from,
        answer,
        last_started: None,
        until_closed: false,
    }
}

/// An app with these addresses and files.
pub fn with(addresses: &[(&str, bool)], files: &[(&str, May)]) -> App {
    App {
        app: "krita".into(),
        decided: true,
        addresses: addresses
            .iter()
            .map(|(a, allow)| address(a, *allow))
            .collect(),
        files: files.iter().map(|(path, may)| line(path, *may)).collect(),
        ..App::default()
    }
}

pub fn yes() -> Answer {
    Answer {
        allow: true,
        ..Answer::default()
    }
}

pub fn no() -> Answer {
    Answer::default()
}
