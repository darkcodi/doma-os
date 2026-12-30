//! Folder installations with a selected build server. Only the installed profile
//! service may open this exchange. It authenticates its peer and request. Here,
//! the helper independently evaluates the checked snapshot, chooses every store
//! path, checks every NAR and gives Nix a private cache for this import alone.
//! The server never supplies a URL, cache key, Nix argument or command.

use super::{Nix, Order, Plan, Progress, common, last_error, out_of};
use crate::error::{Error, Result};
use crate::finished::{Listed, Server};
use crate::places::Places;
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::os::fd::OwnedFd;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::net::UnixStream;

const MAX_LIST: u64 = 8 * 1024 * 1024;
const MAX_TOTAL: u64 = 16 * 1024 * 1024 * 1024;

fn retry(why: impl std::fmt::Display) -> Error {
    Error::build(format!(
        "Doma couldn't install the build server's programs. The running system is unchanged. Try again.\n\n{why}"
    ))
}

fn invalid() -> Error {
    retry("The build doesn't match the Doma folder or is incomplete.")
}

fn name(path: &Path) -> Result<&str> {
    path.file_name()
        .and_then(|s| s.to_str())
        .ok_or_else(invalid)
}

fn package(path: &Path) -> Result<&str> {
    name(path)?.get(33..).ok_or_else(invalid)
}

fn exact(places: &Places, path: &Path) -> Result<()> {
    // Also reject redundant separators, trailing slashes and '.'. These
    // paths become lines in narinfo files and arguments to the store.
    if places.in_store(path)?.as_os_str() != path.as_os_str() {
        return Err(invalid());
    }
    Ok(())
}

fn expected<'a>(places: &Places, listed: &'a Listed, platform: &str) -> Result<&'a Server> {
    let server = listed.server.as_ref().ok_or_else(|| {
        retry("This Doma folder doesn't support the build server. Check that both computers have compatible versions.")
    })?;
    if server.system != platform || server.outputs.is_empty() || server.outputs.len() > 512 {
        return Err(invalid());
    }
    let mut needed = BTreeSet::new();
    for (drv, path) in listed.needs() {
        exact(places, drv)?;
        exact(places, path)?;
        let part = package(path)?;
        if !part.starts_with("doma-")
            || part.ends_with(".drv")
            || package(drv)?.strip_suffix(".drv") != Some(part)
            || !needed.insert(path)
        {
            return Err(invalid());
        }
    }
    for path in &server.outputs {
        exact(places, path)?;
        if !needed.remove(path.as_path()) {
            return Err(invalid());
        }
    }
    if !needed.is_empty() {
        return Err(invalid());
    }
    Ok(server)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Info {
    nar_hash: String,
    nar_size: u64,
    references: Vec<PathBuf>,
}

type Paths = BTreeMap<PathBuf, Info>;

