use super::*;

fn fixture(dir: &Path) {
    fs::create_dir_all(dir).unwrap();
    fs::write(dir.join("source.properties"), format!("AndroidVersion.ApiLevel=31\nSystemImage.Abi={}\nSystemImage.TagId=google_apis\nPkg.Desc=Test\n", host_abi().unwrap())).unwrap();
    for file in [
        "system.img",
        "userdata.img",
        "kernel-ranchu",
        "ramdisk.img",
        "vendor.img",
    ] {
        fs::write(dir.join(file), file).unwrap();
    }
}

fn settings(root: &Path) -> Settings {
    Settings {
        tool_dir: root.join("cli"),
        sdk_dir: root.join("sdk"),
        data_dir: root.join("虚拟设备 空格"),
        custom_images: vec![],
    }
}

#[test]
fn create_preserves_existing_devices_and_records_resources_in_selected_directory() {
    let temp = tempfile::tempdir().unwrap();
    let settings = settings(temp.path());
    let source = temp.path().join("镜像 images");
    fixture(&source);
    let image = inspect_image(&source).unwrap();
    let spec = DeviceSpec {
        name: "我的 Android 测试机".into(),
        cores: 6,
        ram_mb: 6144,
        disk_gb: 32,
        width: 1440,
        height: 2560,
        density: 480,
        ..Default::default()
    };
    let id = settings
        .create_device(&image, &spec, &Job::default())
        .unwrap();
    let config = settings.avd_dir().join(format!("{id}.avd/config.ini"));
    let before = fs::read_to_string(&config).unwrap();
    let values = properties(&before);
    assert_eq!(values["avd.ini.displayname"], spec.name);
    assert_eq!(values["hw.cpu.ncore"], "6");
    assert_eq!(values["hw.ramSize"], "6144");
    assert_eq!(values["disk.dataPartition.size"], "32G");
    assert_eq!(values["hw.lcd.width"], "1440");
    assert_eq!(values["hw.lcd.height"], "2560");
    assert_eq!(values["hw.lcd.density"], "480");
    assert!(settings
        .create_device(&image, &spec, &Job::default())
        .unwrap_err()
        .contains("同名"));
    assert_eq!(fs::read_to_string(config).unwrap(), before);
    let index = fs::read_to_string(settings.avd_dir().join(format!("{id}.ini"))).unwrap();
    assert!(index.contains("target=android-31"));
    assert!(index.contains(".avd"));
}

#[test]
fn sdk_minor_release_with_data_directory_can_be_selected_and_created() {
    let temp = tempfile::tempdir().unwrap();
    let settings = settings(temp.path());
    let package = format!("system-images/android-37.2/default/{}", host_abi().unwrap());
    let dir = settings.sdk_dir.join(&package);
    fixture(&dir);
    fs::remove_file(dir.join("userdata.img")).unwrap();
    fs::write(
        dir.join("source.properties"),
        format!(
            "AndroidVersion.ApiLevel=37.2\nSystemImage.Abi={}\n",
            host_abi().unwrap()
        ),
    )
    .unwrap();
    assert!(inspect_image(&dir).unwrap_err().contains("userdata.img"));
    fs::create_dir(dir.join("data")).unwrap();
    fs::write(dir.join("data/empty_data_disk"), []).unwrap();
    let image = parse_images(&package, &settings.sdk_dir).pop().unwrap();
    assert_eq!(image.directory.as_deref(), Some(dir.as_path()));
    let id = settings
        .create_device(&image, &DeviceSpec::default(), &Job::default())
        .unwrap();
    let index = fs::read_to_string(settings.avd_dir().join(format!("{id}.ini"))).unwrap();
    assert!(index.contains("target=android-37.2"));
}

#[test]
fn import_complete_directory_and_single_system_image_preserves_source() {
    let temp = tempfile::tempdir().unwrap();
    let settings = settings(temp.path());
    let source = temp.path().join("source");
    fixture(&source);
    let image = inspect_image(&source).unwrap();
    let copied = settings
        .import_image(&source, None, &Job::default())
        .unwrap();
    assert_eq!(fs::read(copied.join("vendor.img")).unwrap(), b"vendor.img");
    assert!(inspect_image(&copied).is_ok());
    assert_eq!(inspect_image(&copied).unwrap().description, "source");
    let replacement = temp.path().join("replacement.img");
    fs::write(&replacement, b"my system").unwrap();
    let copied = settings
        .import_image(&replacement, Some(&image), &Job::default())
        .unwrap();
    assert_eq!(fs::read(copied.join("system.img")).unwrap(), b"my system");
    assert_eq!(
        inspect_image(&copied).unwrap().description,
        "replacement.img"
    );
    assert_eq!(fs::read(source.join("system.img")).unwrap(), b"system.img");
    assert!(settings
        .import_image(&replacement, None, &Job::default())
        .is_err());
}

