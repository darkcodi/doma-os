use super::*;
use crate::APP;
use doma_mail_core::{Header, Id, Inbox};
use doma_profile::MailSettings;
use std::{fs, os::unix::fs::PermissionsExt, rc::Rc};

const ACCOUNT: &str = "reader@example.org";
fn header(who: &str, from: &str) -> Header {
    Header {
        id: Id {
            account: ACCOUNT.into(),
            validity: 1,
            ..Default::default()
        },
        sender: who.into(),
        from: from.into(),
        subject: "Arrival time".into(),
        unread: true,
        ..Default::default()
    }
}

fn site(host: &str) -> Site {
    let Mark::Company(site) = sender(&header("Example", &format!("alerts@{host}"))) else {
        panic!("no domain for {host}")
    };
    site
}

#[test]
fn logos_only_use_a_public_base_domain_and_keep_personal_initials_local() {
    assert_eq!(
        site("tracking.person123.EXAMPLE.Co.UK").url(),
        "https://icon.horse/icon/example.co.uk/64"
    );
    assert_eq!(site("notify.xn--bcher-kva.de").domain(), "xn--bcher-kva.de");
    for address in [
        "",
        "a@",
        "first@mail.test,other@example.co.uk",
        "a@127.0.0.1",
        "x@[::1]",
        "a@router.local",
        "a@sub.example.org",
        "a@co.uk",
        "a@private.github.io",
        "a@h.onion",
        "a@home.arpa",
        "a@doma.test",
        "a@example.co.uk/path",
        "a@example.co.uk?tracking",
        "a@a..co.uk",
        "a@user@sample.co.uk",
        "a@my.invalid",
        "a@foo.co.uk:445",
        "a@b\rc.co.uk",
    ] {
        assert!(
            matches!(sender(&header("sales@doma.co.uk", address)), Mark::Envelope),
            "{address}"
        );
    }
    for address in [
        "maya@gmail.com",
        "maya@icloud.com",
        "maya.ellis+tag@school.co.uk",
    ] {
        assert!(matches!(
            sender(&header("Maya Ellis", address)),
            Mark::Initial('M', _)
        ));
    }
}

fn swatch() -> Picture {
    Picture {
        width: 2,
        height: 2,
        pixels: vec![[19, 41, 82, 255]; 4].into(),
    }
}

#[test]
fn logos_cache_pixels_and_misses_privately_and_discard_a_late_download() {
    let folder = tempfile::tempdir().unwrap();
    let dir = folder.path().join("logos");
    let cache = cache::Cache::open(dir.clone()).unwrap();
    let first = site("one.co.uk");
    let second = site("two.co.uk");
    let scope = Visible {
        account: ACCOUNT.into(),
        sites: vec![first.clone(), second.clone()],
    };
    let batch = || Batch {
        visible: scope.clone(),
        stop: Arc::new(Cancel::default()),
    };
    let mut recent = VecDeque::new();
    let calls = Cell::new(0);
    let count = Cell::new(0);
    let load = |domain: &Site, _: &Cancel| {
        calls.set(calls.get() + 1);
        Ok((domain == &first).then(swatch))
    };
    let show = |notice| {
        let Notice::Found(_, key, pic) = notice else {
            panic!()
        };
        assert_eq!(key.domain(), first.domain());
        assert_eq!(*pic, swatch());
        count.set(count.get() + 1);
    };
    batch().run(Some(&cache), &mut recent, load, show);
    batch().run(Some(&cache), &mut recent, load, show);
    assert_eq!((count.get(), calls.get()), (2, 2));
    assert_eq!(dir.metadata().unwrap().permissions().mode() & 0o777, 0o700);
    let path = dir.join(first.domain());
    assert_eq!(path.metadata().unwrap().permissions().mode() & 0o777, 0o600);
    fs::write(&path, [1, 1, 63, 0, 0, 0]).unwrap();
    assert!(cache.read(&first).is_none());
    fs::write(&path, [255, 255, 0]).unwrap();
    assert!(cache.read(&first).is_none());
    batch().run(
        Some(&cache),
        &mut recent,
        |_, cancel| {
            cancel.cancel();
            Ok(Some(swatch()))
        },
        |_| panic!(),
    );
    assert!(cache.read(&first).is_none());
    recent = vec![Instant::now(); 40].into();
    batch().run(Some(&cache), &mut recent, |_, _| panic!(), |_| panic!());
    fs::remove_dir_all(&dir).unwrap();
    assert!(cache.write(&first, Some(&swatch())).is_err());
    assert!(!dir.exists());
}