/// Produce narinfo ourselves. In particular there is no way for an input to
/// supply a URL, an extra line, an unrelated package or a signature.
async fn receive(
    mut wire: impl AsyncRead + Unpin,
    places: &Places,
    all: &Server,
    requested: &Server,
    cache: &Path,
) -> Result<Paths> {
    let length = wire.read_u64().await.map_err(retry)?;
    if length > MAX_LIST {
        return Err(invalid());
    }
    let mut bytes = vec![0; length as usize];
    wire.read_exact(&mut bytes).await.map_err(retry)?;
    let paths: Paths = serde_json::from_slice(&bytes).map_err(retry)?;
    if paths.len() != requested.outputs.len() {
        return Err(invalid());
    }
    for path in paths.keys() {
        exact(places, path)?;
    }
    let mut remaining = MAX_TOTAL - length - 8;
    let mut buffer = vec![0; 128 * 1024];
    for path in &requested.outputs {
        let info = paths.get(path).ok_or_else(invalid)?;
        let length = wire.read_u64().await.map_err(retry)?;
        if length == 0 || length != info.nar_size || length > remaining.saturating_sub(8) {
            return Err(invalid());
        }
        remaining -= length + 8;
        let mut refs = BTreeSet::new();
        for reference in &info.references {
            exact(places, reference)?;
            let part = package(reference)?;
            if part.ends_with(".drv")
                || (part.starts_with("doma-") && !all.outputs.contains(reference))
                || !refs.insert(name(reference)?)
            {
                return Err(invalid());
            }
        }
        let id = &name(path)?[..32];
        let mut file = tokio::fs::File::create_new(cache.join(format!("{id}.nar")))
            .await
            .map_err(retry)?;
        let mut left = length;
        let mut hash = Sha256::new();
        while left > 0 {
            let count = left.min(buffer.len() as u64) as usize;
            let bytes = &mut buffer[..count];
            wire.read_exact(bytes).await.map_err(retry)?;
            hash.update(&*bytes);
            file.write_all(bytes).await.map_err(retry)?;
            left -= count as u64;
        }
        file.flush().await.map_err(retry)?;
        let digest = hash.finalize();
        if info.nar_hash != format!("sha256-{}", STANDARD.encode(digest)) {
            return Err(invalid());
        }
        let hash = hex::encode(digest);
        let refs = refs.into_iter().collect::<Vec<_>>().join(" ");
        let entry = format!(
            "StorePath: {}\nURL: {id}.nar\nCompression: none\nFileHash: sha256:{hash}\nFileSize: {length}\nNarHash: sha256:{hash}\nNarSize: {length}\nReferences: {refs}\n",
            path.display()
        );
        crate::files::write_new(&cache.join(format!("{id}.narinfo")), entry.as_bytes())?;
    }
    if wire.read(&mut [0]).await.map_err(retry)? != 0 {
        return Err(invalid());
    }
    crate::files::write_new(&cache.join("nix-cache-info"), b"StoreDir: /nix/store\n")?;
    Ok(paths)
}

/// Only the small derivations that put together this machine's system. Any
/// other missing dependency needs a signed substitute or a new server recipe.
fn assembly(drv: &Path) -> Result<bool> {
    let part = package(drv)?.strip_suffix(".drv").ok_or_else(invalid)?;
    Ok(matches!(
        part,
        "activate"
            | "boot.json"
            | "closure-info"
            | "dbus-1"
            | "etc"
            | "greetd.toml"
            | "doma-app-set"
            | "doma-apps"
            | "doma-bus-directories"
            | "doma-splash-words"
            | "doma-units"
            | "doma-before-switch"
            | "doma-seen"
            | "doma-room-tools"
            | "doma-rooms"
            | "install-boot-loader"
            | "install-systemd-boot.sh"
            | "system-generators"
            | "system-path"
            | "system-shutdown"
            | "system-units"
            | "user-generators"
            | "user-units"
            | "menu.conf"
            | "vconsole.conf"
            | "doma-apps.conf"
            | "dry-activate"
            | "hosts"
            | "hwdb.bin"
            | "initrd-crypttab"
            | "initrd-hostname"
            | "pam.d"
            | "persistence-run-create-directories"
            | "set-environment"
            | "string-hosts"
            | "system.json"
            | "tmpfiles.d"
            | "users-groups.json"
    ) || [
        "etc-",
        "X-Restart-Triggers-",
        "inputDerivation-",
        "unit-",
        "initrd-linux-",
        "nixos-system-",
    ]
    .iter()
    .any(|prefix| part.starts_with(prefix)))
}

/// Nix can still build preferLocalBuild derivations with max-jobs=0.
/// Run this one store client directly, with no other builders, so its own
/// pre-build hook decides on every local build, including after a cache miss.
fn guard(places: &Places, hook: &Path, plans: &BTreeSet<PathBuf>) -> Result<()> {
    let mut script = String::from("#!/bin/sh\n");
    for plan in plans {
        exact(places, plan)?;
        if !assembly(plan)? {
            return Err(retry(format!(
                "A finished package is missing for {}.",
                package(plan)?
            )));
        }
        // The only path variable here is a checked store basename.
        script.push_str(&format!(
            "[ \"$1\" != '/nix/store/{}' ] || exit 0\n",
            name(plan)?
        ));
    }
    script.push_str("echo \"Unexpected local build: $1\" >&2\nexit 1\n");
    crate::files::write_new(hook, script.as_bytes())?;
    std::fs::set_permissions(hook, std::fs::Permissions::from_mode(0o700))
        .map_err(|error| Error::io(hook, error))
}