#[test]
fn rejects_incomplete_images_invalid_resources_and_cancelled_imports() {
    let temp = tempfile::tempdir().unwrap();
    let settings = settings(temp.path());
    let source = temp.path().join("source");
    fixture(&source);
    let image = inspect_image(&source).unwrap();
    let spec = DeviceSpec {
        name: "bad\ninjection=x".into(),
        ..Default::default()
    };
    assert!(settings
        .create_device(&image, &spec, &Job::default())
        .is_err());
    let spec = DeviceSpec {
        ram_mb: 0,
        ..Default::default()
    };
    assert!(settings
        .create_device(&image, &spec, &Job::default())
        .is_err());
    assert!(!settings.avd_dir().exists());
    let spec = DeviceSpec {
        disk_gb: 4,
        ..Default::default()
    };
    assert!(settings
        .create_device(&image, &spec, &Job::default())
        .unwrap_err()
        .contains("6 GiB"));
    let job = Job::default();
    job.cancel();
    assert!(settings.import_image(&source, None, &job).is_err());
    assert_eq!(
        fs::read_dir(settings.sdk_dir.join("droidpilot-images"))
            .unwrap()
            .count(),
        0
    );
    fs::remove_file(source.join("kernel-ranchu")).unwrap();
    assert!(inspect_image(&source).unwrap_err().contains("内核"));
}

#[test]
fn parses_current_cli_tables_and_rejects_changed_protocol() {
    let text = "AVD ID                   AVD Name                      API Level      Status         Serial\nPixel_Fold               Pixel Fold                    android-34     Offline\nDP_Test                  测试机                        android-31     Running        emulator-5554\n";
    let devices = parse_devices(text).unwrap();
    assert_eq!(devices[0].name, "Pixel Fold");
    assert!(!devices[0].running());
    assert!(devices[1].running());
    assert_eq!(devices[1].serial.as_deref(), Some("emulator-5554"));
    assert!(parse_devices("new protocol").is_err());
    let spaced = parse_devices("AVD ID  AVD Name  API Level  Status  Serial\nDP_Test  My  android-preview  Phone  android-31  Offline\n").unwrap();
    assert_eq!(spaced[0].name, "My  android-preview  Phone");
    assert_eq!(spaced[0].api, "android-31");
    assert!(!spaced[0].running());
    assert!(spaced[0].serial.is_none());
    assert!(parse_devices(
        "AVD ID  AVD Name  API Level  Status  Serial\nDP_Test  Phone  Offline\n"
    )
    .is_err());
    let long_name = "A".repeat(80);
    assert!(device_id(&long_name).len() < 25);
    assert_eq!(device_id(&long_name), device_id(&long_name));
    let text = "Installed packages:\n  system-images/android-31/google_apis/x86_64   9.0.0  Test\nAvailable packages:\n  system-images/android-37.2/google_apis/arm64-v8a   8.0.0   Test\n  system-images/../../x86_64  1.0\n";
    assert_eq!(parse_images(text, Path::new("/sdk")).len(), 2);
    assert!(parse_package("system-images/android-31/../x86_64").is_none());
    assert!(!valid_id("--help"));
}

#[test]
fn command_completion_does_not_wait_for_inherited_emulator_output_handles() {
    #[cfg(windows)]
    let mut cmd = command("cmd.exe");
    #[cfg(windows)]
    cmd.args([
        "/d",
        "/c",
        "start /b ping.exe -n 4 127.0.0.1 >nul & echo complete",
    ]);
    #[cfg(unix)]
    let mut cmd = command("sh");
    #[cfg(unix)]
    cmd.args(["-c", "(sleep 3) & printf complete"]);
    let start = Instant::now();
    let result = run(cmd, &Job::default(), Duration::from_secs(5)).unwrap();
    assert!(result.contains("complete"));
    assert!(start.elapsed() < Duration::from_secs(2));
}

