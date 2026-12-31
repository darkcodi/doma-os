//! A made-up website, on this computer only: sign-in pages of odd kinds, and one that takes passkeys and checks them itself.
//!
//! It is also how the trial gets into a page: `remote.js` in each of them asks here what to do. **No program controls this Firefox,** because
//! Doma Keys gives such a one nothing.

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as BASE64};
use p256::ecdsa::{Signature, VerifyingKey, signature::Verifier};
use p256::pkcs8::DecodePublicKey;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

static KEYS: Mutex<Vec<(String, Vec<u8>)>> = Mutex::new(Vec::new());

/// The page that is there, what it should do next, and who waits for its answer.
#[derive(Default)]
struct Remote {
    page: String,
    /// Those before. One of them can still ask while Firefox leaves it.
    gone: Vec<String>,
    next: Option<(String, Sender<Value>)>,
    answers: Option<Sender<Value>>,
}

static REMOTE: Mutex<Remote> = Mutex::new(Remote {
    page: String::new(),
    gone: Vec::new(),
    next: None,
    answers: None,
});
static CHANGED: Condvar = Condvar::new();
static PORT: OnceLock<u16> = OnceLock::new();

/// Answers whoever holds the other end of this socket: lines with `js`, for the page that is there, or `after`, which waits until another page is
/// there than this one. The answer is `value` or `error`, and `page`.
pub fn control(socket: &Path) -> std::io::Result<()> {
    let _ = std::fs::remove_file(socket);
    let listener = UnixListener::bind(socket)?;
    for stream in listener.incoming().flatten() {
        std::thread::spawn(move || obey(stream));
    }
    Ok(())
}

fn obey(stream: UnixStream) -> Option<()> {
    let mut to = stream.try_clone().ok()?;
    for line in BufReader::new(stream).lines() {
        let asked: Value = serde_json::from_str(&line.ok()?).ok()?;
        let mut answer = match (asked["js"].as_str(), asked["after"].as_str()) {
            (Some(js), _) => {
                let answer: Receiver<Value> = {
                    let (tells, hears) = channel();
                    REMOTE.lock().unwrap().next = Some((js.into(), tells));
                    CHANGED.notify_all();
                    hears
                };
                let answer = answer.recv_timeout(Duration::from_secs(60));
                answer.unwrap_or_else(|_| json!({ "error": "the page doesn't answer" }))
            }
            (None, Some(before)) => {
                let end = Instant::now() + Duration::from_secs(60);
                let mut remote = REMOTE.lock().unwrap();
                while remote.page == before && Instant::now() < end {
                    remote = CHANGED
                        .wait_timeout(remote, Duration::from_secs(1))
                        .unwrap()
                        .0;
                }
                json!({})
            }
            _ => json!({}),
        };
        answer["page"] = json!(REMOTE.lock().unwrap().page);
        answer["port"] = json!(PORT.get());
        writeln!(to, "{answer}").ok()?;
    }
    Some(())
}

/// A page asks what to do. If another one comes meanwhile, this one is gone.
fn next(page: &str) -> Option<String> {
    let mut remote = REMOTE.lock().unwrap();
    if remote.gone.iter().any(|gone| gone == page) {
        return None;
    }
    if remote.page != page {
        let before = std::mem::replace(&mut remote.page, page.into());
        remote.gone.push(before);
    }
    CHANGED.notify_all();
    loop {
        if remote.page != page {
            return None;
        }
        if let Some((js, answers)) = remote.next.take() {
            remote.answers = Some(answers);
            return Some(json!({ "js": js }).to_string());
        }
        remote = CHANGED.wait(remote).unwrap();
    }
}

pub fn start() -> std::io::Result<u16> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let port = listener.local_addr()?.port();
    let _ = PORT.set(port);
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            std::thread::spawn(move || serve(stream, port));
        }
    });
    Ok(port)
}