fn options(hook: &Path, caches: &str) -> Vec<OsString> {
    let mut args: Vec<_> = [
        "--store",
        "local",
        "--option",
        "builders",
        "",
        "--option",
        "fallback",
        "false",
        "--option",
        "require-sigs",
        "true",
        "--option",
        "substituters",
        caches,
        "--option",
        "pre-build-hook",
    ]
    .map(OsString::from)
    .into();
    args.push(hook.into());
    args
}

impl Nix {
    /// Check that the paths reported by the evaluation really are the
    /// outputs of those derivations before giving any of them to the peer.
    async fn verify_recipes(&self, listed: &Listed, all: &Server) -> Result<()> {
        let mut args: Vec<_> = ["--query", "--outputs"].map(OsString::from).into();
        args.extend(listed.needs().map(|(drv, _)| drv.into()));
        let done = self.ask("nix-store", args).await?;
        let paths = std::str::from_utf8(&done.answer).map_err(retry)?;
        let paths: BTreeSet<_> = paths.lines().map(Path::new).collect();
        if !done.success || paths != all.outputs.iter().map(PathBuf::as_path).collect() {
            return Err(invalid());
        }
        Ok(())
    }

    async fn import_programs(&self, cache: &Path, caches: &str, paths: &Paths) -> Result<()> {
        let hook = cache.join("no-builds");
        guard(&self.places, &hook, &BTreeSet::new())?;
        // Only this root-owned one-use directory can supply unsigned NARs.
        // Public references still have to come from the signed substituters.
        let caches = format!("file://{}?trusted=1&priority=1 {caches}", cache.display());
        let mut args = vec!["--realise".into()];
        args.extend(options(&hook, &caches));
        args.extend(["--add-root".into(), cache.join("keep").into()]);
        args.extend(paths.keys().map(OsString::from));
        let done = self.ask("nix-store", args).await?;
        if !done.success {
            return Err(retry(last_error(&done.messages)));
        }
        Ok(())
    }

    /// A file on disk is not enough. Confirm that the store knows every
    /// output, including those reused here, before attempting assembly.
    async fn verify_import(&self, all: &Server, paths: &Paths) -> Result<()> {
        let mut args = common(&["path-info", "--json", "--json-format", "1"]);
        args.extend(all.outputs.iter().map(OsString::from));
        let done = self.ask("nix", args).await?;
        if !done.success {
            return Err(retry(last_error(&done.messages)));
        }
        let known: Paths = serde_json::from_slice(&done.answer).map_err(retry)?;
        if known.len() != all.outputs.len()
            || !all.outputs.iter().all(|path| known.contains_key(path))
        {
            return Err(invalid());
        }
        for (path, info) in paths {
            let actual = known.get(path).ok_or_else(invalid)?;
            let refs = |info: &Info| info.references.iter().cloned().collect::<BTreeSet<_>>();
            if actual.nar_hash != info.nar_hash
                || actual.nar_size != info.nar_size
                || refs(actual) != refs(info)
            {
                return Err(invalid());
            }
        }
        Ok(())
    }