#[test]
fn logos_start_only_after_consent_and_only_for_visible_inbox_rows() {
    let (requests, _unused) = mpsc::channel();
    let (send, batches) = mpsc::channel();
    let (save, saved) = mpsc::channel();
    let tell = Rc::new(RefCell::new(None));
    let shared = tell.clone();
    let mut app = Harness::new(APP, move |start, cx| {
        *shared.borrow_mut() = Some(cx.sender());
        let mut window = Window::start(start, requests.clone());
        window.logos = Logos::with(cx.sender(), send.clone());
        window.ready = true;
        window.accounts = vec![ACCOUNT.into(), "other@example.org".into()];
        window.prefs.current = Some(MailSettings {
            accounts: window.accounts.clone(),
            selected: Some(ACCOUNT.into()),
            logos: vec!["other@example.org".into()],
            ..Default::default()
        });
        let save = save.clone();
        window.prefs.save = Box::new(move |_, _, _, value| save.send(value).unwrap());
        window.inbox = Inbox {
            total: 80,
            messages: (0..80)
                .map(|n| {
                    let mut row = header("Coastline Rail", &format!("orders@label{n}.co.uk"));
                    row.id.uid = n + 1;
                    match n {
                        1 => row.from = "again@sub.label0.co.uk".into(),
                        2 => row.id.all_mail = true,
                        3 => row.id.account = "other@example.org".into(),
                        4 => row.from = "someone@gmail.com".into(),
                        _ => {}
                    }
                    row
                })
                .collect(),
        };
        window
    });
    let tell = tell.take().unwrap();
    let menu = |app: &mut Harness<Window>| {
        app.click("mail.view");
        app.click("mail.logos");
    };
    assert!(batches.try_recv().is_err());
    menu(&mut app);
    assert_eq!(app.node("logos.enabled").checked, Some(false));
    app.click("logos.enabled");
    app.click("logos.cancel");
    assert!(saved.try_recv().is_err());
    assert!(batches.try_recv().is_err());
    menu(&mut app);
    app.click("logos.enabled");
    app.click("logos.ok");
    let mut choice = saved.try_recv().unwrap();
    assert!(choice.logos.iter().any(|address| address == ACCOUNT));
    assert!(choice.pictures.is_empty());
    let batch = batches.try_recv().unwrap();
    assert_eq!(batch.visible.account, ACCOUNT);
    let domains: Vec<_> = batch.visible.sites.iter().map(Site::domain).collect();
    assert_eq!(domains[0], "label0.co.uk");
    let bottom = app.node(LIST).bounds;
    let first = app.node("mail.letter.1.1").bounds;
    let visible = ((bottom.y + bottom.height - 2. - first.y) / first.height).ceil() as usize;
    assert_eq!(domains.len(), visible - 4);
    assert_eq!(
        *domains.last().unwrap(),
        format!("label{}.co.uk", visible - 1)
    );
    assert!(
        app.node("mail.letter.1.1")
            .value
            .unwrap()
            .starts_with("Unread")
    );
    let picture = app.picture();
    let result = || {
        Msg::Logo(Notice::Found(
            batch.stop.clone(),
            batch.visible.sites[0].clone(),
            Arc::new(swatch()),
        ))
    };
    tell.send(result());
    app.settle();
    assert_ne!(app.picture(), picture);
    assert!(batches.try_recv().is_err());
    tell.send(Msg::Stored(true));
    app.settle();
    app.scroll(LIST, first.height * 9.);
    let next = batches.try_recv().unwrap();
    assert!(batch.stop.cancelled());
    assert!(
        next.visible
            .sites
            .iter()
            .all(|site| site.domain() != "label0.co.uk")
    );
    choice.logos.retain(|account| account != ACCOUNT);
    tell.send(Msg::Profile(String::new(), choice));
    app.settle();
    assert!(next.stop.cancelled());
    let plain = app.picture();
    tell.send(result());
    app.settle();
    assert_eq!(plain, app.picture());
    assert!(batches.try_recv().is_err());
    assert!(saved.try_recv().is_err());
}

#[test]
fn search_cancels_pending_logos_and_never_looks_up_a_result_or_its_preview() {
    use crate::worker::{
        Letter,
        search::{Answer, Found, Reader, Work},
    };
    use doma_mail_core::Message;
    let (send, batches) = mpsc::channel();
    let (reader, requests) = Reader::channel();
    let install = RefCell::new(Some(reader));
    let tell = Rc::new(RefCell::new(None));
    let shared = tell.clone();
    let mut app = Harness::new(APP, move |start, cx| {
        *shared.borrow_mut() = Some(cx.sender());
        let mut window = Window::start(start, mpsc::channel().0);
        window.search.reader = install.take();
        window.logos = Logos::with(cx.sender(), send.clone());
        window.ready = true;
        window.accounts = vec![ACCOUNT.into(), "other@example.org".into()];
        window.prefs.current = Some(MailSettings {
            accounts: window.accounts.clone(),
            selected: Some(ACCOUNT.into()),
            logos: window.accounts.clone(),
            ..Default::default()
        });
        window.prefs.save = Box::new(|_, _, _, _| {});
        window.inbox = Inbox {
            total: 1,
            messages: vec![header("Delivery", "hello@parcel.co.uk")],
        };
        window
    });
    let tell = tell.take().unwrap();
    let batch = batches.try_recv().unwrap();
    app.press("Ctrl+F");
    app.type_text("alpine");
    assert!(batch.stop.cancelled());
    assert!(batches.try_recv().is_err());
    let Some(Work::Find(ticket, _)) = requests.try_iter().last() else {
        panic!()
    };
    let mut hit = header("Alpine", "sales@alpine.co.uk");
    hit.id.all_mail = true;
    let rows = Inbox {
        messages: vec![hit.clone()],
        total: 1,
    };
    tell.send(Msg::Local(Answer::Found(
        ticket,
        Ok(Found {
            rows,
            coverage: None,
        }),
    )));
    app.settle();
    let Work::Read(ticket, id) = requests.try_recv().unwrap() else {
        panic!()
    };
    let letter = Letter::new(Message {
        header: hit,
        body: "Alpine train".into(),
        ..Default::default()
    });
    tell.send(Msg::Local(Answer::Read(ticket, id, Ok(letter))));
    app.settle();
    assert!(app.has("mail.body"));
    assert!(batches.try_recv().is_err());
    app.click("mail.account");
    app.click("mail.account.1");
    assert!(!app.has("mail.body"));
    assert!(batches.try_recv().is_err());
}
