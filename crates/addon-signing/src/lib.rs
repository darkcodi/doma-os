//! Has Mozilla sign the add-on of Doma Keys. The normal Firefox takes no other one.
//!
//! The way is that of [Mozilla's interface](https://mozilla.github.io/addons-server/topics/api/addons.html): upload the archive, wait until it
//! was looked at, make a version of it, wait until that is signed, and fetch the file. **Nobody has tried it with the real Mozilla,** because
//! that takes an account of the owner. The test has a made-up one.

use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as BASE64};
use doma_keys::Secret;
use hmac::{Hmac, KeyInit, Mac};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::io::{Cursor, Read, Write};
use std::path::Path;
use std::time::{Duration, Instant};

pub const SERVER: &str = "https://addons.mozilla.org";
/// The key of this add-on in Firefox. It stays forever.
pub const ADD_ON: &str = "keys@doma.os";
const ONLY_BY_POLICY: &str = "admin_install_only";
/// Of the signed file, and of an answer.
const LONGEST: u64 = 16 << 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum Channel {
    Enterprise,
    Unlisted,
}

impl Channel {
    fn name(self) -> &'static str {
        match self {
            Channel::Enterprise => "enterprise",
            Channel::Unlisted => "unlisted",
        }
    }
}

/// The archive for Firefox.
pub struct Packed {
    pub version: String,
    pub file: Vec<u8>,
}

/// Puts the folder of an add-on into an archive. The same files always make the same one, so everybody can compare what was signed.
pub fn pack(from: &Path, channel: Channel) -> Result<Packed> {
    let mut names = Vec::new();
    for entry in std::fs::read_dir(from).with_context(|| from.display().to_string())? {
        let entry = entry?;
        ensure!(
            entry.file_type()?.is_file(),
            "{} is no file",
            entry.path().display()
        );
        names.push(
            entry
                .file_name()
                .into_string()
                .ok()
                .context("an odd name")?,
        );
    }
    names.sort();
    let mut version = None;
    let mut all = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let how = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Stored)
        .last_modified_time(zip::DateTime::default())
        .unix_permissions(0o644);
    for name in names {
        let mut content = std::fs::read(from.join(&name))?;
        if name == "manifest.json" {
            let mut manifest: Value = serde_json::from_slice(&content)?;
            let gecko = &mut manifest["browser_specific_settings"]["gecko"];
            ensure!(
                gecko["id"] == json!(ADD_ON),
                "This isn't the add-on of Doma Keys."
            );
            // In one channel it has to be there, and in the other one it is a mistake.
            let own = gecko.as_object_mut().context("no object")?;
            match channel {
                Channel::Enterprise => own.insert(ONLY_BY_POLICY.into(), json!(true)),
                Channel::Unlisted => own.remove(ONLY_BY_POLICY),
            };
            version = manifest["version"].as_str().map(str::to_owned);
            content = serde_json::to_vec_pretty(&manifest)?;
        }
        all.start_file(name, how)?;
        all.write_all(&content)?;
    }
    let version = version.context("There is no manifest.json with a version.")?;
    let file = all.finish()?.into_inner();
    Ok(Packed { version, file })
}

/// `signed.json`, beside the signed file. Nix compares the checksum.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Signed {
    pub version: String,
    pub sha256: String,
}

/// The owner's account at Mozilla.
pub struct Key {
    pub issuer: String,
    pub secret: Secret,
}

