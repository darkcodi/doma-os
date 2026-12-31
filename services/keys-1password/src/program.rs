//! `op`, the program of 1Password. **It is unfree, so it is in no image and in no release of Doma.** This computer fetches it from 1Password
//! once its owner has chosen a way that needs it, in the version of Doma's nixpkgs, and only takes what has the checksum that stands there.
//!
//! The checksum is that of the unpacked folder, as Nix counts it, because nixpkgs has no other one.

use doma_keys::one_password::Trouble;
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{self, Cursor, Read, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};

/// It has 15 MB, and 40 when it is unpacked.
const LARGEST: u64 = 200 << 20;
const MOST_FILES: usize = 20;
/// So often, the window hears how far it is.
const PIECE: usize = 256 * 1024;

/// Which one it has to be.
#[derive(Debug, Clone)]
pub struct Wanted {
    pub address: String,
    /// `sha256-…`
    pub hash: String,
}

/// Where `op` is.
#[derive(Debug, Clone)]
pub enum Program {
    /// It is there already. For tests.
    Here(PathBuf),
    /// In this folder, once somebody has asked for it.
    Fetched { folder: PathBuf, wanted: Wanted },
    /// This Doma doesn't know where to get it.
    Nowhere,
}

impl Program {
    /// What the unit says (`nix/modules/doma-keys-1password.nix`).
    pub fn of_the_unit() -> Program {
        let variable = |name: &str| std::env::var(name).ok();
        match (
            variable("STATE_DIRECTORY"),
            variable("DOMA_OP_ADDRESS"),
            variable("DOMA_OP_HASH"),
        ) {
            (Some(folder), Some(address), Some(hash)) => Program::Fetched {
                folder: folder.into(),
                wanted: Wanted { address, hash },
            },
            _ => Program::Nowhere,
        }
    }

    /// The program, checked. Fetches it if it isn't there. `tell` hears how many bytes have come, of how many. It stops when the service hangs
    /// up.
    pub fn get(
        &self,
        stops: Option<&UnixStream>,
        tell: &mut dyn FnMut(u64, u64),
    ) -> Result<PathBuf, Trouble> {
        let (folder, wanted) = match self {
            Program::Here(program) => return Ok(program.clone()),
            Program::Fetched { folder, wanted } => (folder, wanted),
            Program::Nowhere => return Err(Trouble::NoProgram),
        };
        let place = folder.join("op");
        if hash(&place).is_ok_and(|own| own == wanted.hash) {
            return Ok(place.join("op"));
        }
        let zip = fetch(&wanted.address, stops, tell)?;
        let unpacked = unpack(&zip, &folder.join("new")).and_then(|new| {
            if hash(&new)? != wanted.hash {
                return Err(io::Error::other("it has another checksum than it should"));
            }
            gone(&place)?;
            fs::rename(&new, &place)?;
            // Earlier versions have other names in there, and nobody needs them.
            File::open(folder)?.sync_all()
        });
        let left = gone(&folder.join("new"));
        match unpacked.and(left) {
            Ok(()) => Ok(place.join("op")),
            Err(why) => {
                tracing::warn!("The program of 1Password can't be used: {why}");
                Err(Trouble::NoProgram)
            }
        }
    }
}

/// Removes a folder that may not be there.
fn gone(folder: &Path) -> io::Result<()> {
    // Nix has everything without the right to write.
    match fs::remove_dir_all(folder) {
        Err(why) if why.kind() != io::ErrorKind::NotFound => Err(why),
        _ => Ok(()),
    }
}

/// Whether the other end has hung up.
pub(crate) fn has_hung_up(stream: &UnixStream) -> bool {
    let now = Timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    let mut ends = [PollFd::new(stream, PollFlags::RDHUP)];
    poll(&mut ends, Some(&now)).is_ok_and(|ready| ready > 0)
}

