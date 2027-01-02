//! Disposable certificate, exact redirect and account-free browser profile
//! shared by the offline browser test and the isolated network guest.
use anyhow::{Context, Result, ensure};
use std::{
    fs,
    io::{BufRead, BufReader, Read},
    net::{IpAddr, SocketAddr},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
};

pub struct Running(pub Child);
impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

pub struct Issuer {
    pub address: SocketAddr,
    pub responses: PathBuf,
    fingerprint: String,
    _server: Running,
}

impl Issuer {
    pub fn new(root: &Path, openssl: &Path, ip: IpAddr) -> Result<Self> {
        let key = Command::new(openssl)
            .current_dir(root)
            .args([
                "req",
                "-x509",
                "-newkey",
                "ec",
                "-pkeyopt",
                "ec_paramgen_curve:P-256",
                "-nodes",
                "-subj",
                &format!("/CN={ip}"),
                "-addext",
                &format!("subjectAltName=IP:{ip}"),
                "-keyout",
                "key",
                "-out",
                "cert",
                "-days",
                "1",
            ])
            .status()?;
        ensure!(key.success());
        let fingerprint = Command::new(openssl)
            .current_dir(root)
            .args(["x509", "-in", "cert", "-noout", "-fingerprint", "-sha256"])
            .output()?;
        ensure!(fingerprint.status.success());
        let fingerprint = String::from_utf8(fingerprint.stdout)?;
        let (_, fingerprint) = fingerprint
            .trim()
            .split_once('=')
            .context("certificate fingerprint")?;

        // OpenSSL serves a complete HTTP response for each exact request path,
        // including the query. Keep the key outside the response directory.
        let responses = root.join("issuer");
        fs::create_dir(&responses)?;
        let mut issuer = Running(
            Command::new(openssl)
                .current_dir(&responses)
                .args([
                    "s_server",
                    "-cert",
                    "../cert",
                    "-key",
                    "../key",
                    "-accept",
                    &SocketAddr::new(ip, 0).to_string(),
                    "-HTTP",
                    "-ign_eof",
                ])
                .stdout(Stdio::piped())
                .spawn()?,
        );
        let mut output = BufReader::new(issuer.0.stdout.take().unwrap());
        let address: SocketAddr = loop {
            let mut line = String::new();
            ensure!(
                output.read_line(&mut line)? > 0,
                "issuer stopped before listening"
            );
            if let Some(address) = line.trim().strip_prefix("ACCEPT ") {
                break address.parse()?;
            }
        };
        ensure!(address.ip() == ip);
        Ok(Self {
            address,
            responses,
            fingerprint: fingerprint.to_owned(),
            _server: issuer,
        })
    }

    pub fn request(&self, redirect: &str) -> Result<(url::Url, String)> {
        let address = self.address;
        let mut nonce = [0; 16];
        fs::File::open("/dev/urandom")?.read_exact(&mut nonce)?;
        let state = hex::encode(nonce);
        let mut start = url::Url::parse(&format!("https://{address}/authorize"))?;
        start
            .query_pairs_mut()
            .append_pair("redirect_uri", redirect)
            .append_pair("state", &state);
        let response = format!("?code=fixture&state={state}");
        let request = &start[url::Position::BeforePath..];
        fs::write(
            self.responses.join(&request[1..]),
            format!(
                "HTTP/1.1 302 Found\r\nLocation: {redirect}{response}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            ),
        )?;
        Ok((start, response))
    }

    pub fn profile(&self, profile: &Path, handler: &str) -> Result<()> {
        let address = self.address;
        let fingerprint = &self.fingerprint;
        fs::write(
            profile.join("cert_override.txt"),
            format!("{address}:\tOID.2.16.840.1.101.3.4.2.1\t{fingerprint}\tU\tAAAA\n"),
        )?;
        fs::write(
            profile.join("handlers.json"),
            serde_json::to_vec(
                &serde_json::json!({"defaultHandlersVersion":{},"mimeTypes":{},"schemes":{"claude":{"action":2,"ask":false,"handlers":[{"name":"Fixture","path":handler}]}}}),
            )?,
        )?;
        fs::write(
            profile.join("user.js"),
            r#"user_pref("browser.shell.checkDefaultBrowser", false);
user_pref("browser.startup.homepage_override.mstone", "ignore");
user_pref("browser.aboutwelcome.enabled", false);
user_pref("network.protocol-handler.external.claude", true);
user_pref("network.protocol-handler.prompt-without-user-activation", false);
user_pref("network.protocol-handler.prompt-from-external", false);
"#,
        )?;
        Ok(())
    }
}

pub fn desktop(home: &Path, app: &str, handler: &str) -> Result<()> {
    fs::create_dir_all(home.join(".local/share/applications"))?;
    fs::create_dir(home.join(".config"))?;
    fs::write(
        home.join(format!(".local/share/applications/{app}.desktop")),
        format!(
            "[Desktop Entry]\nType=Application\nName=Fixture\nExec={handler} %u\nMimeType=x-scheme-handler/claude;\n"
        ),
    )?;
    fs::write(
        home.join(".config/mimeapps.list"),
        format!("[Default Applications]\nx-scheme-handler/claude={app}.desktop;\n"),
    )?;
    Ok(())
}
