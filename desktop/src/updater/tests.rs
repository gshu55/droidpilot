use super::*;
use std::{
    io::{BufRead, BufReader},
    net::TcpListener,
    thread,
};

// A disposable fixture key signed this manifest. Only its public key is stored here.
const FEED: &[u8] = br#"{"version":"3.0.0","native":{"linux-x86_64":{"file":"fixture.deb","size":20,"sha256":"e56289e4b0186c6bfd75cf2c43bc2c796ece0bec72a48a24a45acd13a1842439"}}}"#;
const KEY: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IGZpeHR1cmUga2V5ClJXUi9HN001MTlDUjMwY3dMMG8wSXk3aGVtcjluK01PdDVpUXAxa1d4T3A5YURuL2pYUzJQSUsw";
const SIG: &[u8] = b"dW50cnVzdGVkIGNvbW1lbnQ6IGZpeHR1cmUKUlVSL0c3TTUxOUNSM3hLOVBXYjByb0VEU0liQVBkTkNFZkQyQk12cng2eXBEWTg1QmxLSTIrc0tyNFBYenAvTWZXQkgrVlpnVGQ0clJsN3dOWG5oOTJycDlxQVM3S0ZLUWd3PQp0cnVzdGVkIGNvbW1lbnQ6IGZpeHR1cmUKdkxxY1pxei9mVVB5Ym9odkFneFc0SmhvbnFYNThYSlUxbVhPQUplalM1S1djUHBtUEoyUXVZb0hZVGNOVGYvTHNodkJPQUl0ZWgvWmRqNkJoWFg3QUE9PQo=";
const PAYLOAD: &[u8] = b"test release package";

fn check_feed(
    current: &str,
    responses: Vec<(&'static str, &'static [u8])>,
) -> Result<Option<tempfile::TempPath>> {
    let listener = TcpListener::bind(("127.0.0.1", 0))?;
    listener.set_nonblocking(true)?;
    let endpoint = format!("http://{}", listener.local_addr()?);
    let worker = thread::spawn(move || {
        for (path, bytes) in responses {
            let deadline = std::time::Instant::now() + Duration::from_secs(8);
            let mut socket = loop {
                match listener.accept() {
                    Ok((socket, _)) => break socket,
                    Err(e)
                        if e.kind() == std::io::ErrorKind::WouldBlock
                            && std::time::Instant::now() < deadline =>
                    {
                        thread::sleep(Duration::from_millis(10))
                    }
                    Err(e) => panic!("missing request for {path}: {e}"),
                }
            };
            // On Windows an accepted socket inherits the listener's nonblocking mode.
            socket.set_nonblocking(false).unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut request = String::new();
            BufReader::new(&socket).read_line(&mut request).unwrap();
            assert_eq!(request.split_whitespace().nth(1), Some(path));
            write!(
                socket,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                bytes.len()
            )
            .unwrap();
            socket.write_all(bytes).unwrap();
        }
    });
    let client = Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(5))
        .build()?;
    let result = prepare(&client, &endpoint, current, KEY, "linux-x86_64", |_| {});
    worker.join().unwrap();
    result
}

const LATEST: &str = "/latest/download/latest.json";
const SIGNATURE: &str = "/download/v3.0.0/latest.json.sig";
const ASSET: &str = "/download/v3.0.0/fixture.deb";

#[test]
fn signed_release_downloads_only_a_verified_newer_package() {
    let staged = check_feed(
        "2.11.9",
        vec![(LATEST, FEED), (SIGNATURE, SIG), (ASSET, PAYLOAD)],
    )
    .unwrap()
    .unwrap();
    assert_eq!(std::fs::read(staged).unwrap(), PAYLOAD);
    for version in ["3.0.0", "3.10.0"] {
        assert!(check_feed(version, vec![(LATEST, FEED)]).unwrap().is_none());
    }
    assert!(newer_version("2.10.0", "2.9.9").unwrap());
}

#[test]
fn invalid_metadata_or_truncated_or_modified_download_never_reaches_installation() {
    assert!(check_feed("2.0.0", vec![(LATEST, FEED), (SIGNATURE, b"invalid")]).is_err());
    for data in [
        &PAYLOAD[..8],
        b"Test release package",
        b"test release package!",
    ] {
        assert!(
            check_feed(
                "2.0.0",
                vec![(LATEST, FEED), (SIGNATURE, SIG), (ASSET, data)]
            )
            .is_err()
        );
    }
    let modified = std::str::from_utf8(FEED).unwrap().replace("3.0.0", "3.0.1");
    assert!(verify_manifest(modified.as_bytes(), SIG, KEY).is_err());
    assert!(newer_version("3.0.0-beta.1", "2.0.0").is_err());
}
