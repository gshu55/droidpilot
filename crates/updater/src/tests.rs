use super::*;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    io::{BufRead, BufReader, Write},
    net::TcpListener,
    thread,
};

fn available() -> Value {
    json!({
        "project":"droidpilot","platform":"windows-x64","channel":"stable",
        "current_version":"2.0.6","current_build":1,"latest_version":"3.0.0","latest_build":2,
        "has_update":true,"force_update":false,"reason":"new_version","url":"https://update.clm.show/d/abc",
        "filename":"DroidPilot_3.0.0_x64-setup.exe","notes":"新版","size":30,"sha256":"0".repeat(64)
    })
}

fn parse(value: &Value) -> Result<Check> {
    validate(
        serde_json::from_value(value.clone())?,
        "windows-x64",
        "2.0.6",
        1,
    )
}

#[test]
fn policy_and_target_are_bound_to_the_installed_copy() {
    let mut data = available();
    assert!(matches!(parse(&data), Ok(Check::Available(_))));
    for reason in ["forced", "below_min_version"] {
        data["force_update"] = json!(true);
        data["reason"] = json!(reason);
        let Check::Available(update) = parse(&data).unwrap() else {
            panic!()
        };
        assert!(update.required);
    }
    for (field, bad) in [
        ("project", json!("other")),
        ("platform", json!("windows-arm64")),
        ("channel", json!("preview")),
        ("current_version", json!("1.0.0")),
        ("current_build", json!(9)),
        ("latest_version", json!("2.0.5")),
        ("latest_version", json!("3.0.0-rc.1")),
        ("filename", json!("other.exe")),
        ("filename", json!("../DroidPilot_3.0.0_x64-setup.exe")),
        ("sha256", json!("g".repeat(64))),
        ("size", json!(0)),
        ("size", json!(LIMIT + 1)),
        ("sha256", json!("invalid")),
        ("latest_build", json!(0)),
        ("reason", json!("new_version")),
    ] {
        let mut changed = data.clone();
        changed[field] = bad;
        assert!(parse(&changed).is_err(), "{field}");
    }
    let mut rebuild = available();
    rebuild["latest_version"] = json!("2.0.6");
    rebuild["filename"] = json!("DroidPilot_2.0.6_x64-setup.exe");
    assert!(parse(&rebuild).is_err());
    rebuild["reason"] = json!("new_build");
    assert!(matches!(parse(&rebuild), Ok(Check::Available(_))));
    rebuild["latest_build"] = json!(1);
    assert!(parse(&rebuild).is_err());
    for bad in [
        "http://update.clm.show/d/a",
        "https://update.clm.show.invalid/d/a",
        "https://update.clm.show@evil.invalid/d/a",
        "https://user@update.clm.show/d/a",
        "https://update.clm.show/api/a",
        "https://update.clm.show/d/../x",
        "https://update.clm.show:444/d/a",
    ] {
        assert!(download_url(bad).is_err(), "{bad}");
    }
}

#[test]
fn no_update_never_offers_a_package_or_forces_an_install() {
    let mut data = available();
    data["has_update"] = json!(false);
    data["url"] = Value::Null;
    for reason in ["up_to_date", "client_newer"] {
        data["reason"] = json!(reason);
        assert!(matches!(parse(&data), Ok(Check::Current)));
    }
    data["force_update"] = json!(true);
    assert!(parse(&data).is_err());
}

