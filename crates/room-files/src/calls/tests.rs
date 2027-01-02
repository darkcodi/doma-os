//! Feed the real request handlers without a mount or a namespace.
use super::*;
use crate::Folders;
use doma_permissions::{App, Asking, FileRule, Gate, Kind, Level, May, Request};
use std::fs;

struct Owner(RwLock<App>);

impl Gate for Owner {
    fn look(&self, request: &Request) -> Verdict {
        self.0.read().unwrap().verdict(&Default::default(), request)
    }

    fn ask(&self, _: Request) -> Asking {
        unreachable!()
    }
}

fn line(path: &str, may: May) -> FileRule {
    FileRule {
        path: path.into(),
        is_folder: true,
        may,
        last_used: None,
        until_closed: false,
    }
}

fn start(home: &Path) -> (Files, Arc<Owner>) {
    let gate = Arc::new(Owner(RwLock::new(App::default())));
    let folders = Folders {
        home: home.into(),
        own: home.join(".local/share/doma/rooms/claude/home"),
        others: vec![],
    };
    let fs = Fs::new(folders, gate.clone(), Default::default()).unwrap();
    (Files::new(fs), gate)
}

fn child(files: &Files, parent: u64, name: &str) -> u64 {
    let mut out = Answer::default();
    assert!(files.lookup(parent, name.as_ref(), &[], &mut out).is_ok());
    Reader(&out.finish(1, Ok(()))[wire::OUT_HEADER..])
        .u64()
        .unwrap()
}

fn read(fh: u64, offset: u64) -> Vec<u8> {
    let mut request = fh.to_ne_bytes().to_vec();
    request.extend(offset.to_ne_bytes());
    request.extend(4096_u32.to_ne_bytes());
    request
}

#[test]
fn a_no_stops_even_an_open_listing() {
    let home = tempfile::tempdir().unwrap();
    fs::create_dir(home.path().join("Projects")).unwrap();
    fs::write(home.path().join("Projects/work"), "private").unwrap();
    let (files, gate) = start(home.path());
    let allow = |may| gate.0.write().unwrap().files = vec![line("~/Projects", may)];
    let open = || {
        let node = child(&files, nodes::HOME, "Projects");
        (node, files.opened(node, None, None))
    };
    let list = |(node, fh), offset, answers: &Answers| {
        let mut out = Answer::default();
        files.readdir(
            node,
            &mut Reader(&read(fh, offset)),
            answers,
            false,
            &mut out,
        )?;
        Ok::<_, Stop>(out.len())
    };
    // Once covers the whole listing, even if the kernel needs more than one read.
    let ask = open();
    let yes = [(
        Request::File {
            path: "~/Projects".into(),
            is_folder: true,
            change: false,
        },
        Verdict::Yes,
    )];
    assert!(matches!(list(ask, 0, &yes), Ok(size) if size > 64));
    assert!(matches!(list(ask, 2, &[]), Ok(size) if size > 0));
    allow(May::No);
    for offset in [0, 2] {
        assert!(matches!(
            list(ask, offset, &[]),
            Err(Stop::Error(Errno::ACCESS))
        ));
    }
    allow(May::EmptyFolder);
    let empty = open();
    // Only "." and "..".
    assert!(matches!(list(empty, 0, &[]), Ok(64)));
    assert!(matches!(list(empty, 2, &[]), Ok(0)));
    allow(May::No);
    for offset in [0, 2] {
        assert!(matches!(
            list(empty, offset, &[]),
            Err(Stop::Error(Errno::STALE))
        ));
    }
    assert!(matches!(
        list(open(), 0, &[]),
        Err(Stop::Error(Errno::ACCESS))
    ));
}

#[test]
fn only_the_chosen_project_sees_an_external_save() {
    let home = tempfile::tempdir().unwrap();
    for project in ["work", "other"] {
        let at = home.path().join("Projects").join(project);
        fs::create_dir_all(&at).unwrap();
        fs::write(at.join("main.rs"), "first").unwrap();
    }
    let (files, gate) = start(home.path());
    {
        let mut app = gate.0.write().unwrap();
        app.levels.insert(Kind::Folders, Level::No);
        app.chosen(
            &Default::default(),
            &[line("~/Projects/work", May::ReadAndChange)],
        )
        .unwrap();
    }
    let projects = child(&files, nodes::HOME, "Projects");
    let source = |name| child(&files, child(&files, projects, name), "main.rs");
    let open = |node| {
        let mut out = Answer::default();
        files.open(node, OFlags::RDWR.bits(), &[], &mut out)?;
        let fh = Reader(&out.finish(1, Ok(()))[wire::OUT_HEADER..]).u64()?;
        out.clear();
        files.read(&mut Reader(&read(fh, 0)), &mut out)?;
        Ok::<_, Stop>(out.finish(1, Ok(()))[wire::OUT_HEADER..].to_vec())
    };
    let old = source("work");
    assert_eq!(open(old).ok().as_deref(), Some(&b"first"[..]));
    let work = home.path().join("Projects/work");
    fs::write(work.join("save"), "second").unwrap();
    fs::rename(work.join("save"), work.join("main.rs")).unwrap();
    assert!(matches!(open(old), Err(Stop::Error(Errno::STALE))));
    assert_eq!(open(source("work")).ok().as_deref(), Some(&b"second"[..]));
    assert!(matches!(
        open(source("other")),
        Err(Stop::Error(Errno::ACCESS))
    ));
}
