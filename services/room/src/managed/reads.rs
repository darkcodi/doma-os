//! Keep taking events while the owner considers a question. A directory mark
//! also sees other programs, including the picker and the permission service.
use super::{Broker, LIMIT, Live};
use anyhow::Result;
use doma_permissions::Gate;
use doma_protected::projects::{Listener, ReadFolder};
use futures_util::{StreamExt, stream::FuturesUnordered};
use std::{path::Path, time::Duration};

impl Broker {
    /// Only a trusted launcher can designate a folder, before supervision.
    /// Neither the app nor a selection on the picker socket can add a mark.
    pub fn watch_reads(&mut self, folder: &Path) -> Result<()> {
        self.reads
            .push(ReadFolder::open(&self.home, folder, self.group.owner())?);
        Ok(())
    }

    pub(super) async fn with_files(
        &self,
        live: &Live,
        work: impl Future<Output = Result<()>>,
    ) -> Result<()> {
        // Arm before the first poll of work can admit a process. Listeners and
        // unanswered events drop with this future, even if a launch is cancelled.
        let listeners = {
            let mut projects = self.projects.lock().unwrap();
            self.reads
                .iter()
                .map(|folder| Listener::watch(&mut projects, folder))
                .collect::<std::io::Result<Vec<_>>>()?
        };
        let mut reads: FuturesUnordered<_> = listeners
            .iter()
            .map(|listener| serve(listener, &*live.gate))
            .collect();
        tokio::select! {
            Some(result) = reads.next() => result,
            result = self.picks(live) => result,
            result = work => result,
        }
    }
}

async fn serve(listener: &Listener<'_>, gate: &dyn Gate) -> Result<()> {
    // Match the service's queue limit. Even when full, keep draining the
    // queue. Zero time refuses a managed question and passes unrelated opens.
    const MOST: usize = 64;
    let mut waiting = FuturesUnordered::new();
    loop {
        tokio::select! {
            Some(result) = waiting.next() => result?,
            opening = listener.next() => {
                let opening = opening?;
                if waiting.len() < MOST {
                    waiting.push(opening.answer(gate, LIMIT));
                } else {
                    opening.answer(gate, Duration::ZERO).await?;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        os::unix::fs::{PermissionsExt, symlink},
    };

    #[test]
    fn read_questions_require_a_visible_owned_directory_beneath_home() -> Result<()> {
        let root = tempfile::tempdir()?;
        let home = root.path().join("Home");
        let owner = rustix::process::geteuid().as_raw();
        let folder = home.join("Books/Poetry");
        fs::create_dir_all(&folder)?;
        fs::create_dir_all(home.join(".local/Private"))?;
        fs::create_dir_all(home.join("Books/.private"))?;
        fs::write(folder.join("note"), "poem")?;
        symlink(&folder, home.join("alias"))?;
        symlink(home.join("Books"), home.join("other"))?;
        let open = |path: &Path| ReadFolder::open(&home, path, owner);
        open(&folder)?;
        for path in [
            "",
            ".",
            "../Home",
            "Books/..",
            "Books/.private",
            ".local/Private",
            "alias",
            "other/Poetry",
            "Books/Poetry/note",
        ] {
            assert!(open(&home.join(path)).is_err(), "{path}");
        }
        assert!(open(root.path()).is_err());
        assert!(ReadFolder::open(&home, &folder, owner + 1).is_err());
        fs::set_permissions(&folder, fs::Permissions::from_mode(0o777))?;
        assert!(open(&folder).is_err());
        Ok(())
    }
}