#[test]
fn check_sends_only_version_and_build_and_rejects_redirects() {
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", server.local_addr().unwrap());
    let worker = thread::spawn(move || {
        for status in ["200 OK", "302 Found", "409 Conflict"] {
            let (mut socket, _) = server.accept().unwrap();
            let mut request = String::new();
            BufReader::new(&socket).read_line(&mut request).unwrap();
            assert_eq!(
                request.split_whitespace().nth(1),
                Some("/api/v1/check/droidpilot/windows-x64/stable?version=2.0.6%2Bdev&build=1")
            );
            let body = r#"{"project":"droidpilot","platform":"windows-x64","channel":"stable","current_version":"2.0.6+dev","current_build":1,"latest_version":null,"latest_build":null,"min_version":null,"has_update":false,"force_update":false,"url":null,"reason":"no_release"}"#;
            write!(socket,"HTTP/1.1 {status}\r\nLocation: /other\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).unwrap();
        }
    });
    let client = Client::builder()
        .redirect(Policy::none())
        .no_proxy()
        .build()
        .unwrap();
    let run = || query(&client, &base, "windows-x64", "2.0.6+dev", 1);
    assert!(matches!(run(), Ok(Check::NoRelease)));
    assert!(run().is_err());
    assert!(run().is_err());
    worker.join().unwrap();
}

fn offer(bytes: &[u8]) -> Update {
    let mut data = available();
    data["size"] = json!(bytes.len());
    data["sha256"] = json!(format!("{:x}", Sha256::digest(bytes)));
    let Check::Available(update) = parse(&data).unwrap() else {
        panic!()
    };
    update
}

#[test]
fn only_complete_matching_downloads_reach_100_percent() {
    let mut bytes = vec![0u8; 160_000];
    let update = offer(&bytes);
    let mut progress = vec![];
    let package = package::receive(&bytes[..], &update, |p| progress.push(p)).unwrap();
    assert_eq!(progress, [40, 81, 100]);
    assert_eq!(std::fs::read(&package.path).unwrap(), bytes);
    let path = package.path.to_path_buf();
    drop(package);
    assert!(!path.exists());
    bytes[72] ^= 1;
    for bad in [
        &bytes[..],
        &bytes[1..],
        &[bytes.as_slice(), &[0]].concat()[..],
    ] {
        let mut percent = 0;
        let error = package::receive(bad, &update, |p| percent = p)
            .err()
            .unwrap();
        assert!(percent < 100);
        assert!(error.to_string().contains(if bad.len() == bytes.len() {
            "SHA-256"
        } else {
            "大小"
        }));
    }
}

#[test]
fn download_rejects_redirect_partial_content_and_wrong_length() {
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let mut update = offer(b"MZpayload");
    update.url = Url::parse(&format!("http://{}/d/test", server.local_addr().unwrap())).unwrap();
    let worker = thread::spawn(move || {
        for (status, body) in [
            ("302 Found", "MZpayload"),
            ("206 Partial Content", "MZpayload"),
            ("200 OK", "MZ"),
            ("200 OK", "MZpayloae"),
            ("200 OK", "MZpayload"),
        ] {
            let (mut socket, _) = server.accept().unwrap();
            let mut request = String::new();
            BufReader::new(&socket).read_line(&mut request).unwrap();
            assert!(request.starts_with("GET /d/test "));
            write!(socket,"HTTP/1.1 {status}\r\nLocation: /other\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).unwrap();
        }
    });
    let client = Client::builder()
        .redirect(Policy::none())
        .no_proxy()
        .build()
        .unwrap();
    for _ in 0..4 {
        assert!(update.fetch(&client, |_| {}).is_err());
    }
    let file = update.fetch(&client, |_| {}).unwrap();
    assert_eq!(std::fs::read(file.path).unwrap(), b"MZpayload");
    worker.join().unwrap();
}

#[test]
#[ignore = "checks the local NSIS file against the independently computed SHA-256"]
fn prepared_installer_passes_client_verification() {
    let path = std::path::PathBuf::from(std::env::var_os("DROIDPILOT_TEST_INSTALLER").unwrap());
    assert_eq!(
        path.file_name().unwrap().to_str().unwrap(),
        format!("DroidPilot_{VERSION}_x64-setup.exe")
    );
    let mut update = offer(b"MZ");
    update.sha256 = std::env::var("DROIDPILOT_TEST_SHA256").unwrap();
    update.size = std::fs::metadata(&path).unwrap().len();
    let file = package::receive(std::fs::File::open(&path).unwrap(), &update, |_| {}).unwrap();
    assert_eq!(std::fs::metadata(file.path).unwrap().len(), update.size);
}

#[test]
#[ignore = "read-only check of the real CLM stable channel"]
fn check_live_windows_channel() {
    let result = query(
        &client().unwrap(),
        ORIGIN,
        &SETTINGS.platform,
        VERSION,
        build(),
    )
    .unwrap();
    println!("{result:?}");
}