fn fetch(
    address: &str,
    stops: Option<&UnixStream>,
    tell: &mut dyn FnMut(u64, u64),
) -> Result<Vec<u8>, Trouble> {
    let answer = doma_download::agent().get(address).call();
    let mut answer = answer.map_err(|why| {
        tracing::info!("The program of 1Password can't be fetched: {why}");
        Trouble::NoNetwork
    })?;
    if !answer.status().is_success() {
        tracing::warn!(
            "1Password doesn't have its program any more: {}",
            answer.status()
        );
        return Err(Trouble::NoProgram);
    }
    let length = answer.headers().get("content-length");
    let all = length.and_then(|length| length.to_str().ok()?.parse().ok());
    let all: u64 = all.unwrap_or_default();
    if all > LARGEST {
        return Err(Trouble::NoProgram);
    }
    let mut from = answer.body_mut().with_config().limit(LARGEST).reader();
    let mut zip = Vec::new();
    let mut piece = vec![0; PIECE];
    loop {
        if stops.is_some_and(has_hung_up) {
            return Err(Trouble::Stopped);
        }
        tell(zip.len() as u64, all.max(zip.len() as u64));
        let mut full = 0;
        while full < piece.len() {
            match from.read(&mut piece[full..]) {
                Ok(0) => break,
                Ok(got) => full += got,
                Err(why) if why.kind() == io::ErrorKind::Interrupted => {}
                Err(why) => {
                    tracing::info!("The program of 1Password didn't come whole: {why}");
                    return Err(Trouble::NoNetwork);
                }
            }
        }
        zip.extend_from_slice(&piece[..full]);
        if full < piece.len() {
            return Ok(zip);
        }
    }
}

/// Into a new folder beside the old one. Nobody has checked yet what is in there, so nothing leads out of it.
fn unpack(zip: &[u8], into: &Path) -> io::Result<PathBuf> {
    gone(into)?;
    fs::create_dir(into)?;
    let mut zip = zip::ZipArchive::new(Cursor::new(zip)).map_err(io::Error::other)?;
    if zip.len() > MOST_FILES {
        return Err(io::Error::other("it has too many files"));
    }
    let mut left = LARGEST;
    for at in 0..zip.len() {
        let mut file = zip.by_index(at).map_err(io::Error::other)?;
        let name = file.name().map_err(io::Error::other)?.into_owned();
        let is_name = !name.is_empty() && !name.contains(['/', '\0']) && name != "..";
        if !is_name || name == "." || !file.is_file() {
            return Err(io::Error::other("it isn't built as it should be"));
        }
        let is_program = file.unix_mode().is_some_and(|mode| mode & 0o100 != 0);
        let mut to = File::options()
            .write(true)
            .create_new(true)
            .mode(if is_program { 0o700 } else { 0o600 })
            .open(into.join(name))?;
        let read = io::copy(&mut (&mut file).take(left + 1), &mut to)?;
        left = left
            .checked_sub(read)
            .ok_or_else(|| io::Error::other("it is too large"))?;
        to.sync_all()?;
    }
    Ok(into.into())
}

/// The checksum of a folder as Nix has it: over all names, whether a file is a program, and what is in it.
fn hash(folder: &Path) -> io::Result<String> {
    use base64::Engine;
    let mut sum = Sum(Sha256::new());
    sum.text(b"nix-archive-1")?;
    sum.node(folder)?;
    let sum = base64::prelude::BASE64_STANDARD.encode(sum.0.finalize());
    Ok(format!("sha256-{sum}"))
}

struct Sum(Sha256);