fn serve(stream: TcpStream, port: u16) -> Option<()> {
    let mut lines = BufReader::new(stream.try_clone().ok()?);
    let mut first = String::new();
    lines.read_line(&mut first).ok()?;
    let mut length = 0;
    loop {
        let mut line = String::new();
        lines.read_line(&mut line).ok()?;
        if line.trim().is_empty() {
            break;
        }
        if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
            length = value.trim().parse().ok()?;
        }
    }
    let mut body = vec![0; length];
    lines.read_exact(&mut body).ok()?;
    let whole = first.split_whitespace().nth(1)?;
    let (path, query) = whole.split_once('?').unwrap_or((whole, ""));
    let path = path.trim_start_matches('/').to_owned();
    let (kind, answer) = match &path[..] {
        "register" | "signin" => {
            let result = serde_json::from_slice(&body)
                .ok()
                .and_then(|value| check(&path, &value, port));
            (
                "application/json",
                json!({ "ok": result.is_some() }).to_string(),
            )
        }
        "next" => ("application/json", next(query)?),
        "said" => {
            let answers = REMOTE.lock().unwrap().answers.take();
            let _ = answers?.send(serde_json::from_slice(&body).ok()?);
            ("text/plain", String::new())
        }
        "remote.js" => ("text/javascript", page("remote.js")),
        // No way out of the folder.
        name if name.contains(['/', '.']) => ("text/plain", String::new()),
        name => ("text/html", page(&format!("{name}.html"))),
    };
    let mut stream = stream;
    write!(stream, "HTTP/1.1 200 OK\r\ncontent-type: {kind}; charset=utf-8\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{answer}", answer.len()).ok()
}

fn page(name: &str) -> String {
    let file = crate::here().join("examples/pages").join(name);
    std::fs::read_to_string(file).unwrap_or_default()
}

/// What a site has to check, by the steps in the standard (7.1 and 7.2). Reads everything by itself, and shares nothing with
/// what made it.
fn check(what: &str, credential: &Value, port: u16) -> Option<()> {
    let response = &credential["response"];
    let bytes = |name: &str| BASE64.decode(response[name].as_str()?).ok();
    let client = bytes("clientDataJSON")?;
    let said: Value = serde_json::from_slice(&client).ok()?;
    let challenge = BASE64.encode((0..32).collect::<Vec<u8>>());
    let (origin, site) = match std::env::var_os("SHOP") {
        Some(_) => ("https://shop.example".to_owned(), "shop.example"),
        None => (format!("http://localhost:{port}"), "localhost"),
    };
    let is = |one: bool| one.then_some(());
    is(said["challenge"] == json!(challenge) && said["origin"] == json!(origin))?;
    let id = credential["id"].as_str()?.to_owned();
    let site = Sha256::digest(site);
    if what == "register" {
        is(said["type"] == json!("webauthn.create"))?;
        let attestation = bytes("attestationObject")?;
        // {"fmt": "none", "attStmt": {}, "authData": …}: the bytes at the end, after their length in one byte.
        let at = attestation
            .windows(9)
            .position(|part| part == b"\x68authData")?
            + 9;
        is(attestation[at] == 0x58 && attestation.len() == at + 2 + attestation[at + 1] as usize)?;
        let data = &attestation[at + 2..];
        is(data[..32] == site[..] && data[32] & 0x45 == 0x45)?;
        let length = u16::from_be_bytes([data[53], data[54]]) as usize;
        is(BASE64.encode(&data[55..55 + length]) == id)?;
        let cose = &data[55 + length..];
        is(cose.len() == 77)?;
        let point = [&[4], &cose[10..42], &cose[45..77]].concat();
        let key = VerifyingKey::from_sec1_bytes(&point).ok()?;
        is(VerifyingKey::from_public_key_der(&bytes("publicKey")?).ok()? == key)?;
        KEYS.lock().unwrap().push((id, point));
        return Some(());
    }
    is(said["type"] == json!("webauthn.get"))?;
    let data = bytes("authenticatorData")?;
    is(data.len() == 37 && data[..32] == site[..] && data[32] & 5 == 5)?;
    let keys = KEYS.lock().unwrap();
    let (_, point) = keys.iter().find(|(known, _)| *known == id)?;
    let signed = [&data[..], &Sha256::digest(&client)].concat();
    let signature = Signature::from_der(&bytes("signature")?).ok()?;
    VerifyingKey::from_sec1_bytes(point)
        .ok()?
        .verify(&signed, &signature)
        .ok()
}
