//! The download, from a server that doesn't always do what it should.

use doma_try::computer::Places;
use doma_try::fetch::{Failed, News, fetch};
use doma_try::image::Image;
use doma_try::stop::Stop;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};
use tempfile::TempDir;

/// How it treats one request after the other. The last one stays.
#[derive(Clone, Copy, PartialEq)]
enum Mood {
    Good,
    BreaksOff(usize),
    /// Sends one to another address, as GitHub does.
    Elsewhere,
    Lies,
}

struct Server {
    address: String,
    asked: Arc<Mutex<Vec<String>>>,
}

fn server(content: Vec<u8>, moods: &[Mood]) -> Server {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let asked = Arc::<Mutex<Vec<String>>>::default();
    let (own, notes, mut moods) = (address.clone(), asked.clone(), moods.to_vec());
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let mood = match moods.len() {
                1 => moods[0],
                _ => moods.remove(0),
            };
            let mut start = 0;
            let mut path = String::new();
            for line in BufReader::new(stream.try_clone().unwrap()).lines() {
                let line = line.unwrap();
                if path.is_empty() {
                    path = line.split(' ').nth(1).unwrap().into();
                }
                if let Some(range) = line.to_lowercase().strip_prefix("range: bytes=") {
                    start = range.trim_end_matches('-').parse().unwrap();
                }
                if line.is_empty() {
                    break;
                }
            }
            notes.lock().unwrap().push(format!("{path}@{start}"));
            let mut content = content.clone();
            if mood == Mood::Lies {
                *content.last_mut().unwrap() ^= 1;
            }
            let (size, body) = (content.len(), &content[start..]);
            let status = match (mood, start) {
                (Mood::Elsewhere, _) => format!("302 Found\r\nLocation: {own}/there/doma.iso"),
                (_, 0) => "200 OK".into(),
                _ => format!(
                    "206 Partial Content\r\nContent-Range: bytes {start}-{}/{size}",
                    size - 1
                ),
            };
            let body = if mood == Mood::Elsewhere { &[] } else { body };
            let length = body.len();
            let _ = write!(
                stream,
                "HTTP/1.1 {status}\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n"
            );
            let end = match mood {
                Mood::BreaksOff(after) => after.min(length),
                _ => length,
            };
            let _ = stream.write_all(&body[..end]);
        }
    });
    Server { address, asked }
}

struct Set {
    _folder: TempDir,
    places: Places,
    image: Image,
    content: Vec<u8>,
    server: Server,
}

fn set(moods: &[Mood]) -> Set {
    let content: Vec<u8> = (0..700_000_u32).flat_map(u32::to_le_bytes).collect();
    let folder = tempfile::tempdir().unwrap();
    let server = server(content.clone(), moods);
    let (_, sha256) = doma_download::hash(&content[..], |_| true)
        .unwrap()
        .unwrap();
    Set {
        places: Places {
            root: folder.path().into(),
            downloads: folder.path().join("downloads"),
            work: folder.path().into(),
        },
        image: Image {
            version: "0.2.3".into(),
            address: format!("{}/doma.iso", server.address),
            size: content.len() as u64,
            sha256,
        },
        content,
        server,
        _folder: folder,
    }
}

impl Set {
    fn fetch(&self) -> (Result<std::path::PathBuf, Failed>, Vec<News>) {
        let mut news = Vec::new();
        let done = fetch(&self.image, &self.places, &Stop::default(), &mut |one| {
            news.push(one)
        });
        (done, news)
    }
}

#[test]
fn a_connection_that_breaks_goes_on_where_it_was() {
    let set = set(&[
        Mood::Elsewhere,
        Mood::BreaksOff(1_000_000),
        Mood::Elsewhere,
        Mood::Good,
    ]);
    let other = set.places.downloads.join("doma-0.2.2.iso");
    fs::create_dir_all(&set.places.downloads).unwrap();
    fs::write(&other, "an older one").unwrap();
    let (done, news) = set.fetch();
    assert_eq!(fs::read(done.unwrap()).unwrap(), set.content);
    let asked = set.server.asked.lock().unwrap().clone();
    assert_eq!(asked[..2], ["/doma.iso@0", "/there/doma.iso@0"]);
    assert_eq!(asked[2..], ["/doma.iso@1000000", "/there/doma.iso@1000000"]);
    assert!(matches!(news[0], News::Arriving(first) if first.size == set.image.size));
    assert_eq!(news.last(), Some(&News::Checking));
    assert!(!other.exists(), "an image of another version stays");
}

#[test]
fn stopping_keeps_what_is_there() {
    let set = set(&[Mood::BreaksOff(1_000_000), Mood::Good]);
    let stop = Stop::default();
    let once = stop.clone();
    let done = fetch(&set.image, &set.places, &stop, &mut |_| once.now());
    assert_eq!(done, Err(Failed::Stopped));
    let part = set.places.downloads.join("doma-0.2.3.iso.part");
    let have = fs::metadata(&part).unwrap().len();
    assert!(have > 0 && have < set.image.size, "{have}");
    let (done, _) = set.fetch();
    assert_eq!(fs::read(done.unwrap()).unwrap(), set.content);
    let asked = set.server.asked.lock().unwrap().clone();
    assert!(asked.contains(&format!("/doma.iso@{have}")), "{asked:?}");
}

#[test]
fn another_file_than_the_right_one_is_never_taken() {
    let set = set(&[Mood::Lies]);
    let (done, _) = set.fetch();
    let Err(Failed::Because(why)) = done else {
        panic!("{done:?}");
    };
    assert!(why.contains("something else"), "{why}");
    assert!(!set.places.downloads.join("doma-0.2.3.iso").exists());
}

#[test]
fn a_disk_that_is_full_is_said_in_plain_words() {
    let set = set(&[Mood::Good]);
    fs::create_dir_all(&set.places.downloads).unwrap();
    // Whoever writes there hears that the disk is full.
    let part = set.places.downloads.join("doma-0.2.3.iso.part");
    std::os::unix::fs::symlink("/dev/full", part).unwrap();
    let (done, _) = set.fetch();
    let why = "There is no room left on the disk.";
    assert_eq!(done, Err(Failed::Because(why.into())));
}

#[test]
fn a_second_window_leaves_the_download_to_the_first() {
    let set = set(&[Mood::Good]);
    fs::create_dir_all(&set.places.downloads).unwrap();
    let part = set.places.downloads.join("doma-0.2.3.iso.part");
    let first = fs::File::create(&part).unwrap();
    first.lock().unwrap();
    let (done, _) = set.fetch();
    let Err(Failed::Because(why)) = done else {
        panic!("{done:?}");
    };
    assert!(why.contains("another window"), "{why}");
    drop(first);
    assert!(set.fetch().0.is_ok());
}