impl Key {
    /// What stands in front of each request, good for one minute. Mozilla allows five.
    fn token(&self) -> Result<String> {
        let mut once = [0_u8; 16];
        rustix::rand::getrandom(&mut once, rustix::rand::GetRandomFlags::empty())?;
        let now = jiff::Timestamp::now().as_second();
        let part = |value: Value| BASE64.encode(value.to_string());
        let text = format!(
            "{}.{}",
            part(json!({ "alg": "HS256", "typ": "JWT" })),
            part(
                json!({ "iss": self.issuer, "jti": hex::encode(once), "iat": now, "exp": now + 60 })
            ),
        );
        let mut mac = Hmac::<Sha256>::new_from_slice(self.secret.reveal().as_bytes())?;
        mac.update(text.as_bytes());
        Ok(format!(
            "{text}.{}",
            BASE64.encode(mac.finalize().into_bytes())
        ))
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Waits {
    pub between: Duration,
    pub at_most: Duration,
}

pub struct Mozilla {
    server: String,
    key: Key,
    agent: ureq::Agent,
}

impl Mozilla {
    pub fn new(server: &str, key: Key) -> Mozilla {
        Mozilla {
            server: server.trim_end_matches('/').into(),
            key,
            agent: doma_download::agent(),
        }
    }

    fn api(&self, path: &str) -> String {
        format!("{}/api/v5/addons/{path}", self.server)
    }

    /// The answer with its number. Nothing in an error repeats what was sent.
    fn answer(&self, mut answer: ureq::http::Response<ureq::Body>) -> Result<(u16, Value)> {
        let status = answer.status().as_u16();
        let mut text = String::new();
        let body = answer.body_mut().as_reader();
        body.take(LONGEST).read_to_string(&mut text)?;
        Ok((status, serde_json::from_str(&text).unwrap_or(Value::Null)))
    }

    fn get(&self, path: &str) -> Result<(u16, Value)> {
        let asked = self.agent.get(self.api(path));
        let asked = asked.header("authorization", format!("JWT {}", self.key.token()?));
        self.answer(asked.call()?)
    }

    fn post(&self, path: &str, kind: &str, body: &[u8]) -> Result<(u16, Value)> {
        let asked = self.agent.post(self.api(path));
        let asked = asked.header("authorization", format!("JWT {}", self.key.token()?));
        self.answer(asked.header("content-type", kind).send(body)?)
    }

    fn post_json(&self, path: &str, value: &Value) -> Result<(u16, Value)> {
        self.post(path, "application/json", value.to_string().as_bytes())
    }

    fn upload(&self, packed: &Packed, channel: Channel) -> Result<String> {
        const END: &str = "doma-0b6d2f3c8e";
        let mut body = Vec::new();
        write!(
            body,
            "--{END}\r\ncontent-disposition: form-data; name=\"channel\"\r\n\r\n{}\r\n\
             --{END}\r\ncontent-disposition: form-data; name=\"upload\"; filename=\"keys.xpi\"\r\n\
             content-type: application/x-xpinstall\r\n\r\n",
            channel.name()
        )?;
        body.extend(&packed.file);
        write!(body, "\r\n--{END}--\r\n")?;
        let kind = format!("multipart/form-data; boundary={END}");
        let (status, answer) = self.post("upload/", &kind, &body)?;
        let number = answer["uuid"]
            .as_str()
            .filter(|_| status == 201 || status == 202);
        number.map(str::to_owned).with_context(|| {
            format!(
                "Mozilla didn't take the upload ({status}): {}",
                short(&answer)
            )
        })
    }

    /// A version of the add-on out of an upload. The first one of all makes the add-on itself. Returns the number of the version.
    fn make_version(&self, upload: &str, version: &str) -> Result<i64> {
        let place = format!("addon/{ADD_ON}/versions/");
        let (mut status, mut answer) = self.post_json(&place, &json!({ "upload": upload }))?;
        if status == 404 {
            let new = json!({ "version": { "upload": upload } });
            (status, answer) = self.post_json("addon/", &new)?;
            answer = match answer.get("version") {
                Some(version) => version.clone(),
                // Its name for one that isn't listed anywhere.
                None if answer["latest_unlisted_version"].is_object() => {
                    answer["latest_unlisted_version"].clone()
                }
                None => answer,
            };
        }
        // It was made of another upload: on the owner's other computer, or before a power cut took the note about it. Whether that one had
        // the same files is looked at in the end.
        if status == 409
            && let Ok(number) = self.find_version(version)
        {
            return Ok(number);
        }
        let number = answer["id"]
            .as_i64()
            .filter(|_| status == 201 || status == 200);
        number.with_context(|| {
            format!(
                "Mozilla made no version of it ({status}): {}",
                short(&answer)
            )
        })
    }

    /// The number of a version that is there already.
    fn find_version(&self, version: &str) -> Result<i64> {
        let (status, answer) = self.get(&format!("addon/{ADD_ON}/versions/v{version}/"))?;
        let number = answer["id"].as_i64().filter(|_| status == 200);
        number.with_context(|| {
            format!(
                "Mozilla has taken this upload and has no version {version} ({status}): {}",
                short(&answer)
            )
        })
    }

    fn fetch(&self, address: &str) -> Result<Vec<u8>> {
        // The key only goes to the server that it belongs to.
        let start = format!("{}/", self.server);
        ensure!(
            address.starts_with(&start),
            "Mozilla names a file on another server."
        );
        let asked = self.agent.get(address);
        let asked = asked.header("authorization", format!("JWT {}", self.key.token()?));
        let mut answer = asked.call()?;
        ensure!(
            answer.status().is_success(),
            "The signed file can't be fetched ({}).",
            answer.status()
        );
        let mut file = Vec::new();
        answer
            .body_mut()
            .as_reader()
            .take(LONGEST)
            .read_to_end(&mut file)?;
        Ok(file)
    }
}

/// The first part of what Mozilla says, for the terminal.
fn short(answer: &Value) -> String {
    let text = answer.to_string();
    text.chars().filter(|c| !c.is_control()).take(600).collect()
}

/// Asks again and again until there is an answer. A tool that somebody has started and that ends may do that.
fn until<T>(waits: Waits, mut ask: impl FnMut() -> Result<Option<T>>) -> Result<T> {
    let end = Instant::now() + waits.at_most;
    loop {
        if let Some(answer) = ask()? {
            return Ok(answer);
        }
        ensure!(
            Instant::now() < end,
            "Mozilla isn't done yet. It can take a day. Start this again later: it goes on with the same upload."
        );
        std::thread::sleep(waits.between);
    }
}

/// Everything after packing. In `to` are `keys.xpi` and `signed.json` afterwards, and `upload.json` as long as Mozilla isn't done.
pub fn sign(
    mozilla: &Mozilla,
    packed: &Packed,
    channel: Channel,
    to: &Path,
    waits: Waits,
) -> Result<Signed> {
    std::fs::create_dir_all(to)?;
    let read = |name: &str| -> Option<Value> {
        serde_json::from_slice(&std::fs::read(to.join(name)).ok()?).ok()
    };
    if let Some(before) = read("signed.json") {
        let before = before["version"].as_str().unwrap_or_default().to_owned();
        ensure!(
            is_newer(&packed.version, &before),
            "Version {before} is signed already. Firefox takes only a higher one, so change it in manifest.json first."
        );
    }
    let own = hex::encode(Sha256::digest(&packed.file));
    // One upload for each version: Mozilla takes the same number only once. So every step is written down before the next one.
    let keep = |going: Value| std::fs::write(to.join("upload.json"), going.to_string());
    let going = read("upload.json").filter(|going| going["file"] == json!(own));
    let number = match going.as_ref().and_then(|going| going["version"].as_i64()) {
        Some(number) => number,
        None => {
            let before = going.and_then(|going| going["upload"].as_str().map(str::to_owned));
            let upload = match before {
                Some(upload) => upload,
                None => {
                    let upload = mozilla.upload(packed, channel)?;
                    keep(json!({ "file": own, "upload": upload }))?;
                    upload
                }
            };
            let is_made = until(waits, || {
                let (status, answer) = mozilla.get(&format!("upload/{upload}/"))?;
                if status == 404 {
                    let _ = std::fs::remove_file(to.join("upload.json"));
                }
                ensure!(
                    status == 200,
                    "Mozilla has lost the upload ({status}): {}",
                    short(&answer)
                );
                if answer["processed"] != json!(true) {
                    return Ok(None);
                }
                ensure!(
                    answer["valid"] == json!(true),
                    "Mozilla found mistakes: {}",
                    short(&answer["validation"])
                );
                Ok(Some(answer["submitted"] == json!(true)))
            })?;
            // The computer can have gone off before the answer was here.
            let number = match is_made {
                true => mozilla.find_version(&packed.version)?,
                false => mozilla.make_version(&upload, &packed.version)?,
            };
            keep(json!({ "file": own, "upload": upload, "version": number }))?;
            number
        }
    };
    let (address, checksum) = until(waits, || {
        let (status, answer) = mozilla.get(&format!("addon/{ADD_ON}/versions/{number}/"))?;
        ensure!(
            status == 200,
            "Mozilla has lost the version ({status}): {}",
            short(&answer)
        );
        let file = &answer["file"];
        match file["status"].as_str() {
            Some("public") => {
                let address = file["url"]
                    .as_str()
                    .context("The signed file has no address.")?;
                Ok(Some((
                    address.to_owned(),
                    file["hash"].as_str().map(str::to_owned),
                )))
            }
            Some("disabled") => bail!("Mozilla said no: {}", short(&answer)),
            _ => Ok(None),
        }
    })?;
    let file = mozilla.fetch(&address)?;
    let sha256 = hex::encode(Sha256::digest(&file));
    if let Some(said) = checksum {
        ensure!(
            said == format!("sha256:{sha256}"),
            "The signed file has another checksum than Mozilla says."
        );
    }
    is_what_was_sent(packed, &file)?;
    let signed = Signed {
        version: packed.version.clone(),
        sha256,
    };
    std::fs::write(to.join("keys.xpi"), &file)?;
    let text = format!("{}\n", serde_json::to_string_pretty(&signed)?);
    std::fs::write(to.join("signed.json"), text)?;
    let _ = std::fs::remove_file(to.join("upload.json"));
    Ok(signed)
}

fn is_newer(version: &str, before: &str) -> bool {
    let parts = |text: &str| -> Vec<u32> {
        text.split('.')
            .map(|part| part.parse().unwrap_or(0))
            .collect()
    };
    let (mut own, mut other) = (parts(version), parts(before));
    let length = own.len().max(other.len());
    own.resize(length, 0);
    other.resize(length, 0);
    own > other
}

/// Mozilla puts its signature into the archive and changes nothing else. Whatever came back is what this folder has.
fn is_what_was_sent(packed: &Packed, file: &[u8]) -> Result<()> {
    let mut sent = zip::ZipArchive::new(Cursor::new(&packed.file))?;
    let mut came = zip::ZipArchive::new(Cursor::new(file)).context("What came isn't an add-on.")?;
    let names = came.file_names().map(|name| Ok(name?.into_owned()));
    let names = names.collect::<Result<Vec<String>>>()?;
    let is_signed = names
        .iter()
        .any(|name| name == "META-INF/mozilla.rsa" || name == "META-INF/cose.sig");
    ensure!(is_signed, "What came isn't signed.");
    let own: Vec<&String> = names
        .iter()
        .filter(|name| !name.starts_with("META-INF/"))
        .collect();
    ensure!(
        own.len() == sent.len(),
        "What Mozilla has signed has other files. If you have changed the add-on since its upload, give it a higher version."
    );
    for name in own {
        let mut both = [Vec::new(), Vec::new()];
        sent.by_name(name)?
            .take(LONGEST)
            .read_to_end(&mut both[0])?;
        came.by_name(name)?
            .take(LONGEST)
            .read_to_end(&mut both[1])?;
        // Mozilla writes it anew, with other spaces.
        let is_same = match name == "manifest.json" {
            true => {
                serde_json::from_slice::<Value>(&both[0])?
                    == serde_json::from_slice::<Value>(&both[1])?
            }
            false => both[0] == both[1],
        };
        ensure!(
            is_same,
            "What Mozilla has signed has another {name}. If you have changed the add-on since its upload, give it a higher version."
        );
    }
    Ok(())
}
