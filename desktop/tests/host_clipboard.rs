//! Opt-in system clipboard regression. Run Linux under Xvfb and macOS on a disposable runner.
//! A separate executable keeps AppKit on the macOS main thread.
use gpui::ClipboardItem;

#[cfg(windows)]
fn use_private_clipboard() {
    use std::ptr::null;
    use windows_sys::Win32::System::StationsAndDesktops::{
        CreateDesktopW, CreateWindowStationW, GetProcessWindowStation, SetProcessWindowStation,
        SetThreadDesktop,
    };
    // Window stations have separate clipboards. This test process owns these handles until exit.
    unsafe {
        let station = CreateWindowStationW(null(), 0, 0x10000000, null());
        assert!(!station.is_null() && station != GetProcessWindowStation());
        assert_ne!(SetProcessWindowStation(station), 0);
        let name: Vec<u16> = "DroidPilotClipboard\0".encode_utf16().collect();
        let desktop = CreateDesktopW(name.as_ptr(), null(), null(), 0, 0x10000000, null());
        assert!(!desktop.is_null());
        assert_ne!(SetThreadDesktop(desktop), 0);
    }
}

fn main() {
    if std::env::var_os("DROIDPILOT_TEST_HOST_CLIPBOARD").is_none() {
        return;
    }
    #[cfg(windows)]
    use_private_clipboard();
    let platform = gpui_platform::current_platform(cfg!(windows));
    #[cfg(not(target_os = "linux"))]
    {
        check_text(platform.as_ref());
        let (_temp, path, _owner) = external_file();
        let clipboard = platform.read_from_clipboard().expect("native clipboard");
        let paths = clipboard
            .entries()
            .iter()
            .find_map(|entry| match entry {
                gpui::ClipboardEntry::ExternalPaths(files) => Some(files.paths()),
                _ => None,
            })
            .expect("file list on the native clipboard");
        assert_eq!(paths.len(), 1);
        // The OS can expand short Windows names or resolve macOS temporary-directory symlinks.
        assert_eq!(
            paths[0].canonicalize().unwrap(),
            path.canonicalize().unwrap()
        );
    }
    #[cfg(target_os = "linux")]
    gpui::Application::with_platform(platform.clone()).run(move |cx| {
        use gpui::AppContext;
        cx.open_window(Default::default(), |_w, cx| cx.new(|_| gpui::Empty))
            .unwrap();
        check_text(platform.as_ref());
        // X11 delivers requests from other clipboard clients through GPUI's event loop.
        let read = cx.background_executor().spawn(async {
            let (_temp, path, mut owner) = external_file();
            assert_eq!(owner.get().file_list().unwrap(), vec![path]);
        });
        cx.spawn(async move |cx| {
            read.await;
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
    println!("Native text, file metadata and system file list passed.");
}

const TEXT: &str = "第一行 📋\nsecond line";

fn check_text(platform: &dyn gpui::Platform) {
    let metadata = "DroidPilot/file/test";
    platform.write_to_clipboard(ClipboardItem::new_string_with_metadata(
        TEXT.into(),
        metadata.into(),
    ));
    let read = platform
        .read_from_clipboard()
        .expect("native text clipboard");
    assert_eq!(read.text().as_deref(), Some(TEXT));
    assert_eq!(read.metadata().map(String::as_str), Some(metadata));
}

fn external_file() -> (tempfile::TempDir, std::path::PathBuf, arboard::Clipboard) {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("file 资料.txt");
    std::fs::write(&path, TEXT).unwrap();
    let mut files = arboard::Clipboard::new().unwrap();
    assert_eq!(files.get_text().unwrap(), TEXT);
    files.set().file_list(&[&path]).unwrap();
    (temp, path, files)
}
