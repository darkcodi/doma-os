//! What agenix needs to decrypt passwords when NixOS activates a system.

use crate::cipher;
use crate::disk::{Folder, Found, Over};
use crate::place::{Kind, Place};
use crate::{Error, Result, Secrets};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

/// The name of the list in the folder that [`Secrets::for_agenix`] fills.
pub const AGENIX_LIST: &str = "secrets.json";

/// `secrets.json`, for the NixOS module.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct ForAgenix {
    /// Goes into `age.identityPaths`: this computer's private key, by its path at boot.
    pub identity: PathBuf,
    /// Goes into `age.secrets`: the name of each password, and its file next to the list.
    pub secrets: BTreeMap<String, String>,
    /// Passwords that this computer can't open yet. They aren't in `secrets`, because agenix would fail on them and
    /// NixOS would report a broken activation. Services that need one have to wait.
    pub locked: Vec<String>,
}

impl Secrets {
    /// Writes the encrypted passwords of this computer and a list of them into `folder`, for Nix to read.
    ///
    /// Nothing here is secret, so it may end up in the Nix store: the files are encrypted, and the list has names only.
    /// The `agenix` command and its Nix file with keys aren't needed, because [`Secrets`] has encrypted each file for
    /// the right computers already. The module needs nothing more than this:
    ///
    /// ```nix
    /// let list = builtins.fromJSON (builtins.readFile (folder + "/secrets.json"));
    /// in {
    ///   age.identityPaths = [ list.identity ];
    ///   age.secrets = builtins.mapAttrs (name: file: { file = folder + "/${file}"; }) list.secrets;
    /// }
    /// ```
    ///
    /// Each password is then in `/run/agenix/<name>`, for root only. `key_at_boot` is where root finds this computer's
    /// key while the system starts, before anybody has signed in: `/persistent/home/<user>/.local/state/doma/key`.
    ///
    /// Every password is opened once to be sure that it can be. Works without any secrets, too, and on a computer that
    /// hasn't been let in yet.
    pub fn for_agenix(&self, folder: &Path, key_at_boot: &Path) -> Result<ForAgenix> {
        let me = self.name(&self.book()?.belief);
        std::fs::create_dir_all(folder).map_err(|e| Error::io(folder, e))?;
        let out = Folder::open(folder)?;

        // This computer's own passwords come last, so that they replace the shared ones of the same name.
        let mut places: Vec<Place> = self
            .paths()?
            .iter()
            .filter_map(|path| Place::parse(path))
            .filter(|place| place.computer.is_none() || place.computer == me)
            .collect();
        places.sort_by_key(|place| place.computer.is_some());

        let mut found: BTreeMap<String, Option<Vec<u8>>> = BTreeMap::new();
        for place in places {
            let Kind::Password(name) = &place.kind else {
                continue;
            };
            let path = place.path();
            let Found::File(mut file) = self.root.look(&path)? else {
                continue;
            };
            let mut bytes = Vec::new();
            file.read_to_end(&mut bytes)
                .map_err(|e| Error::io(&self.root.path_of(&path), e))?;
            let opens = cipher::open_all(&[&self.me], &bytes).is_ok();
            found.insert(name.clone(), opens.then_some(bytes));
        }

        let mut list = ForAgenix {
            identity: key_at_boot.to_owned(),
            secrets: BTreeMap::new(),
            locked: Vec::new(),
        };
        for (name, bytes) in found {
            let Some(bytes) = bytes else {
                list.locked.push(name);
                continue;
            };
            let file = format!("{name}.age");
            write(&out, &file, &bytes)?;
            list.secrets.insert(name, file);
        }
        let text = serde_json::to_string_pretty(&list)
            .map_err(|e| Error::Other(format!("{AGENIX_LIST} can't be written: {e}.")))?;
        write(&out, AGENIX_LIST, text.as_bytes())?;

        // Left over from the last time.
        let current: BTreeSet<&String> = list.secrets.values().collect();
        for file in out.files("")? {
            if file.ends_with(".age") && !file.contains('/') && !current.contains(&file) {
                out.remove(&file, "")?;
            }
        }
        Ok(list)
    }
}

fn write(folder: &Folder, name: &str, bytes: &[u8]) -> Result<()> {
    let mut draft = folder.draft(name, 0o644, 0o755)?;
    draft
        .write_all(bytes)
        .map_err(|e| Error::io(&folder.path_of(name), e))?;
    draft.place(Over::Anything)?;
    Ok(())
}
