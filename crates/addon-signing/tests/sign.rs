//! The whole way against a made-up Mozilla on this computer.

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as BASE64};
use doma_addon_signing::{Channel, Key, Mozilla, Packed, Signed, Waits, pack, sign};
use hmac::{Hmac, KeyInit, Mac};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::io::{BufRead, BufReader, Cursor, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

const SECRET: &str = "tell-nobody-9";

#[derive(Default)]
struct World {
    /// What was asked, in order: `POST upload/`.
    asked: Vec<String>,
    uploaded: Vec<u8>,
    uploads: usize,
    /// Which upload the version was made of, and its file.
    made_of: (usize, Vec<u8>),
    is_known: bool,
    /// How often it says that it isn't done with an upload.
    waits: usize,
    /// A person has to look at it first.
    signs_later: bool,
    finds_mistakes: bool,
    changes_a_file: bool,
    forgets_to_sign: bool,
    file_elsewhere: bool,
    /// The computer goes off right after the version is made.
    makes_a_version_and_hangs_up: bool,
    has_version: bool,
}

impl World {
    fn makes_version(&mut self) {
        self.has_version = true;
        self.made_of = (self.uploads, self.uploaded.clone());
    }
}

struct Fake {
    address: String,
    world: Arc<Mutex<World>>,
}

fn mozilla(world: World) -> Fake {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let world = Arc::new(Mutex::new(world));
    let (own, known) = (address.clone(), world.clone());
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            serve(stream, &own, &known);
        }
    });
    Fake { address, world }
}

fn is_allowed(header: &str) -> bool {
    let Some(token) = header.strip_prefix("JWT ") else {
        return false;
    };
    let Some((text, sum)) = token.rsplit_once('.') else {
        return false;
    };
    let mut mac = Hmac::<Sha256>::new_from_slice(SECRET.as_bytes()).unwrap();
    mac.update(text.as_bytes());
    let claims: Value =
        serde_json::from_slice(&BASE64.decode(text.split('.').nth(1).unwrap()).unwrap()).unwrap();
    let time = claims["exp"].as_i64().unwrap() - claims["iat"].as_i64().unwrap();
    mac.verify_slice(&BASE64.decode(sum).unwrap()).is_ok()
        && claims["iss"] == json!("user:1:2")
        && (1..=300).contains(&time)
}

fn serve(stream: TcpStream, own: &str, world: &Mutex<World>) {
    let mut lines = BufReader::new(stream.try_clone().unwrap());
    let mut first = String::new();
    lines.read_line(&mut first).unwrap();
    let (mut length, mut token) = (0, String::new());
    loop {
        let mut line = String::new();
        lines.read_line(&mut line).unwrap();
        let Some((name, value)) = line.trim().split_once(':') else {
            break;
        };
        match &name.to_ascii_lowercase()[..] {
            "content-length" => length = value.trim().parse().unwrap(),
            "authorization" => token = value.trim().into(),
            _ => {}
        }
    }
    let mut body = vec![0; length];
    lines.read_exact(&mut body).unwrap();
    let mut words = first.split_whitespace();
    let (method, path) = (words.next().unwrap(), words.next().unwrap());
    let path = path.trim_start_matches("/api/v5/addons/").to_owned();
    let mut world = world.lock().unwrap();
    world.asked.push(format!("{method} {path}"));
    let waits = world.waits > 0 && path == "upload/u-1/";
    if waits {
        world.waits -= 1;
    }
    let json = |status: u16, value: Value| (status, value.to_string().into_bytes());
    let version = json!({ "id": 5, "file": { "status": "unreviewed" } });
    let (status, answer) = match (method, &path[..]) {
        _ if !is_allowed(&token) => json(401, json!({ "detail": "no" })),
        ("POST", "upload/") => {
            let start = body
                .windows(4)
                .position(|part| part == b"PK\x03\x04")
                .unwrap();
            let end = body
                .windows(6)
                .rposition(|part| part == b"\r\n--do")
                .unwrap();
            assert!(String::from_utf8_lossy(&body[..start]).contains("\r\n\r\nenterprise\r\n"));
            world.uploaded = body[start..end].to_vec();
            world.uploads += 1;
            json(201, json!({ "uuid": "u-1", "processed": false }))
        }
        ("GET", "upload/u-1/") if waits => json(200, json!({ "processed": false })),
        ("GET", "upload/u-1/") => {
            let submitted = world.has_version && world.made_of.0 == world.uploads;
            let valid = !world.finds_mistakes;
            let validation = json!({ "messages": [{ "message": "This is wrong." }] });
            json(
                200,
                json!({ "processed": true, "valid": valid, "validation": validation, "submitted": submitted }),
            )
        }
        ("POST", "addon/keys@doma.os/versions/") if !world.is_known => json(404, json!({})),
        // It takes an upload and a number only once.
        ("POST", "addon/keys@doma.os/versions/") if world.has_version => {
            json(409, json!({ "version": ["Version 1.0 already exists."] }))
        }
        ("POST", "addon/keys@doma.os/versions/") => {
            world.makes_version();
            if world.makes_a_version_and_hangs_up {
                return;
            }
            json(201, version)
        }
        ("GET", "addon/keys@doma.os/versions/v1.0/") if world.has_version => json(200, version),
        ("POST", "addon/") => {
            world.is_known = true;
            world.makes_version();
            json(201, json!({ "id": 1, "version": version }))
        }
        ("GET", "addon/keys@doma.os/versions/5/") if world.signs_later => json(200, version),
        ("GET", "addon/keys@doma.os/versions/5/") => {
            let place = if world.file_elsewhere {
                "http://127.0.0.1:9"
            } else {
                own
            };
            let hash = format!("sha256:{}", hex::encode(Sha256::digest(signed(&world))));
            let file = json!({ "status": "public", "url": format!("{place}/file"), "hash": hash });
            json(200, json!({ "id": 5, "file": file }))
        }
        ("GET", "/file") => (200, signed(&world)),
        _ => json(404, json!({})),
    };
    let mut stream = stream;
    let head = format!(
        "HTTP/1.1 {status} x\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
        answer.len()
    );
    stream.write_all(head.as_bytes()).unwrap();
    stream.write_all(&answer).unwrap();
}