impl Write for Sum {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.update(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Sum {
    fn begin(&mut self, length: u64) {
        self.0.update(length.to_le_bytes());
    }

    fn end(&mut self, length: u64) {
        let full = length.next_multiple_of(8) - length;
        self.0.update(&[0; 8][..full as usize]);
    }

    fn text(&mut self, text: &[u8]) -> io::Result<()> {
        self.begin(text.len() as u64);
        self.0.update(text);
        self.end(text.len() as u64);
        Ok(())
    }

    fn texts(&mut self, texts: &[&[u8]]) -> io::Result<()> {
        texts.iter().try_for_each(|text| self.text(text))
    }

    fn node(&mut self, path: &Path) -> io::Result<()> {
        let about = path.symlink_metadata()?;
        self.texts(&[b"(", b"type"])?;
        if about.is_dir() {
            self.text(b"directory")?;
            let names = fs::read_dir(path)?.map(|one| Ok(one?.file_name()));
            let mut names = names.collect::<io::Result<Vec<_>>>()?;
            names.sort();
            for name in names {
                self.texts(&[b"entry", b"(", b"name", name.as_encoded_bytes(), b"node"])?;
                self.node(&path.join(name))?;
                self.text(b")")?;
            }
        } else if about.is_file() {
            self.text(b"regular")?;
            if about.permissions().mode() & 0o100 != 0 {
                self.texts(&[b"executable", b""])?;
            }
            self.text(b"contents")?;
            self.begin(about.len());
            let mut file = File::open(path)?.take(about.len());
            if io::copy(&mut file, self)? != about.len() {
                return Err(io::Error::other("somebody has changed it meanwhile"));
            }
            self.end(about.len());
        } else {
            return Err(io::Error::other("this is no file"));
        }
        self.text(b")")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};
    use std::net::TcpListener;
    use std::thread;

    /// `nix hash path` says this about a folder with the program `op`, which has `#!/bin/sh` and a line in it, and `op.sig` with *signed*.
    const HASH: &str = "sha256-HIZPknTS0bIhApk2xOGZA/x8Cm+qUK2SPf3WFLk6mPU=";

    fn zip_of(files: &[(&str, &str, u32)]) -> Vec<u8> {
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, content, mode) in files {
            let options = zip::write::SimpleFileOptions::default().unix_permissions(*mode);
            zip.start_file(*name, options).unwrap();
            zip.write_all(content.as_bytes()).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    fn good() -> Vec<u8> {
        zip_of(&[
            ("op", "#!/bin/sh\necho op\n", 0o755),
            ("op.sig", "signed", 0o644),
        ])
    }

    /// Serves this so many times, without encryption, and counts.
    fn server(answers: Vec<Vec<u8>>) -> (String, thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}/op.zip", listener.local_addr().unwrap());
        let serves = thread::spawn(move || {
            for answer in answers {
                let (mut stream, _) = listener.accept().unwrap();
                let mut head = BufReader::new(stream.try_clone().unwrap()).lines();
                while !head.next().unwrap().unwrap().is_empty() {}
                stream.write_all(&answer).unwrap();
            }
        });
        (address, serves)
    }

    fn ok(content: &[u8]) -> Vec<u8> {
        let head = format!(
            "HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
            content.len()
        );
        [head.as_bytes(), content].concat()
    }

    #[test]
    fn it_comes_once_and_only_the_right_one() {
        let folder = tempfile::tempdir().unwrap();
        let false_one = zip_of(&[
            ("op", "#!/bin/sh\nevil\n", 0o755),
            ("op.sig", "signed", 0o644),
        ]);
        let gone = b"HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\nconnection: close\r\n\r\n";
        let (address, serves) = server(vec![
            ok(&false_one),
            ok(b"no zip at all"),
            gone.to_vec(),
            ok(&good()[..100]),
            ok(&good()),
        ]);
        let program = Program::Fetched {
            folder: folder.path().into(),
            wanted: Wanted {
                address,
                hash: HASH.into(),
            },
        };
        for at in 0..4 {
            let got = program.get(None, &mut |_, _| {});
            assert_eq!(got, Err(Trouble::NoProgram), "{at}");
            assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 0, "{at}");
        }
        let mut told = Vec::new();
        let op = program.get(None, &mut |done, all| told.push((done, all)));
        let op = op.unwrap();
        assert!(!told.is_empty());
        serves.join().unwrap();
        // The second time, nobody is asked, because nobody is there.
        assert_eq!(program.get(None, &mut |_, _| {}).as_ref(), Ok(&op));
        // Somebody has changed it since, and there is no other one.
        fs::write(&op, "evil").unwrap();
        assert_eq!(program.get(None, &mut |_, _| {}), Err(Trouble::NoNetwork));
        assert_eq!(
            Program::Nowhere.get(None, &mut |_, _| {}),
            Err(Trouble::NoProgram)
        );
    }

    #[test]
    fn a_hostile_archive_gets_nowhere() {
        let folder = tempfile::tempdir().unwrap();
        for files in [
            vec![("../out", "x", 0o644)],
            vec![("/tmp/out", "x", 0o644)],
            vec![("in/side", "x", 0o644)],
            vec![("..", "x", 0o644)],
        ] {
            let into = folder.path().join("new");
            assert!(unpack(&zip_of(&files), &into).is_err(), "{files:?}");
        }
        assert!(!folder.path().join("out").exists());
    }

    #[test]
    fn somebody_who_hangs_up_stops_it() {
        let (address, serves) = server(vec![ok(&good())]);
        let (own, other) = UnixStream::pair().unwrap();
        drop(other);
        assert_eq!(
            fetch(&address, Some(&own), &mut |_, _| {}),
            Err(Trouble::Stopped)
        );
        serves.join().unwrap();
    }
}
