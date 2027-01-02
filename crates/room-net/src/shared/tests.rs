use super::*;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};

#[derive(Default)]
struct Owner {
    seen: Mutex<Vec<Request>>,
    questions: AtomicUsize,
    wait: bool,
    deny: bool,
}

impl Gate for Owner {
    fn look(&self, request: &Request) -> Verdict {
        self.seen.lock().unwrap().push(request.clone());
        if self.wait {
            return Verdict::Ask;
        }
        match request {
            Request::Internet {
                name: Some(name), ..
            } if !self.deny && matches!(name.as_str(), "one.example" | "other.example") => {
                Verdict::Yes
            }
            _ => Verdict::No,
        }
    }

    fn ask(&self, _: Request) -> Asking {
        panic!("the broker must send the deadline")
    }

    fn ask_until(&self, _: Request, _: Instant) -> Asking {
        self.questions.fetch_add(1, SeqCst);
        Box::pin(std::future::pending())
    }
}

#[tokio::test]
async fn cache_and_names_belong_to_the_group() {
    let first = Arc::new(Owner::default());
    let other = Arc::new(Owner {
        deny: true,
        ..Owner::default()
    });
    let allowed = Network::new(7, first.clone(), TTL).unwrap();
    let blocked = Network::new(8, other.clone(), TTL).unwrap();
    let ips = [
        "203.0.113.8".parse().unwrap(),
        "2001:db8::8".parse().unwrap(),
    ];
    let cached = |_| async { Ok(ips.to_vec()) };
    allowed.resolve("ONE.example.", cached).await.unwrap();
    let result = blocked
        .resolve("one.example", |_| async {
            panic!("denied query reached cache")
        })
        .await;
    assert_eq!(result.unwrap_err().kind(), io::ErrorKind::PermissionDenied);
    for ip in ips {
        assert!(allowed.remote(ip, 443).await);
        assert!(!blocked.remote(ip, 443).await);
        assert!(matches!(other.seen.lock().unwrap().last(),
            Some(Request::Internet { name: None, ip: Some(n), port: Some(443) }) if *n == ip));
    }
    allowed.resolve("other.example", cached).await.unwrap();
    assert!(!allowed.remote(ips[0], 443).await);
    assert!(matches!(first.seen.lock().unwrap().last(),
        Some(Request::Internet { name: None, ip: Some(n), .. }) if *n == ips[0]));
    assert!(!allowed.remote("192.168.7.1".parse().unwrap(), 631).await);
    assert!(matches!(
        first.seen.lock().unwrap().last(),
        Some(Request::Home { .. })
    ));
    assert!(
        !allowed
            .remote("::ffff:127.0.0.1".parse().unwrap(), 80)
            .await
    );
    allowed.revoked.set(true);
    assert!(allowed.resolve("one.example", cached).await.is_err());
}

#[tokio::test]
async fn one_question_expires_without_an_answer() {
    let tasks = tokio::task::LocalSet::new();
    tasks
        .run_until(async {
            let owner = Arc::new(Owner {
                wait: true,
                ..Owner::default()
            });
            let net = Network::new(1, owner.clone(), Duration::from_millis(5)).unwrap();
            let ask = || net.resolve("one.example", |_| async { panic!("a timeout reached DNS") });
            let (a, b) = tokio::join!(ask(), ask());
            assert!(a.is_err() && b.is_err());
            assert_eq!(owner.questions.load(SeqCst), 1);
            assert!(ask().await.is_err());
            assert_eq!(owner.questions.load(SeqCst), 2);
        })
        .await;
}

#[test]
fn callback_requires_the_exact_listener_and_expires() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let to = listener.local_addr().unwrap();
    let from = "127.0.0.1:4691".parse().unwrap();
    let mut callback = Callback {
        _listener: listener,
        target_group: 2,
        address: to,
        until: Instant::now() + TTL,
        client: None,
        id: Rc::new(()),
    };
    assert!(!callback.accepts(from, "127.0.0.1:1".parse().unwrap(), true));
    assert!(!callback.accepts(from, to, false));
    assert!(callback.accepts(from, to, true));
    assert!(callback.accepts(from, to, false));
    assert!(!callback.accepts("127.0.0.1:4692".parse().unwrap(), to, true));
    callback.until = Instant::now();
    assert!(!callback.accepts(from, to, false));
}

