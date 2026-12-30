use super::*;

#[test]
fn only_the_canonical_public_https_name_appears_in_the_dialog() {
    assert_eq!(
        host("HTTPS://BÜCHER.example:443/path?token=private#part").as_deref(),
        Some("xn--bcher-kva.example")
    );
    for source in [
        "http://images.example/banner.jpg",
        "https://127.0.0.1/",
        "https://0x7f000001/",
        "https://[::ffff:7f00:1]/",
        "https://example.net@images.example/",
        "https://name:secret@images.example/",
        "https://images.example:80/",
        "https://images.example\\@localhost/",
        "https://images.example/\n",
        "https://a.local/",
        "https://nas/",
        "https://here.home.arpa/",
        "https://www.localhost/",
        "file:///etc/passwd",
        "data:image/png,hidden",
        "https://.example/pic",
    ] {
        assert_eq!(host(source), None, "{source}");
    }
    assert!(host(&format!("https://images.example/{}", "x".repeat(4096))).is_none());
}

#[test]
fn a_hostname_cannot_connect_to_home_or_special_networks() {
    let local = [
        ("93.184.216.34".parse().unwrap(), 24),
        ("2606:4700:12::4".parse().unwrap(), 64),
    ];
    for ip in [
        "127.0.0.1",
        "10.0.0.2",
        "192.168.0.1",
        "100.64.14.3",
        "169.254.169.254",
        "172.16.0.1",
        "0.0.0.0",
        "224.0.0.1",
        "192.0.0.1",
        "198.18.0.2",
        "203.0.113.3",
        "93.184.216.35",
        "::1",
        "fe80::1",
        "fc00::2",
        "::ffff:192.168.1.1",
        "64:ff9b::7f00:1",
        "2001:db8::3",
        "2002:7f00:1::",
        "2606:4700:12::7",
    ] {
        assert!(!address::public(ip.parse().unwrap(), &local), "{ip}");
    }
    for ip in ["93.184.215.34", "2606:4700:13::7"] {
        assert!(address::public(ip.parse().unwrap(), &local));
    }
}

#[test]
fn cancelling_prevents_a_request_and_its_name_lookup() {
    let cancel = Cancel::default();
    cancel.cancel();
    assert_eq!(
        get("https://images.example/image", &cancel)
            .unwrap_err()
            .kind(),
        io::ErrorKind::Interrupted
    );
    assert!(cancel.client.get().is_none());
    let agent = client();
    assert!(agent.config().https_only());
    assert!(agent.config().proxy().is_none());
    assert_eq!(agent.config().max_redirects(), 0);
}

#[test]
fn reader() {
    doma_picture_reader::testing::reader();
}

#[test]
fn the_isolated_picture_reader_checks_the_bytes() {
    doma_picture_reader::testing::read_here("fetch::tests::reader");
    let bytes =
        b"GIF89a\x01\0\x01\0\x80\0\0\xff\0\0\0\0\0,\0\0\0\0\x01\0\x01\0\0\x02\x02\x44\x01\0;";
    let response = |bytes: &[u8]| Response::new(Body::builder().mime_type("image/gif").data(bytes));
    let cancel = Cancel::default();
    let picture = decode(response(bytes), &cancel).unwrap();
    assert_eq!((picture.width, picture.height), (1, 1));
    assert_eq!(picture.pixel(0, 0), [255, 0, 0, 255]);
    assert!(decode(response(b"This is not a picture"), &cancel).is_err());
}

