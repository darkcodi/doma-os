//! Just the selected two-file fixture. Its verified worker has no access to
//! the owner's history, Cargo cache, devices or any other build channel.
use crate::{
    channel::{Guest, Link},
    files::{self, Item, Manifest},
    protocol::{Changes, Message, Request},
    wire,
};
use anyhow::{Result, bail, ensure};
use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::Read,
    os::unix::net::UnixStream,
    path::Path,
};

pub const PROJECT: &str = "managed_example";
pub const OUTPUT: &str = "returned";

/// The caller has checked the offline response on this exact connection.
pub fn build(socket: UnixStream, project: &Path) -> Result<()> {
    let mut held = BTreeMap::new();
    let mut files = Manifest::new();
    for name in ["Cargo.toml", "src/main.rs"] {
        let data = fs::read(project.join(name))?;
        ensure!(data.len() < 4096);
        files.insert(
            name.into(),
            Item::File {
                hash: files::digest(&data[..])?,
                size: data.len() as u64,
                execute: false,
            },
        );
        held.insert(Path::new(name), data);
    }
    let args = vec!["build".into(), "--offline".into()];
    let request = Request {
        live_usage: false,
        refresh: false,
        project: PROJECT.into(),
        client: String::new(),
        branch: String::new(),
        commit: String::new(),
        key: files::digest(PROJECT.as_bytes())?,
        workspace_key: String::new(),
        tools_key: String::new(),
        place: Default::default(),
        cwd: Default::default(),
        scan_ms: 0,
        display: args.clone(),
        args,
        env: Default::default(),
        young: Default::default(),
        toolchain: None,
        explicit_toolchain: false,
        interactive: false,
        // No earlier manifest on this single-use channel.
        changes: Changes::new(Path::new(""), &files)?,
    };
    let mut wire = Guest::new(socket.try_clone()?);
    wire.begin(&request)?;
    let Message::Missing(paths) = wire.reply()? else {
        bail!("The fresh build server did not ask for the sources.");
    };
    files::check_wanted(&files, &paths)?;
    ensure!(paths.len() == held.len());
    files::compressed(&mut wire, |out| {
        for name in paths {
            out.write_all(&held[name.as_path()])?;
        }
        Ok(())
    })?;
    let mut received = false;
    loop {
        match wire.reply()? {
            Message::Ready(_) | Message::Stage(_) => {}
            Message::Output { stderr: true, text } if text.contains("error") => bail!("{text}"),
            Message::Output { .. } | Message::Bytes { .. } => {}
            Message::Artifacts { files, .. } if !received => {
                let wanted = [Path::new("debug").join(PROJECT)];
                let Some(Item::File {
                    execute: true,
                    size,
                    ..
                }) = files.get(&wanted[0])
                else {
                    bail!("Missing program from the offline build.");
                };
                ensure!(*size <= 16 * 1024 * 1024);
                wire::send(&mut wire, &wanted)?;
                let mut output = File::create_new(project.join(OUTPUT))?;
                files::receive(&mut wire, &files, &wanted, |_, hash, _, input| {
                    files::checked_copy(input, &mut output, hash)
                })?;
                received = true;
                wire::send(&mut wire, &true)?;
            }
            Message::Done(report, _) => {
                ensure!(received && report.status == 0);
                // for-room saves its report before closing the connection.
                ensure!((&socket).read(&mut [0])? == 0);
                return Ok(());
            }
            Message::Error(error) => bail!("{error}"),
            _ => bail!("Unexpected response from the offline build."),
        }
    }
}