    pub(crate) async fn build_folder(
        &self,
        plan: &Plan,
        platform: &str,
        exchange: OwnedFd,
        cache: &Path,
        link: &Path,
        mut progress: impl FnMut(Progress),
    ) -> Result<PathBuf> {
        let listed = plan.listed.as_ref().ok_or_else(invalid)?;
        let all = expected(&self.places, listed, platform)?;
        self.verify_recipes(listed, all).await?;
        crate::files::new_folder(cache)?;
        let caches = self.other_caches(false).await?;
        let caches = caches
            .split_whitespace()
            .filter(|cache| !cache.contains("trusted="))
            .collect::<Vec<_>>()
            .join(" ");
        let mut missing = all.clone();
        missing.outputs.retain(|path| !path.exists());
        let imported = if missing.outputs.is_empty() {
            Paths::new()
        } else {
            let socket = std::os::unix::net::UnixStream::from(exchange);
            if !socket.local_addr().map_err(retry)?.is_unnamed()
                || !socket.peer_addr().map_err(retry)?.is_unnamed()
            {
                return Err(invalid());
            }
            socket.set_nonblocking(true).map_err(retry)?;
            let mut wire = UnixStream::from_std(socket).map_err(retry)?;
            let request = serde_json::to_vec(&missing).map_err(retry)?;
            wire.write_u64(request.len() as u64).await.map_err(retry)?;
            wire.write_all(&request).await.map_err(retry)?;
            let paths = receive(wire, &self.places, all, &missing, cache).await?;
            if paths
                .iter()
                .any(|(path, info)| !listed.matches(path, &info.nar_hash))
            {
                return Err(invalid());
            }
            self.import_programs(cache, &caches, &paths).await?;
            paths
        };
        self.verify_import(all, &imported).await?;
        // The public release list still applies to every matching path.
        self.compare(listed, &BTreeSet::new(), None).await?;
        let hook = cache.join("assemble");
        let mut order = Order {
            targets: vec![out_of(&plan.path)],
            options: options(&hook, &caches),
            keep_at: Some(link),
            ..Order::default()
        };
        order.options.push("--dry-run".into());
        let (done, watch) = self.make(order, |_| {}).await?;
        if !done.success {
            return Err(retry(watch.what_went_wrong(&done)));
        }
        guard(&self.places, &hook, &watch.builds)?;
        let order = Order {
            targets: vec![out_of(&plan.path)],
            options: options(&hook, &caches),
            keep_at: Some(link),
            ..Order::default()
        };
        let (done, watch) = self.make(order, &mut progress).await?;
        if !done.success {
            return Err(retry(watch.what_went_wrong(&done)));
        }
        self.built(&done.answer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const PROGRAM: &str = "/nix/store/22frcg7gw20ixnxq1aa8mp41swhn8vyb-doma-1.0";
    const OTHER: &str = "/nix/store/32frcg7gw20ixnxq1aa8mp41swhn8vyb-bash";
    const PLATFORM: &str = "x86_64-linux";

    fn plan() -> Server {
        Server {
            system: PLATFORM.into(),
            heic: false,
            outputs: vec![PROGRAM.into()],
        }
    }

    #[test]
    fn only_the_local_folder_evaluation_can_name_programs() {
        let places = Places::default();
        let listed = |path: &str, outputs: &[&str]| -> Listed {
            serde_json::from_value(json!({
                "needs": [{"plan":format!("{path}.drv"),"path":path}],
                "programs": {(PROGRAM): {"narHash": "sha256-reviewed"}},
                "server": {"system": PLATFORM, "heic": false, "outputs":outputs}
            }))
            .unwrap()
        };
        let good = listed(PROGRAM, &[PROGRAM]);
        assert!(good.matches(Path::new(PROGRAM), "sha256-reviewed"));
        assert!(!good.matches(Path::new(PROGRAM), "sha256-changed"));
        assert_eq!(expected(&places, &good, PLATFORM).unwrap(), &plan());
        assert!(expected(&places, &good, "aarch64-linux").is_err());
        for bad in [
            listed(OTHER, &[OTHER]),
            listed(PROGRAM, &[]),
            listed(PROGRAM, &[PROGRAM, PROGRAM]),
            listed(PROGRAM, &[OTHER]),
            listed(PROGRAM, &[PROGRAM, OTHER]),
            listed(PROGRAM, &[&format!("{PROGRAM}/.")]),
        ] {
            assert!(expected(&places, &bad, PLATFORM).is_err());
        }
    }

    #[tokio::test]
    async fn a_single_missing_program_stops_the_whole_folder_install() {
        let places = Places::default();
        let outputs: Vec<_> = (0..61)
            .map(|i| PathBuf::from(format!("/nix/store/{i:032}-doma-program-{i}")))
            .collect();
        let all = Server { outputs, ..plan() };
        let info = json!({
            "narHash": format!("sha256-{}", STANDARD.encode(Sha256::digest(b"x"))),
            "narSize": 1, "references": [],
        });
        let build = |omit: Option<usize>| {
            let paths: BTreeMap<_, _> = all
                .outputs
                .iter()
                .enumerate()
                .filter(|(i, _)| Some(*i) != omit)
                .map(|(_, path)| (path, &info))
                .collect();
            let entries = serde_json::to_vec(&paths).unwrap();
            let mut bytes = (entries.len() as u64).to_be_bytes().to_vec();
            bytes.extend(entries);
            for _ in 0..paths.len() {
                bytes.extend(1u64.to_be_bytes());
                bytes.push(b'x');
            }
            bytes
        };
        let complete = tempfile::tempdir().unwrap();
        let bytes = build(None);
        let paths = receive(&bytes[..], &places, &all, &all, complete.path())
            .await
            .unwrap();
        assert_eq!(paths.len(), 61);
        for omit in [0, 30, 60] {
            let partial = tempfile::tempdir().unwrap();
            let bytes = build(Some(omit));
            assert!(
                receive(&bytes[..], &places, &all, &all, partial.path())
                    .await
                    .is_err()
            );
            assert_eq!(std::fs::read_dir(partial.path()).unwrap().count(), 0);
        }
    }

    #[tokio::test]
    async fn only_exact_and_complete_programs_reach_the_private_cache() {
        let places = Places::default();
        let server = plan();
        let data = b"the program";
        let info = json!({
            "narHash": format!("sha256-{}", STANDARD.encode(Sha256::digest(data))),
            "narSize": data.len(), "references": [OTHER],
        });
        let message = |paths: serde_json::Value, data: &[u8]| {
            let bytes = serde_json::to_vec(&paths).unwrap();
            [
                &(bytes.len() as u64).to_be_bytes()[..],
                &bytes,
                &(data.len() as u64).to_be_bytes(),
                data,
            ]
            .concat()
        };
        let list = json!({(PROGRAM): info});
        let good = message(list.clone(), data);
        let cache = tempfile::tempdir().unwrap();
        receive(&good[..], &places, &server, &server, cache.path())
            .await
            .unwrap();
        let path = cache
            .path()
            .join("22frcg7gw20ixnxq1aa8mp41swhn8vyb.narinfo");
        let text = std::fs::read_to_string(path).unwrap();
        assert!(text.contains("References: 32frcg7gw20ixnxq1aa8mp41swhn8vyb-bash\n"));
        let mut forged = info.clone();
        forged["references"] = json!(["/etc/shadow\nURL: file:///etc/shadow"]);
        for bad in [
            message(json!({(OTHER):info}), data),
            message(json!({(PROGRAM):info,(OTHER):info}), data),
            message(json!({(PROGRAM):forged}), data),
            message(list, b"the Program"),
            good[..good.len() - 1].to_vec(),
            [good.as_slice(), b"more"].concat(),
            (MAX_LIST + 1).to_be_bytes().to_vec(),
        ] {
            let cache = tempfile::tempdir().unwrap();
            assert!(
                receive(&bad[..], &places, &server, &server, cache.path())
                    .await
                    .is_err()
            );
            assert!(!cache.path().join("nix-cache-info").exists());
        }
    }

    #[test]
    fn assembly_cannot_start_an_unplanned_build_even_when_nix_prefers_local() {
        let tmp = tempfile::tempdir().unwrap();
        let script = tmp.path().join("hook");
        let places = Places::default();
        let drv = |part: &str| {
            PathBuf::from(format!(
                "/nix/store/22frcg7gw20ixnxq1aa8mp41swhn8vyb-{part}.drv"
            ))
        };
        for bad in [
            "doma-1",
            "doma-explorer-1",
            "doma-release-toolkit",
            "openssl",
            "cargo",
        ] {
            assert!(guard(&places, &script, &BTreeSet::from([drv(bad)])).is_err());
        }
        guard(&places, &script, &BTreeSet::from([drv("etc")])).unwrap();
        for (part, allowed) in [("etc", true), ("system-path", false), ("doma-1", false)] {
            let done = std::process::Command::new("/bin/sh")
                .arg(&script)
                .arg(drv(part))
                .output()
                .unwrap();
            assert_eq!(done.status.success(), allowed);
        }
        let args = options(&script, "https://cache.nixos.org");
        for pair in [
            ["--store", "local"],
            ["builders", ""],
            ["fallback", "false"],
            ["require-sigs", "true"],
        ] {
            assert!(args.windows(2).any(|a| a[0] == pair[0] && a[1] == pair[1]));
        }
    }
}