#[test]
fn reject_redirects_nonpictures_and_unbounded_or_encoded_data() {
    let cancel = Cancel::default();
    let tiny = || Body::builder().mime_type("image/jpeg").data([0; 4]);
    for response in [
        Response::builder()
            .status(302)
            .header("Location", "https://third.example/image")
            .body(tiny())
            .unwrap(),
        Response::new(Body::builder().mime_type("text/html").data([1])),
        Response::new(Body::builder().mime_type("image/svg+xml").data([1])),
        Response::builder()
            .header("Content-Encoding", "gzip")
            .body(tiny())
            .unwrap(),
        Response::builder()
            .header("Content-Length", MAX_FILE + 1)
            .body(tiny())
            .unwrap(),
        Response::new(Body::builder().mime_type("image/gif").reader(io::repeat(1))),
    ] {
        assert_eq!(
            decode(response, &cancel).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
    }
}

#[test]
fn cancelled_download_closes_the_in_flight_socket_and_never_sends_credentials() -> io::Result<()> {
    use rustix::event::{PollFd, PollFlags, poll};
    use std::{
        io::{BufRead, BufReader},
        net::TcpListener,
    };

    // The stand-in only listens on loopback. Production's client also
    // enforces HTTPS and excludes this address before connecting.
    let server = TcpListener::bind("127.0.0.1:0")?;
    let url = Url::parse(&format!("http://{}/one.jpg", server.local_addr()?)).unwrap();
    let limit = Duration::from_secs(5);
    let cancel = Cancel::default();
    let agent = cancel.client.get_or_init(|| {
        Agent::config_builder()
            .proxy(None)
            .timeout_global(Some(limit))
            .build()
            .new_agent()
    });
    std::thread::scope(|scope| {
        let task = scope.spawn(|| request(agent, &url));
        let mut pending = [PollFd::new(&server, PollFlags::IN)];
        assert_eq!(poll(&mut pending, Some(&limit.try_into().unwrap()))?, 1);
        let (socket, _) = server.accept()?;
        socket.set_read_timeout(Some(limit))?;
        let mut incoming = BufReader::new(socket);
        let mut headers = String::new();
        while !headers.ends_with("\r\n\r\n") {
            assert_ne!(incoming.read_line(&mut headers)?, 0);
        }
        assert!(headers.starts_with("GET /one.jpg HTTP/1.1\r\n"));
        for header in ["cookie:", "authorization:", "referer:", "origin:"] {
            assert!(!headers.to_ascii_lowercase().contains(header));
        }
        // Don't answer. Cancel must interrupt the socket before its timeout.
        cancel.cancel();
        assert_eq!(incoming.read(&mut [0])?, 0);
        assert!(task.join().unwrap().is_err());
        Ok(())
    })
}

#[test]
fn logos_discard_placeholders_and_reject_redirects_or_large_downloads() {
    let cancel = Cancel::default();
    let png = || Body::builder().mime_type("image/png").data([0; 5]);
    let placeholder = Response::builder()
        .header("X-Icon-Fallback", "true")
        .body(png())
        .unwrap();
    assert!(logo_response(placeholder, &cancel).unwrap().is_none());
    for response in [
        Response::builder()
            .status(302)
            .header("Location", "https://sender.example")
            .body(png())
            .unwrap(),
        Response::builder()
            .header("Content-Length", 131073)
            .body(png())
            .unwrap(),
        Response::new(Body::builder().mime_type("image/svg+xml").data([1])),
    ] {
        assert_eq!(
            logo_response(response, &cancel).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
    }
}

#[test]
fn logos_go_through_the_isolated_reader_at_the_requested_size() {
    doma_picture_reader::testing::read_here("fetch::tests::reader");
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("fixture.png");
    let original = doma_toolkit::Image::plain(doma_toolkit::Color::new(30, 45, 60, 255), 128, 128);
    doma_toolkit::write_png(&original, &path).unwrap();
    let bytes = std::fs::read(&path).unwrap();
    let response = Response::new(Body::builder().mime_type("image/png").data(bytes));
    let icon = logo_response(response, &Cancel::default())
        .unwrap()
        .unwrap();
    assert_eq!((icon.width, icon.height), (64, 64));
    assert_eq!(icon.pixel(32, 32), original.pixel(64, 64));
}

#[test]
fn picture_cache_honors_private_lifetimes_and_never_saves_a_forbidden_response() {
    use ureq::http::HeaderMap;
    let now = 1_700_000_000;
    let mut headers = HeaderMap::new();
    assert_eq!(reusable_until(&headers, now), Some(u64::MAX));
    headers.insert("Cache-Control", "private, max-age=300".parse().unwrap());
    headers.insert("Age", "100".parse().unwrap());
    assert_eq!(reusable_until(&headers, now), Some(now + 200));
    headers.append("Cache-Control", "No-Store".parse().unwrap());
    assert_eq!(reusable_until(&headers, now), None);
    for (name, value) in [
        ("Cache-Control", "no-cache"),
        ("Cache-Control", "public, NO-CACHE=\"X-User\""),
        ("Cache-Control", "max-age=0"),
        ("Cache-Control", "must-revalidate"),
        ("Cache-Control", "max-age=10, max-age=20"),
        ("Pragma", "no-cache"),
        ("Vary", "Accept, *"),
        ("Expires", "Thu, 01 Jan 1970 00:00:00 GMT"),
        ("Expires", "0"),
    ] {
        headers.clear();
        headers.insert(name, value.parse().unwrap());
        assert_eq!(reusable_until(&headers, now), None);
    }
    headers.clear();
    headers.insert("Expires", "Tue, 14 Nov 2023 22:14:00 GMT".parse().unwrap());
    assert_eq!(reusable_until(&headers, now), Some(now + 40));
}
