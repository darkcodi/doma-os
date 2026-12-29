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