#[tokio::test]
async fn one_group_can_leave_while_the_other_keeps_its_route() {
    let app = |id| Rc::new(Network::new(id, Arc::new(Owner::default()), TTL).unwrap());
    let (first, second) = (app(1), app(2));
    let routes = Routes::new();
    assert!(routes.register(0, first.clone()).is_err());
    let one = routes.register(11, first.clone()).unwrap();
    let _two = routes.register(22, second.clone()).unwrap();
    assert!(routes.register(11, app(3)).is_err());
    assert!(routes.register(33, app(2)).is_err());
    let snapshot = routes.snapshot();
    let address = "203.0.113.12".parse().unwrap();
    let (answer, wait) = tokio::sync::oneshot::channel();
    let query = snapshot[0]
        .1
        .resolve("one.example", |_| async { Ok(vec![wait.await.unwrap()]) });
    tokio::pin!(query);
    tokio::select! {
        biased;
        _ = &mut query => panic!("A lookup completed without a reply"),
        _ = std::future::ready(()) => {}
    }
    drop(one);
    let replacement = app(3);
    assert!(routes.register(11, replacement.clone()).is_err());
    assert!(routes.register(33, first.clone()).is_err());
    let _three = routes.register(33, replacement.clone()).unwrap();
    answer.send(address).unwrap();
    assert!(query.await.is_err());
    assert!(snapshot[0].1.revoked.get());
    assert!(replacement.names.borrow().is_empty());
    assert_eq!(routes.snapshot().len(), 2);
    assert!(Rc::ptr_eq(&routes.snapshot()[0].1, &second));
    second
        .resolve("one.example", |_| async { Ok(vec![address]) })
        .await
        .unwrap();
    assert!(second.remote(address, 443).await);
    assert!(!replacement.remote(address, 443).await);
}

#[test]
fn departing_target_closes_the_return_path_including_old_snapshots() {
    let app = |id| Rc::new(Network::new(id, Arc::new(Owner::default()), TTL).unwrap());
    let browser = app(1);
    let routes = Routes::new();
    let _web = routes.register(3, browser.clone()).unwrap();
    let target = routes.register(5, app(2)).unwrap();
    let old = routes.snapshot();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let server = listener.local_addr().unwrap();
    let client = "127.0.0.1:7123".parse().unwrap();
    browser.callback.replace(Some(Callback {
        _listener: listener,
        target_group: 2,
        address: server,
        until: Instant::now() + TTL,
        client: None,
        id: Rc::new(()),
    }));
    assert!(browser.loopback(&old, client, server, true));
    drop(target);
    let _replacement = routes.register(7, app(2)).unwrap();
    assert!(!browser.loopback(&old, client, server, false));
    assert!(!browser.loopback(&routes.snapshot(), client, server, true));
    assert!(browser.callback.borrow().is_none());
}

#[test]
fn only_the_live_callback_target_can_reply_to_the_browser() {
    let app = |id| Rc::new(Network::new(id, Arc::new(Owner::default()), TTL).unwrap());
    let (browser, target, other) = (app(1), app(2), app(3));
    let apps = [
        (10, browser.clone()),
        (20, target.clone()),
        (30, other.clone()),
    ];
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let server = listener.local_addr().unwrap();
    let client = "127.0.0.1:7123".parse().unwrap();
    let wrong = "127.0.0.1:7124".parse().unwrap();
    browser.callback.replace(Some(Callback {
        _listener: listener,
        target_group: target.group,
        address: server,
        until: Instant::now() + TTL,
        client: None,
        id: Rc::new(()),
    }));
    assert!(!target.loopback(&apps, server, client, false));
    assert!(!browser.loopback(&apps[..1], client, server, true));
    assert!(browser.loopback(&apps, client, server, true));
    assert!(target.loopback(&apps, server, client, false));
    assert!(!target.loopback(&apps, server, client, true));
    assert!(!target.loopback(&apps, server, wrong, false));
    assert!(!target.loopback(&apps, wrong, client, false));
    assert!(!other.loopback(&apps, server, client, false));
    assert!(!other.loopback(&apps, client, server, true));
    browser.callback.borrow_mut().as_mut().unwrap().until = Instant::now();
    assert!(!target.loopback(&apps, server, client, false));
    browser.callback.borrow_mut().as_mut().unwrap().until = Instant::now() + TTL;
    target.stop();
    assert!(!browser.loopback(&apps, client, server, false));
    assert!(!target.loopback(&apps, server, client, false));
    browser.stop();
    assert!(browser.callback.borrow().is_none());
}

#[tokio::test]
async fn the_answer_covers_one_stream_until_it_ends() {
    let owner = Arc::new(Owner::default());
    let network = Network::new(42, owner, TTL).unwrap();
    let from = "192.0.2.7:49499".parse().unwrap();
    let to: SocketAddr = "203.0.113.8:443".parse().unwrap();
    network
        .resolve("one.example", |_| async { Ok(vec![to.ip()]) })
        .await
        .unwrap();
    assert!(!network.tcp(from, to, false, false).await);
    assert!(network.tcp(from, to, true, false).await);
    network.names.borrow_mut().clear();
    assert!(network.tcp(from, to, false, false).await);
    assert!(network.tcp(from, to, false, true).await);
    assert!(!network.tcp(from, to, true, false).await);
    assert!(!network.tcp(from, to, false, false).await);
}

#[test]
fn cancelled_sign_in_closes_only_its_own_callback() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let slot = Rc::new(RefCell::new(None));
    let install = || {
        let id = Rc::new(());
        slot.replace(Some(Callback {
            address: listener.local_addr().unwrap(),
            _listener: listener.try_clone().unwrap(),
            target_group: 2,
            client: None,
            until: Instant::now() + TTL,
            id: id.clone(),
        }));
        PendingCallback {
            slot: Rc::downgrade(&slot),
            id,
        }
    };
    drop(install());
    assert!(slot.borrow().is_none());
    let stale = install();
    install().opened();
    drop(stale);
    assert!(slot.borrow().is_some());
}
