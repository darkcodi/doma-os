//! `page FILE`: serves `page.html` on port 8000, and writes what it hears from the browser to a file, one line of JSON each.
//! For `nix/tests/third-party.nix`.

use serde_json::{Value, json};
use std::fs::{File, OpenOptions};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};

fn main() -> io::Result<()> {
    let path = std::env::args_os().nth(1);
    let path = path.ok_or_else(|| io::Error::other("page FILE"))?;
    let mut said = OpenOptions::new().create(true).append(true).open(path)?;
    for browser in TcpListener::bind(("127.0.0.1", 8000))?.incoming() {
        // A browser may open a line and never say anything.
        if let Err(error) = browser.and_then(|browser| answer(browser, &mut said)) {
            eprintln!("{error}");
        }
    }
    Ok(())
}

fn answer(browser: TcpStream, said: &mut File) -> io::Result<()> {
    browser.set_read_timeout(Some(std::time::Duration::from_secs(5)))?;
    let mut reader = BufReader::new(browser);
    let mut first = String::new();
    reader.read_line(&mut first)?;
    let (mut length, mut boundary) = (0, String::new());
    loop {
        let mut line = String::new();
        reader.read_line(&mut line)?;
        let Some((name, value)) = line.trim_end().split_once(": ") else {
            break;
        };
        match name.to_lowercase().as_str() {
            "content-length" => length = value.parse().unwrap_or(0),
            "content-type" => {
                let found = value.split_once("boundary=").map(|(_, found)| found);
                boundary = found.unwrap_or_default().trim_matches('"').into();
            }
            _ => {}
        }
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body)?;

    let mut words = first.split(' ');
    let (method, path) = (words.next(), words.next().unwrap_or_default());
    let mut say = |what: Value| writeln!(said, "{what}");
    // After an answer without a page, the browser stays on the one it has.
    let mut answer = ("204 No Content", "", "");
    match (method, path) {
        (Some("GET"), "/") => {
            answer = (
                "200 OK",
                "Content-Type: text/html\r\n",
                include_str!("page.html"),
            );
        }
        (Some("GET"), "/answer") => {
            let kind = "Content-Type: text/plain\r\n\
                        Content-Disposition: attachment; filename=\"answer.txt\"\r\n";
            answer = ("200 OK", kind, "Dear Amber\n");
        }
        (Some("GET"), "/light" | "/dark") => say(json!(["open", path[1..]]))?,
        (Some("POST"), "/typed" | "/chosen") => {
            let body = String::from_utf8_lossy(&body);
            let (file, content) = first_part(&body, &boundary).unwrap_or_default();
            say(match file {
                Some(name) => json!([path[1..], name, content]),
                None => json!([path[1..], content]),
            })?;
        }
        _ => answer.0 = "404 Not Found",
    }
    let (result, about, content) = answer;
    let length = content.len();
    write!(
        reader.get_mut(),
        "HTTP/1.1 {result}\r\n{about}Content-Length: {length}\r\nConnection: close\r\n\r\n{content}"
    )
}

/// What is in the first field of a form: the name of a file, and the content.
fn first_part<'a>(body: &'a str, boundary: &str) -> Option<(Option<&'a str>, &'a str)> {
    let part = body.split(&format!("--{boundary}")).nth(1)?;
    let (about, content) = part.split_once("\r\n\r\n")?;
    let name = about.split_once("filename=\"");
    let name = name.and_then(|(_, rest)| rest.split_once('"'));
    Some((name.map(|(name, _)| name), content.strip_suffix("\r\n")?))
}