/// What Mozilla makes of the upload.
fn signed(world: &World) -> Vec<u8> {
    let mut from = zip::ZipArchive::new(Cursor::new(&world.made_of.1)).unwrap();
    let mut to = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let how = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Stored)
        .last_modified_time(zip::DateTime::default());
    for at in 0..from.len() {
        let mut file = from.by_index(at).unwrap();
        let name = file.name().unwrap().into_owned();
        let mut content = Vec::new();
        file.read_to_end(&mut content).unwrap();
        if world.changes_a_file && name == "page.js" {
            content.extend(b"// more");
        }
        to.start_file(name, how).unwrap();
        to.write_all(&content).unwrap();
    }
    if !world.forgets_to_sign {
        to.start_file("META-INF/mozilla.rsa", how).unwrap();
    }
    to.finish().unwrap().into_inner()
}

fn add_on(version: &str) -> tempfile::TempDir {
    let folder = tempfile::tempdir().unwrap();
    let manifest = json!({ "version": version, "browser_specific_settings": { "gecko": { "id": "keys@doma.os" } } });
    std::fs::write(folder.path().join("manifest.json"), manifest.to_string()).unwrap();
    std::fs::write(folder.path().join("page.js"), "let one;").unwrap();
    folder
}

fn packed(version: &str) -> Packed {
    pack(add_on(version).path(), Channel::Enterprise).unwrap()
}

fn signs(fake: &Fake, packed: &Packed, to: &Path, seconds: u64) -> Result<Signed, String> {
    let key = Key {
        issuer: "user:1:2".into(),
        secret: SECRET.into(),
    };
    let waits = Waits {
        between: Duration::from_millis(1),
        at_most: Duration::from_secs(seconds),
    };
    let done = sign(
        &Mozilla::new(&fake.address, key),
        packed,
        Channel::Enterprise,
        to,
        waits,
    );
    done.map_err(|why| {
        let why = format!("{why:#}");
        assert!(!why.contains(SECRET));
        why
    })
}

#[test]
fn a_new_add_on_comes_back_signed() {
    let fake = mozilla(World {
        waits: 3,
        ..World::default()
    });
    let to = tempfile::tempdir().unwrap();
    let done = signs(&fake, &packed("1.0"), to.path(), 20).unwrap();
    let file = std::fs::read(to.path().join("keys.xpi")).unwrap();
    assert_eq!(
        (done.version.as_str(), done.sha256),
        ("1.0", hex::encode(Sha256::digest(&file)))
    );
    let kept: Signed =
        serde_json::from_slice(&std::fs::read(to.path().join("signed.json")).unwrap()).unwrap();
    assert_eq!(kept.version, "1.0");
    assert!(!to.path().join("upload.json").exists());
    // The same version once more isn't uploaded, and the next one is a version of the same add-on.
    assert!(
        signs(&fake, &packed("1.0"), to.path(), 20)
            .unwrap_err()
            .contains("already")
    );
    fake.world.lock().unwrap().has_version = false;
    signs(&fake, &packed("1.1"), to.path(), 20).unwrap();
    let asked = &fake.world.lock().unwrap().asked;
    assert_eq!(asked.iter().filter(|one| *one == "POST addon/").count(), 1);
    assert_eq!(asked.iter().filter(|one| *one == "POST upload/").count(), 2);
}