#[test]
#[ignore = "requires the official Android CLI and a complete local system image; optional disposable emulator boot"]
fn live_current_android_cli_creates_lists_starts_stops_and_removes_custom_avd() {
    let temp = tempfile::tempdir().unwrap();
    let cli = PathBuf::from(std::env::var_os("DROIDPILOT_ANDROID_CLI").expect("CLI path"));
    let sdk = PathBuf::from(std::env::var_os("DROIDPILOT_ANDROID_SDK").expect("SDK path"));
    let source =
        PathBuf::from(std::env::var_os("DROIDPILOT_ANDROID_IMAGE").expect("image directory"));
    let settings = Settings {
        tool_dir: cli.parent().unwrap().into(),
        sdk_dir: sdk,
        ..settings(temp.path())
    };
    assert_eq!(settings.cli_path(), cli);
    let job = Job::default();
    println!("CLI {}", settings.version(&job).unwrap());
    let empty = settings.list_devices(&job).unwrap();
    assert!(empty.is_empty(), "ANDROID_USER_HOME must isolate the test");
    let base_image = inspect_image(&source).unwrap();
    let image = if std::env::var_os("DROIDPILOT_TEST_ANDROID_IMPORT").is_some() {
        let mut importer = Settings {
            sdk_dir: temp.path().join("import-sdk"),
            ..settings.clone()
        };
        let directory = importer
            .import_image(&source.join("system.img"), Some(&base_image), &job)
            .unwrap();
        importer.custom_images.push(directory.clone());
        let images = importer.list_images(false, &job).unwrap();
        assert_eq!(
            images
                .iter()
                .filter(|i| i.directory.as_ref() == Some(&directory))
                .count(),
            1
        );
        inspect_image(&directory).unwrap()
    } else {
        base_image
    };
    let spec = DeviceSpec {
        name: "DroidPilot CLI Smoke".into(),
        ram_mb: 2048,
        disk_gb: 8,
        width: 720,
        height: 1280,
        density: 320,
        ..Default::default()
    };
    let id = settings.create_device(&image, &spec, &job).unwrap();
    let result = (|| -> Result<()> {
        let devices = settings.list_devices(&job)?;
        if devices.len() != 1 || devices[0].id != id {
            return Err(format!("created AVD not found: {devices:?}"));
        }
        if std::env::var_os("DROIDPILOT_TEST_ANDROID_START").is_some() {
            settings.cli(&["emulator", "start", &id, "--cold", "--headless"], &job)?;
            let devices = settings.list_devices(&job)?;
            if !devices[0].running() {
                return Err(format!("AVD did not report running: {devices:?}"));
            }
            let serial = devices[0]
                .serial
                .as_deref()
                .ok_or("running emulator has no serial")?;
            for (args, expected) in [
                (
                    vec!["-s", serial, "shell", "getprop", "sys.boot_completed"],
                    "1",
                ),
                (vec!["-s", serial, "shell", "wm", "size"], "720x1280"),
                (vec!["-s", serial, "shell", "wm", "density"], "320"),
                (
                    vec![
                        "-s",
                        serial,
                        "shell",
                        "cat",
                        "/sys/devices/system/cpu/present",
                    ],
                    "0-3",
                ),
            ] {
                let output = crate::run_adb(&args)?;
                let text = String::from_utf8_lossy(&output.stdout);
                if !output.status.success() || !text.contains(expected) {
                    return Err(format!("device check {args:?}: {text}"));
                }
                println!("{args:?}: {}", text.trim());
            }
            let memory = crate::run_adb(&["-s", serial, "shell", "cat", "/proc/meminfo"])?;
            let memory = String::from_utf8_lossy(&memory.stdout);
            let total = memory
                .lines()
                .find(|l| l.starts_with("MemTotal:"))
                .and_then(|l| l.split_whitespace().nth(1))
                .and_then(|n| n.parse::<u64>().ok())
                .ok_or("missing MemTotal")?;
            if !(1536 * 1024..=2048 * 1024).contains(&total) {
                return Err(format!("unexpected RAM: {total} KiB"));
            }
            let storage = crate::run_adb(&["-s", serial, "shell", "df", "-k", "/data"])?;
            let storage = String::from_utf8_lossy(&storage.stdout);
            let blocks = storage
                .lines()
                .nth(1)
                .and_then(|l| l.split_whitespace().nth(1))
                .and_then(|n| n.parse::<u64>().ok())
                .ok_or("missing /data size")?;
            if !(7 * 1024 * 1024..=9 * 1024 * 1024).contains(&blocks) {
                return Err(format!("unexpected /data size: {storage}"));
            }
            println!("MemTotal={total} KiB; /data={blocks} KiB");
            let rejected = settings.lifecycle("remove", &id, false, &job).unwrap_err();
            assert!(rejected.contains("先停止"));
            settings.lifecycle("stop", &id, false, &job)?;
            thread::sleep(Duration::from_secs(3));
        }
        Ok(())
    })();
    if std::env::var_os("DROIDPILOT_TEST_ANDROID_START").is_some() {
        let _ = settings.lifecycle("stop", &id, false, &Job::default());
    }
    let removed = settings.lifecycle("remove", &id, false, &Job::default());
    println!("{}", job.text());
    result.unwrap();
    removed.unwrap();
    assert!(settings.list_devices(&Job::default()).unwrap().is_empty());
}
