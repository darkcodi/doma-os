//! How much memory a service has. The kernel counts it for its group, and reading that takes two small files and no request.

use std::path::{Path, PathBuf};

/// Bytes, without the files that the kernel only keeps because there is room. `group` is what systemd says, such as
/// `/system.slice/docker.service`.
pub fn of(groups: &Path, group: &str) -> Option<u64> {
    let group = group.strip_prefix('/')?;
    if group.is_empty() || group.split('/').any(|part| matches!(part, "" | "." | "..")) {
        return None;
    }
    let folder = groups.join(group);
    let all: u64 = std::fs::read_to_string(folder.join("memory.current"))
        .ok()?
        .trim()
        .parse()
        .ok()?;
    let stat = std::fs::read_to_string(folder.join("memory.stat")).unwrap_or_default();
    let files = stat
        .lines()
        .find_map(|line| line.strip_prefix("inactive_file ")?.trim().parse().ok());
    Some(all.saturating_sub(files.unwrap_or(0)))
}

/// Where the kernel has them. On a virtual screen they are made up, because the real ones are nobody's business there.
pub fn groups() -> PathBuf {
    let runtime = std::env::var_os("DOMA_SCREEN")
        .filter(|name| !name.is_empty())
        .and_then(|_| std::env::var_os("XDG_RUNTIME_DIR"));
    match runtime {
        Some(runtime) => PathBuf::from(runtime).join("doma-groups"),
        None => "/sys/fs/cgroup".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_that_can_go_dont_count() {
        let folder = tempfile::tempdir().unwrap();
        let group = folder.path().join("system.slice/docker.service");
        std::fs::create_dir_all(&group).unwrap();
        std::fs::write(group.join("memory.current"), "5000\n").unwrap();
        assert_eq!(
            of(folder.path(), "/system.slice/docker.service"),
            Some(5000)
        );
        std::fs::write(
            group.join("memory.stat"),
            "anon 1000\ninactive_file 3000\nactive_file 1\n",
        )
        .unwrap();
        assert_eq!(
            of(folder.path(), "/system.slice/docker.service"),
            Some(2000)
        );
        for odd in [
            "",
            "/",
            "/system.slice/../system.slice/docker.service",
            "system.slice",
            "/gone.service",
        ] {
            assert_eq!(of(folder.path(), odd), None, "{odd}");
        }
    }
}