/// Mozilla can take a day.
#[test]
fn it_goes_on_with_the_same_upload() {
    let fake = mozilla(World {
        is_known: true,
        signs_later: true,
        ..World::default()
    });
    let (to, packed) = (tempfile::tempdir().unwrap(), packed("2.0"));
    assert!(
        signs(&fake, &packed, to.path(), 0)
            .unwrap_err()
            .contains("later")
    );
    assert!(!to.path().join("keys.xpi").exists());
    fake.world.lock().unwrap().signs_later = false;
    signs(&fake, &packed, to.path(), 20).unwrap();
    let asked = &fake.world.lock().unwrap().asked;
    assert_eq!(
        asked.iter().filter(|one| *one == "POST upload/").count(),
        1,
        "{asked:?}"
    );
    assert!(to.path().join("keys.xpi").exists());
}

/// Before Mozilla has even looked at it, or right after it has made a version of it.
#[test]
fn it_goes_on_after_every_step() {
    let fake = mozilla(World {
        is_known: true,
        waits: 1,
        makes_a_version_and_hangs_up: true,
        ..World::default()
    });
    let (to, packed) = (tempfile::tempdir().unwrap(), packed("1.0"));
    let why = signs(&fake, &packed, to.path(), 0).unwrap_err();
    assert!(why.contains("same upload"), "{why}");
    signs(&fake, &packed, to.path(), 0).unwrap_err();
    assert!(fake.world.lock().unwrap().has_version);
    signs(&fake, &packed, to.path(), 20).unwrap();
    let asked = &fake.world.lock().unwrap().asked;
    let uploads = asked.iter().filter(|one| *one == "POST upload/").count();
    assert_eq!(uploads, 1, "{asked:?}");
    assert!(to.path().join("keys.xpi").exists() && !to.path().join("upload.json").exists());
}

/// `upload.json` is in no commit, so the laptop doesn't know what the PC has begun. A power cut can take it, too.
#[test]
fn a_version_from_another_upload_is_taken_if_it_has_the_same_files() {
    let fake = mozilla(World {
        is_known: true,
        signs_later: true,
        ..World::default()
    });
    let (pc, laptop) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    signs(&fake, &packed("1.0"), pc.path(), 0).unwrap_err();
    fake.world.lock().unwrap().signs_later = false;
    signs(&fake, &packed("1.0"), laptop.path(), 20).unwrap();
    assert!(laptop.path().join("keys.xpi").exists());

    // Somebody has changed the add-on meanwhile, and not its number.
    let changed = add_on("1.0");
    std::fs::write(changed.path().join("page.js"), "let two;").unwrap();
    let changed = pack(changed.path(), Channel::Enterprise).unwrap();
    let to = tempfile::tempdir().unwrap();
    let why = signs(&fake, &changed, to.path(), 20).unwrap_err();
    assert!(why.contains("higher version"), "{why}");
    assert!(!to.path().join("keys.xpi").exists());
}

#[test]
fn nothing_else_than_what_was_sent_is_kept() {
    for (world, says) in [
        (
            World {
                finds_mistakes: true,
                ..World::default()
            },
            "This is wrong.",
        ),
        (
            World {
                changes_a_file: true,
                ..World::default()
            },
            "another page.js",
        ),
        (
            World {
                forgets_to_sign: true,
                ..World::default()
            },
            "isn't signed",
        ),
        (
            World {
                file_elsewhere: true,
                ..World::default()
            },
            "another server",
        ),
    ] {
        let to = tempfile::tempdir().unwrap();
        let why = signs(&mozilla(world), &packed("1.0"), to.path(), 20).unwrap_err();
        assert!(why.contains(says), "{why}");
        assert!(!to.path().join("keys.xpi").exists());
    }
}

#[test]
fn the_same_files_make_the_same_archive() {
    let (one, other) = (packed("1.0"), packed("1.0"));
    assert!(one.file == other.file && one.version == "1.0");
    let manifest = |channel| {
        let file = pack(add_on("1.0").path(), channel).unwrap().file;
        let mut file = zip::ZipArchive::new(Cursor::new(file)).unwrap();
        let read: Value = serde_json::from_reader(file.by_name("manifest.json").unwrap()).unwrap();
        read["browser_specific_settings"]["gecko"]["admin_install_only"].clone()
    };
    assert_eq!(
        (manifest(Channel::Enterprise), manifest(Channel::Unlisted)),
        (json!(true), Value::Null)
    );
    // The real one.
    let own = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../services/keys-firefox/addon");
    let real = pack(&own, Channel::Enterprise).unwrap();
    assert!(real.file.len() < 1 << 20, "a room wouldn't take it");
}
