use anyhow::{Result, bail};
use doma_programs::{Pack, pack, verify};
use std::path::{Path, PathBuf};

fn previous(path: &str) -> Option<&Path> {
    (path != "-").then(|| Path::new(path))
}

fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    match args.as_slice() {
        [
            op,
            version,
            base,
            base_nar_hash,
            source,
            bucket,
            base_bin,
            prev,
            out,
            binaries @ ..,
        ] if op == "pack" => {
            pack(Pack {
                version,
                base,
                base_nar_hash,
                source,
                bucket,
                base_bin: Path::new(base_bin),
                previous: previous(prev),
                out: Path::new(out),
                binaries: &binaries.iter().map(PathBuf::from).collect::<Vec<_>>(),
            })?;
        }
        [op, pinned, prev, out] if op == "verify" => {
            verify(Path::new(pinned), previous(prev), Path::new(out))?;
        }
        _ => bail!(
            "usage: doma-programs pack VERSION BASE_SHA BASE_NAR_HASH SOURCE_SHA BUCKET BASE_BIN PREVIOUS OUT [BINARY ...]\n       doma-programs verify PINNED PREVIOUS OUT\nUse - for PREVIOUS on the first patch of a base."
        ),
    }
    Ok(())
}
