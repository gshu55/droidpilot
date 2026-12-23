//! Opt-in test for the native Windows renderer and two disposable Android emulators.
use super::Mirror;
use crate::{
    Desktop, initialize_at, open_device, open_tools,
    storage::Location,
    stream::Streams,
    style::Mode,
    transfers::{ApkChoice, Job, Preferences, State, Transfers},
    workspace::Tab,
};
use droidpilot_device::{AdbDevice, list_devices, run_adb};
use gpui::{
    App, AppContext, AsyncApp, Keystroke, MouseButton, MouseDownEvent, MouseUpEvent, Pixels,
    PlatformInput, Point, QuitMode, Render, Window, WindowHandle, point, px,
};
use std::{
    cell::RefCell,
    io,
    path::PathBuf,
    rc::Rc,
    time::{Duration, Instant},
};

fn ensure(condition: bool, message: &str) -> gpui::Result<()> {
    if condition {
        Ok(())
    } else {
        Err(io::Error::other(message).into())
    }
}

fn foreground(serial: &str) -> gpui::Result<String> {
    let out = run_adb(&["-s", serial, "shell", "dumpsys", "activity", "activities"])
        .map_err(io::Error::other)?;
    let text = String::from_utf8_lossy(&out.stdout);
    text.lines()
        .find(|line| line.contains("mResumedActivity:") || line.contains("topResumedActivity="))
        .map(str::to_owned)
        .ok_or_else(|| io::Error::other("missing resumed activity").into())
}

async fn ready(handle: WindowHandle<Mirror>, cx: &mut AsyncApp) -> gpui::Result<()> {
    let start = Instant::now();
    loop {
        let (painted, error) = handle.read_with(cx, |view, _| {
            (view.drawn.borrow().is_some(), view.error.clone())
        })?;
        if let Some(error) = error {
            return Err(io::Error::other(error).into());
        }
        if painted {
            return Ok(());
        }
        ensure(
            start.elapsed() < Duration::from_secs(35),
            "timed out waiting for the first painted frame",
        )?;
        cx.background_executor()
            .timer(Duration::from_millis(60))
            .await;
    }
}

pub(crate) fn save_preview<V: Render>(
    handle: WindowHandle<V>,
    name: &str,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    cx.update_window(handle.into(), |_, win, cx| win.draw(cx).clear(cx))?;
    let image = handle.update(cx, |_, win, _| win.render_to_image())??;
    ensure(
        image.width() > 100 && image.height() > 100,
        "empty window preview",
    )?;
    if let Some(dir) = std::env::var_os("DROIDPILOT_PREVIEW_DIR") {
        let dir = PathBuf::from(dir);
        std::fs::create_dir_all(&dir)?;
        image.save(dir.join(name))?;
    }
    if matches!(name, "portrait.png" | "landscape.png") {
        let bright = image
            .enumerate_pixels()
            .filter(|(x, _, p)| *x < image.width() * 4 / 5 && *p.0[..3].iter().max().unwrap() > 75)
            .count();
        ensure(
            bright > (image.width() * image.height() / 100) as usize,
            "device picture missing from rendered window",
        )?;
    }
    Ok(())
}

fn move_pointer(win: &mut Window, position: Point<Pixels>, cx: &mut App) {
    win.dispatch_event(
        PlatformInput::MouseMove(gpui::MouseMoveEvent {
            position,
            pressed_button: None,
            modifiers: Default::default(),
        }),
        cx,
    );
}

pub(crate) fn click_at<V: Render>(
    handle: WindowHandle<V>,
    position: Point<Pixels>,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    click_count_at(handle, position, 1, cx)
}

pub(crate) fn click_count_at<V: Render>(
    handle: WindowHandle<V>,
    position: Point<Pixels>,
    click_count: usize,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    cx.update_window(handle.into(), |_, win, cx| {
        // A real window can throttle frames while another native window covers it.
        win.draw(cx).clear(cx);
        move_pointer(win, position, cx);
        win.dispatch_event(
            PlatformInput::MouseDown(MouseDownEvent {
                button: MouseButton::Left,
                position,
                modifiers: Default::default(),
                click_count,
                first_mouse: false,
            }),
            cx,
        );
        win.dispatch_event(
            PlatformInput::MouseUp(MouseUpEvent {
                button: MouseButton::Left,
                position,
                modifiers: Default::default(),
                click_count,
            }),
            cx,
        );
    })
}

fn click_home(handle: WindowHandle<Mirror>, in_video: bool, cx: &mut AsyncApp) -> gpui::Result<()> {
    let position = handle.update(cx, |mirror, win, _| {
        if in_video && let Some(frame) = mirror.drawn.borrow().as_ref() {
            let area = frame.bounds;
            point(
                area.left() + area.size.width * 0.5,
                area.top() + area.size.height * 0.965,
            )
        } else {
            point(
                win.viewport_size().width - px(crate::style::RAIL_WIDTH * 0.5),
                crate::titlebar::mirror_height(win) + px(70.),
            )
        }
    })?;
    click_at(handle, position, cx)
}

pub(crate) fn key<V: Render>(
    handle: WindowHandle<V>,
    key: &'static str,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    cx.update_window(handle.into(), |_, w, cx| {
        w.draw(cx).clear(cx);
        w.dispatch_keystroke(Keystroke::parse(key).unwrap(), cx);
    })
}

pub(crate) fn type_text(text: &str, win: &mut Window, cx: &mut App) {
    for ch in text.chars() {
        let key = ch.to_string();
        win.dispatch_keystroke(
            Keystroke {
                modifiers: Default::default(),
                key: key.clone(),
                key_char: Some(key),
            },
            cx,
        );
    }
}

async fn wait_for_home(serial: &str, cx: &mut AsyncApp) -> gpui::Result<()> {
    let start = Instant::now();
    loop {
        let activity = foreground(serial)
            .map_err(|e| e.to_string())
            .unwrap_or_else(|e| e);
        if activity.to_ascii_lowercase().contains("launcher") {
            break;
        }
        ensure(
            start.elapsed() < Duration::from_secs(8),
            &format!("Home did not reach {serial}: {activity}"),
        )?;
        cx.background_executor()
            .timer(Duration::from_millis(100))
            .await;
    }
    Ok(())
}

async fn scenario(devices: [AdbDevice; 2], cx: &mut AsyncApp) -> gpui::Result<()> {
    let manager = cx.update(|cx| cx.global::<Desktop>().manager.unwrap());
    for device in &devices {
        manager.update(cx, |_, window, cx| open_device(device.clone(), window, cx))??;
    }
    let [a, b] = cx.update(|cx| {
        devices
            .each_ref()
            .map(|d| cx.global::<Desktop>().devices[&d.serial])
    });
    ready(a, cx).await?;
    ready(b, cx).await?;
    manager.update(cx, |_, window, cx| {
        open_device(devices[0].clone(), window, cx)
    })??;
    ensure(
        cx.update(|cx| {
            cx.windows().len() == 3
                && cx.global::<Desktop>().devices[&devices[0].serial].window_id() == a.window_id()
        }),
        "duplicate window opened",
    )?;
    save_preview(manager, "devices.png", cx)?;
    cx.background_executor()
        .timer(Duration::from_millis(350))
        .await;
    save_preview(a, "portrait.png", cx)?;
    save_preview(b, "landscape.png", cx)?;
    if std::env::var_os("DROIDPILOT_PREVIEW_DIR").is_some() {
        cx.update_window(a.into(), |_, win, cx| {
            win.draw(cx).clear(cx);
            let x = win.viewport_size().width - px(crate::style::RAIL_WIDTH * 0.5);
            move_pointer(
                win,
                point(x, crate::titlebar::mirror_height(win) + px(142.)),
                cx,
            );
        })?;
        cx.background_executor()
            .timer(Duration::from_millis(800))
            .await;
        save_preview(a, "toolbar-hover.png", cx)?;
    }
    let mode = run_adb(&[
        "-s",
        &devices[0].serial,
        "shell",
        "settings",
        "get",
        "secure",
        "navigation_mode",
    ])
    .map_err(io::Error::other)?;
    let windows = run_adb(&[
        "-s",
        &devices[0].serial,
        "shell",
        "dumpsys",
        "window",
        "windows",
    ])
    .map_err(io::Error::other)?;
    let has_nav_bar = String::from_utf8_lossy(&windows.stdout)
        .lines()
        .any(|line| line.contains("Window{") && line.contains("NavigationBar"));
    let portrait_nav = has_nav_bar
        && a.read_with(cx, |v, _| {
            v.picture
                .as_ref()
                .is_some_and(|f| f.size(0).height > f.size(0).width)
        })?
        && String::from_utf8_lossy(&mode.stdout).trim() == "0";
    click_home(a, portrait_nav, cx)?;
    println!(
        "First Home input used {}",
        if portrait_nav {
            "a tap inside the scaled Android picture"
        } else {
            "the device toolbar"
        }
    );
    wait_for_home(&devices[0].serial, cx).await?;
    ensure(
        foreground(&devices[1].serial)?.contains("com.android.settings"),
        "input crossed windows",
    )?;
    a.update(cx, |_, win, _| win.remove_window())?;
    cx.background_executor()
        .timer(Duration::from_millis(200))
        .await;
    ensure(
        cx.update(|cx| cx.global::<Desktop>().devices.len() == 1),
        "closed window retained",
    )?;
    click_home(b, false, cx)?;
    wait_for_home(&devices[1].serial, cx).await?;
    manager.update(cx, |_, win, cx| open_device(devices[0].clone(), win, cx))??;
    let reopened = cx.update(|cx| cx.global::<Desktop>().devices[&devices[0].serial]);
    ensure(
        reopened.window_id() != a.window_id(),
        "stale window reused after close",
    )?;
    ready(reopened, cx).await?;
    if let Some(apk) = std::env::var_os("DROIDPILOT_TEST_APK") {
        file_and_terminal_windows(&devices, reopened, PathBuf::from(apk), cx).await?;
    }
    if std::env::var_os("DROIDPILOT_TEST_CONTROLS").is_some() {
        hidden_rotation(reopened, b, &devices[0].serial, cx).await?;
        device_controls(&devices, reopened, b, cx).await?;
    }
    if let Some(apk) = std::env::var_os("DROIDPILOT_TEST_GESTURES_APK") {
        // The media-controls scenario closes the second mirror to test MP4 finalization.
        manager.update(cx, |_, w, cx| open_device(devices[1].clone(), w, cx))??;
        let second = cx.update(|cx| cx.global::<Desktop>().devices[&devices[1].serial]);
        ready(second, cx).await?;
        gesture_windows(&devices, reopened, second, PathBuf::from(apk), cx).await?;
    }
    println!(
        "Two device windows painted, duplicate activated, Home isolated, survivor controlled, closed device reopened."
    );
    Ok(())
}

#[test]
#[ignore = "requires a Windows desktop and two disposable ADB emulators"]
fn live_windows() {
    let serials = std::env::var("DROIDPILOT_TEST_SERIALS").unwrap();
    let ids: Vec<_> = serials.split(',').map(str::trim).collect();
    assert!(ids.len() == 2 && ids[0] != ids[1] && ids.iter().all(|id| id.starts_with("emulator-")));
    let roster = list_devices().unwrap();
    let devices = [ids[0], ids[1]].map(|id| {
        roster
            .iter()
            .find(|d| d.serial == id && d.status == "device")
            .unwrap()
            .clone()
    });
    for d in &devices {
        for args in [
            vec!["shell", "input", "keyevent", "KEYCODE_WAKEUP"],
            vec!["shell", "wm", "dismiss-keyguard"],
            vec![
                "shell",
                "am",
                "start",
                "-W",
                "-a",
                "android.settings.SETTINGS",
            ],
        ] {
            let mut command = vec!["-s", d.serial.as_str()];
            command.extend(args);
            assert!(run_adb(&command).unwrap().status.success());
        }
        assert!(
            foreground(&d.serial)
                .unwrap()
                .contains("com.android.settings")
        );
    }
    let streams = Rc::new(RefCell::new(Streams::default()));
    let jobs = streams.clone();
    let (report, result) = std::sync::mpsc::channel();
    gpui_platform::application()
        .with_quit_mode(QuitMode::LastWindowClosed)
        .run(move |cx| {
            let config = tempfile::tempdir().unwrap();
            initialize_at(cx, jobs, config.path().join("preferences.json"));
            crate::show_manager(cx).unwrap();
            cx.spawn(async move |cx| {
                let _keep_config = config;
                let verdict = scenario(devices, cx).await.map_err(|e| e.to_string());
                report.send(verdict).unwrap();
                cx.update(|cx| {
                    for window in cx.windows() {
                        window.update(cx, |_, w, _| w.remove_window()).unwrap();
                    }
                });
            })
            .detach();
        });
    streams.borrow_mut().shutdown();
    result.recv().unwrap().unwrap();
}

async fn tick(cx: &AsyncApp) {
    cx.background_executor()
        .timer(Duration::from_millis(120))
        .await;
}

#[test]
#[ignore = "requires a Windows desktop and authorized devices with native-resolution H.264 encoders"]
fn live_device_display_fit() {
    let roster = list_devices().unwrap();
    let serials = std::env::var("DROIDPILOT_TEST_SERIALS").unwrap();
    let devices: Vec<_> = serials
        .split(',')
        .map(|serial| {
            let device = roster
                .iter()
                .find(|d| d.serial == serial.trim() && d.status == "device")
                .unwrap();
            let capture = run_adb(&["-s", &device.serial, "exec-out", "screencap", "-p"]).unwrap();
            assert!(capture.status.success());
            let screen = image::load_from_memory(&capture.stdout).unwrap();
            (device.clone(), screen)
        })
        .collect();
    let streams = Rc::new(RefCell::new(Streams::default()));
    let jobs = streams.clone();
    let (report, result) = std::sync::mpsc::channel();
    gpui_platform::application()
        .with_quit_mode(QuitMode::Explicit)
        .run(move |cx| {
            let config = tempfile::tempdir().unwrap();
            initialize_at(cx, jobs, config.path().join("preferences.json"));
            crate::show_manager(cx).unwrap();
            cx.spawn(async move |cx| {
                let _config = config;
                let check = check_device_displays(devices, cx).await;
                report.send(check.map_err(|e| e.to_string())).unwrap();
                cx.update(|cx| cx.quit());
            })
            .detach();
        });
    streams.borrow_mut().shutdown();
    result.recv().unwrap().unwrap();
}

async fn check_device_displays(
    devices: Vec<(AdbDevice, image::DynamicImage)>,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    let manager = cx.read_global::<Desktop, _>(|d, _| d.manager.unwrap());
    let manager_size = manager.update(cx, |_, window, _| window.viewport_size())?;
    let mut previous: Option<(WindowHandle<Mirror>, gpui::Size<Pixels>)> = None;
    let dir = std::env::var_os("DROIDPILOT_PREVIEW_DIR").map(PathBuf::from);
    for (i, (device, screen)) in devices.into_iter().enumerate() {
        manager.update(cx, |_, w, cx| open_device(device.clone(), w, cx))??;
        let handle = cx.read_global::<Desktop, _>(|d, _| d.devices[&device.serial]);
        ready(handle, cx).await?;
        let image = handle.read_with(cx, |view, _| view.picture.clone().unwrap())?;
        let (w, h) = super::dimensions(&image);
        println!(
            "Device {i}: Android {}x{}, decoded {w}x{h}",
            screen.width(),
            screen.height()
        );
        if let Some(dir) = &dir {
            std::fs::create_dir_all(dir)?;
            screen.save(dir.join(format!("android-{i}.png")))?;
            super::save_frame(&image, &dir.join(format!("decoded-{i}.png")), true)
                .map_err(io::Error::other)?;
        }
        // Real encoders can round the requested dimensions to a multiple of 8 or 16.
        ensure(
            u32::from(w).abs_diff(screen.width()) < 16
                && u32::from(h).abs_diff(screen.height()) < 16,
            "capture did not use this device's native display resolution",
        )?;
        for (label, requested) in [
            ("initial", None),
            ("narrow", Some((420., 560.))),
            ("wide", Some((800., 320.))),
        ] {
            if let Some((width, height)) = requested {
                handle.update(cx, |_, win, _| {
                    win.resize(gpui::size(px(width), px(height)))
                })?;
            }
            tick(cx).await;
            save_preview(handle, &format!("window-{i}-{label}.png"), cx)?;
            handle.update(cx, |view, window, _| {
                let viewport = window.viewport_size();
                let title = crate::titlebar::mirror_height(window);
                let available = gpui::size(
                    viewport.width - px(crate::style::RAIL_WIDTH),
                    viewport.height - title,
                );
                let rect = view.drawn.borrow().as_ref().unwrap().bounds;
                println!(
                    "  {label}: viewport {viewport:?}, picture {rect:?}, scale {}",
                    window.scale_factor()
                );
                let gap = available - rect.size;
                if requested.is_none()
                    && viewport.width > px(246.)
                    && viewport.height > px(226.)
                    && !window.is_fullscreen()
                    && !window.is_maximized()
                {
                    ensure(
                        gap.width.max(gap.height) <= px(2.),
                        "the device window was not fitted to its first frame",
                    )?;
                }
                ensure(
                    gap.width >= -px(1.)
                        && gap.height >= -px(1.)
                        && gap.width.min(gap.height) <= px(1.)
                        && (rect.left() - gap.width * 0.5).abs() <= px(1.)
                        && (rect.top() - title - gap.height * 0.5).abs() <= px(1.)
                        && (rect.size.width - rect.size.height * (f32::from(w) / f32::from(h)))
                            .abs()
                            <= px(1.),
                    "picture must fit the available area, centered and in the device aspect ratio",
                )?;
                let last = point(rect.right() - px(0.01), rect.bottom() - px(0.01));
                ensure(
                    super::video_point(rect, (w, h), rect.origin, false) == Some((0, 0))
                        && super::video_point(rect, (w, h), last, false)
                            == Some((i32::from(w) - 1, i32::from(h) - 1)),
                    "the edges of the picture must map to the edges of the device",
                )
            })??;
        }
        ensure(
            manager.update(cx, |_, window, _| window.viewport_size())? == manager_size,
            "device capture resized the manager",
        )?;
        if let Some((other, expected)) = previous {
            ensure(
                other.update(cx, |_, window, _| window.viewport_size())? == expected,
                "device capture resized a different mirror",
            )?;
        }
        previous = Some((
            handle,
            handle.update(cx, |_, window, _| window.viewport_size())?,
        ));
    }
    Ok(())
}

#[path = "gesture_window_tests.rs"]
mod gestures;
use gestures::gesture_windows;

// Developers can isolate shell input while using the PC. The dedicated Windows
// runner keeps its normal desktop so the real Explorer tray can be exercised.
pub(crate) fn use_test_desktop() {
    use std::ptr::null;
    use windows_sys::Win32::{
        Foundation::GENERIC_ALL,
        System::StationsAndDesktops::{CreateDesktopW, SetThreadDesktop},
    };
    if std::env::var_os("DROIDPILOT_TEST_PRIVATE_DESKTOP").is_none() {
        return;
    }
    let name: Vec<_> = format!("DroidPilotTests-{}\0", std::process::id())
        .encode_utf16()
        .collect();
    // The test owns the desktop handle until process exit. Never switch the
    // interactive desktop; only associate this thread before creating windows.
    unsafe {
        let desktop = CreateDesktopW(name.as_ptr(), null(), null(), 0, GENERIC_ALL, null());
        assert!(!desktop.is_null(), "{}", io::Error::last_os_error());
        assert_ne!(
            SetThreadDesktop(desktop),
            0,
            "{}",
            io::Error::last_os_error()
        );
    }
}

#[test]
#[ignore = "requires an interactive Windows desktop and PowerShell"]
fn native_terminal_colors() {
    use_test_desktop();
    let (send, recv) = std::sync::mpsc::channel();
    gpui_platform::application()
        .with_quit_mode(QuitMode::Explicit)
        .run(move |cx| {
            let temp = tempfile::tempdir().unwrap();
            initialize_at(cx, Default::default(), temp.path().join("prefs.json"));
            crate::show_manager(cx).unwrap();
            cx.spawn(async move |cx| {
                let result = check_terminal_colors(temp.path(), cx).await;
                send.send(result.map_err(|e| e.to_string())).unwrap();
                cx.update(crate::tray::quit);
            })
            .detach();
        });
    recv.recv().unwrap().unwrap();
}

async fn check_terminal_colors(temp: &std::path::Path, cx: &mut AsyncApp) -> gpui::Result<()> {
    let script = temp.join("colors.ps1");
    std::fs::write(
        &script,
        r#"$e = [char]27
Set-Location $PSScriptRoot
function global:prompt { 'PS DroidPilot> ' }
[Console]::Write("${e}[2J${e}[H${e}[32mPS DroidPilot> ${e}[93mGet-ChildItem ${e}[36m-Path ${e}[38;2;206;145;120m'C:\test'${e}[0m`r`n")
[Console]::Write("${e}[37;40m White text on black ${e}[0m  ${e}[30;47m Black text on white ${e}[0m`r`n")
[Console]::Write("${e}[38;5;226m256-color yellow${e}[0m  ${e}[38;2;255;255;0mTruecolor yellow${e}[0m`r`n")
[Console]::Write("${e}[38;5;238mInline prediction${e}[0m  ${e}[2;36mDim cyan${e}[0m`r`n`r`n")
[IO.File]::WriteAllText((Join-Path $PSScriptRoot 'ready'), 'ok')
"#,
    )?;
    let manager = cx.update(|app| app.global::<Desktop>().manager.unwrap());
    manager.update(cx, |m, w, cx| {
        w.activate_window();
        m.open_terminal(None, w, cx);
    })?;
    cx.background_executor()
        .timer(Duration::from_millis(1600))
        .await;
    cx.update_window(manager.into(), |_, w, cx| {
        type_text(&format!("& '{}'", script.display()), w, cx);
        w.dispatch_keystroke(Keystroke::parse("enter").unwrap(), cx);
    })?;
    let deadline = Instant::now() + Duration::from_secs(15);
    while !temp.join("ready").exists() {
        ensure(
            Instant::now() < deadline,
            "terminal color sample did not execute",
        )?;
        tick(cx).await;
    }
    cx.update_window(manager.into(), |_, w, cx| {
        type_text("Get-ChildItem -Path \"$env:TEMP\" # terminal input", w, cx);
    })?;
    for (mode, name) in [
        (Mode::Light, "terminal-light.png"),
        (Mode::Dark, "terminal-dark.png"),
    ] {
        cx.update(|app| {
            let mut prefs = app.global::<Desktop>().preferences.clone();
            prefs.mode = mode;
            crate::save_preferences(prefs, app)
        })
        .map_err(io::Error::other)?;
        tick(cx).await;
        save_preview(manager, name, cx)?;
        let image = manager.update(cx, |_, w, _| w.render_to_image())??;
        let count = |rgb: [u8; 3]| image.pixels().filter(|p| p.0[..3] == rgb).count();
        ensure(
            count([0x33, 0x39, 0x42]) > 100 && count([0xe4, 0xea, 0xf3]) > 100,
            "terminal recolored the explicit ANSI backgrounds",
        )?;
        let yellow = count([255, 255, 0]);
        ensure(
            if mode == Mode::Light {
                yellow == 0
            } else {
                yellow > 20
            },
            "terminal failed to adapt yellow text to the light background or altered readable dark-theme text",
        )?;
    }
    Ok(())
}

#[test]
#[ignore = "requires an interactive Windows desktop with a system tray"]
fn native_pin_and_tray_restore() {
    use_test_desktop();
    let (send, recv) = std::sync::mpsc::channel();
    gpui_platform::application()
        .with_quit_mode(QuitMode::Explicit)
        .run(move |cx| {
            let temp = tempfile::tempdir().unwrap();
            let instance = crate::instance::Instance::acquire(temp.path(), false)
                .unwrap()
                .unwrap();
            initialize_at(cx, Default::default(), temp.path().join("prefs.json"));
            crate::show_manager(cx).unwrap();
            crate::watch_launches(instance.events.clone(), cx);
            cx.spawn(async move |cx| {
                let _instance = instance;
                let result = check_pin_and_tray(temp.path(), cx).await;
                let quit_requested = result.is_ok();
                send.send(result.map_err(|e| e.to_string())).unwrap();
                if quit_requested {
                    cx.background_executor().timer(Duration::from_secs(8)).await;
                    send.send(Err("tray menu failed to quit the app".into()))
                        .unwrap();
                }
                cx.update(crate::tray::quit);
            })
            .detach();
        });
    recv.recv().unwrap().unwrap();
    if let Ok(timeout) = recv.try_recv() {
        timeout.unwrap();
    }
}

// Dispatch outside handle.update so the platform can re-enter GPUI for the hit test.
fn check_caption(
    manager: WindowHandle<crate::Manager>,
    from_right: f32,
    expected: u32,
    click: bool,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows_sys::Win32::{
        Foundation::POINT,
        Graphics::Gdi::ClientToScreen,
        UI::WindowsAndMessaging::{
            PostMessageW, SendMessageW, WM_NCHITTEST, WM_NCLBUTTONDOWN, WM_NCLBUTTONUP,
        },
    };
    let (hwnd, mut pos) = cx.update_window(manager.into(), |_, w, cx| {
        let RawWindowHandle::Win32(raw) = HasWindowHandle::window_handle(w).unwrap().as_raw()
        else {
            unreachable!()
        };
        w.draw(cx).clear(cx);
        let position = point(w.viewport_size().width - px(from_right), px(32.));
        move_pointer(w, position, cx);
        let screen = position * w.scale_factor();
        (
            raw.hwnd.get() as _,
            POINT {
                x: f32::from(screen.x) as i32,
                y: f32::from(screen.y) as i32,
            },
        )
    })?;
    ensure(
        unsafe { ClientToScreen(hwnd, &mut pos) } != 0,
        "titlebar coordinate conversion failed",
    )?;
    let coord = ((pos.y as u16 as isize) << 16) | pos.x as u16 as isize;
    let hit = unsafe { SendMessageW(hwnd, WM_NCHITTEST, 0, coord) } as u32;
    ensure(
        hit == expected,
        &format!("titlebar hit at {from_right} from right returned {hit} instead of {expected}"),
    )?;
    if click {
        for event in [WM_NCLBUTTONDOWN, WM_NCLBUTTONUP] {
            ensure(
                unsafe { PostMessageW(hwnd, event, hit as usize, coord) } != 0,
                "failed to post caption click",
            )?;
        }
    }
    Ok(())
}

async fn check_pin_and_tray(temp: &std::path::Path, cx: &mut AsyncApp) -> gpui::Result<()> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GWL_EXSTYLE, GetWindowLongPtrW, IsIconic, PostMessageW, SC_CLOSE, WM_COMMAND, WM_LBUTTONUP,
        WM_SYSCOMMAND, WS_EX_TOPMOST,
    };
    let close_from_titlebar = |handle: gpui::AnyWindowHandle, cx: &mut AsyncApp| {
        handle.update(cx, |_, w, _| {
            let RawWindowHandle::Win32(raw) = HasWindowHandle::window_handle(w)?.as_raw() else {
                unreachable!()
            };
            ensure(
                unsafe { PostMessageW(raw.hwnd.get() as _, WM_SYSCOMMAND, SC_CLOSE as usize, 0) }
                    != 0,
                "failed to deliver system close command",
            )
        })?
    };
    let manager = cx.update(|app| app.global::<Desktop>().manager.unwrap());
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        HTCAPTION, HTCLIENT, HTCLOSE, HTMAXBUTTON, HTMINBUTTON,
    };
    tick(cx).await;
    let width = manager.update(cx, |_, w, _| f32::from(w.viewport_size().width))?;
    let right = if width < 700. { 37. } else { 45. };
    check_caption(manager, width - 30., HTCAPTION, false, cx)?;
    check_caption(manager, width * 0.5, HTCLIENT, false, cx)?;
    for maximized in [true, false] {
        let right = manager.update(cx, |_, w, _| {
            if w.viewport_size().width < px(700.) {
                37.
            } else {
                45.
            }
        })?;
        check_caption(manager, right + 36., HTMAXBUTTON, true, cx)?;
        let deadline = Instant::now() + Duration::from_secs(5);
        while manager.update(cx, |_, w, _| w.is_maximized())? != maximized {
            ensure(
                Instant::now() < deadline,
                "maximize/restore did not change window state",
            )?;
            tick(cx).await;
        }
    }
    if std::env::var_os("DROIDPILOT_PREVIEW_DIR").is_some() {
        let deadline = Instant::now() + Duration::from_secs(5);
        while manager.read_with(cx, |m, _| m.devices.is_empty())? && Instant::now() < deadline {
            tick(cx).await;
        }
        save_preview(manager, "manager-window-review.png", cx)?;
    }
    let mut peers = Vec::new();
    for id in ["pin-test-A", "pin-test-B"] {
        let handle = cx.update(|app| {
            app.open_window(Default::default(), |w, app| {
                app.new(|cx| {
                    Mirror::new(
                        AdbDevice {
                            serial: id.into(),
                            status: "offline".into(),
                            model: None,
                            usb: false,
                        },
                        w,
                        cx,
                    )
                })
            })
        })?;
        peers.push(handle);
    }
    let [a, b] = [peers[0], peers[1]];
    let pinned = |w: &Window| -> bool {
        let RawWindowHandle::Win32(raw) = HasWindowHandle::window_handle(w).unwrap().as_raw()
        else {
            unreachable!()
        };
        unsafe { GetWindowLongPtrW(raw.hwnd.get() as _, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST != 0 }
    };
    for (handle, expected_a, expected_b) in [(a, true, false), (b, true, true), (a, false, true)] {
        handle.update(cx, |v, w, cx| v.command(super::Tool::Pin, w, cx))?;
        ensure(
            a.update(cx, |_, w, _| pinned(w))? == expected_a
                && b.update(cx, |_, w, _| pinned(w))? == expected_b,
            "native topmost flags differ",
        )?;
    }
    manager.update(cx, |m, w, cx| {
        w.activate_window();
        m.open_terminal(None, w, cx);
    })?;
    cx.background_executor()
        .timer(Duration::from_millis(1600))
        .await;
    let enter = |w: &mut Window, cx: &mut App, command: &str| {
        type_text(command, w, cx);
        w.dispatch_keystroke(Keystroke::parse("enter").unwrap(), cx);
    };
    let ready = temp.join("ready.txt");
    cx.update_window(manager.into(), |_, w, cx| {
        let file = ready.display().to_string().replace('\'', "''");
        let command = format!(
            "$DroidPilotTrayTest = 'session-preserved'; [IO.File]::WriteAllText('{file}',$DroidPilotTrayTest)"
        );
        enter(w, cx, &command)
    })?;
    let deadline = Instant::now() + Duration::from_secs(10);
    while std::fs::read_to_string(&ready).as_deref().ok() != Some("session-preserved") {
        ensure(
            Instant::now() < deadline,
            "shell did not accept input before minimizing",
        )?;
        tick(cx).await;
    }
    let native_manager = manager.update(cx, |_, w, _| {
        let RawWindowHandle::Win32(raw) = HasWindowHandle::window_handle(w).unwrap().as_raw()
        else {
            unreachable!()
        };
        raw.hwnd.get()
    })?;
    check_caption(manager, right + 72., HTMINBUTTON, true, cx)?;
    let deadline = Instant::now() + Duration::from_secs(8);
    while unsafe { IsIconic(native_manager as _) } == 0 {
        ensure(Instant::now() < deadline, "manager did not minimize")?;
        tick(cx).await;
    }
    relaunch(temp, cx).await?;
    let deadline = Instant::now() + Duration::from_secs(8);
    while unsafe { IsIconic(native_manager as _) } != 0 {
        ensure(
            Instant::now() < deadline,
            "second launch did not restore minimized manager",
        )?;
        tick(cx).await;
    }
    ensure(
        cx.update(|app| {
            app.global::<Desktop>().manager == Some(manager) && app.windows().len() == 3
        }),
        "second launch opened another manager or changed device windows",
    )?;
    check_caption(manager, right, HTCLOSE, true, cx)?;
    let deadline = Instant::now() + Duration::from_secs(8);
    while !cx.update(|app| app.global::<Desktop>().hidden_manager.is_some()) {
        ensure(
            Instant::now() < deadline,
            "tray registration/hide timed out",
        )?;
        tick(cx).await;
    }
    ensure(
        b.update(cx, |_, w, _| pinned(w))?,
        "hiding manager changed peer window",
    )?;
    for handle in peers {
        close_from_titlebar(handle.into(), cx)?;
    }
    let deadline = Instant::now() + Duration::from_secs(8);
    while !cx.update(|app| app.windows().is_empty()) {
        ensure(Instant::now() < deadline, "device windows did not close")?;
        tick(cx).await;
    }
    relaunch(temp, cx).await?;
    let deadline = Instant::now() + Duration::from_secs(8);
    let reopened = loop {
        if let Some(handle) = cx.update(|app| app.global::<Desktop>().manager) {
            break handle;
        }
        ensure(
            Instant::now() < deadline,
            "second launch did not restore the stowed manager",
        )?;
        tick(cx).await;
    };
    close_from_titlebar(reopened.into(), cx)?;
    let deadline = Instant::now() + Duration::from_secs(8);
    while !cx
        .update(|app| app.windows().is_empty() && app.global::<Desktop>().hidden_manager.is_some())
    {
        ensure(
            Instant::now() < deadline,
            "relaunched manager did not return to tray",
        )?;
        tick(cx).await;
    }
    let [show, quit] = crate::tray::TEST_MENU_COMMANDS.get();
    ensure(
        show != u32::MAX && quit != u32::MAX && show != quit,
        "missing native tray menu commands",
    )?;
    // tray-icon needs the system cursor to deliver mouse events. Use the native menu on locked desktops.
    let posted = cx.update(|app| unsafe {
        let handle = app.global::<Desktop>().tray.handle.as_ref().unwrap();
        let mut cursor = windows_sys::Win32::Foundation::POINT::default();
        if windows_sys::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut cursor) != 0
            && handle.rect().is_some()
        {
            PostMessageW(handle.window_handle(), 6002, 0, WM_LBUTTONUP as isize)
        } else {
            PostMessageW(handle.window_handle(), WM_COMMAND, show as usize, 0)
        }
    });
    ensure(posted != 0, "failed to deliver tray click")?;
    let deadline = Instant::now() + Duration::from_secs(8);
    let restored = loop {
        if let Some(handle) = cx.update(|app| app.global::<Desktop>().manager) {
            break handle;
        }
        ensure(
            Instant::now() < deadline,
            "tray click did not restore manager",
        )?;
        tick(cx).await;
    };
    let path = temp.join("restored.txt");
    tick(cx).await;
    cx.update_window(restored.into(), |_, w, cx| {
        enter(
            w,
            cx,
            &format!(
                "[IO.File]::WriteAllText('{}',$DroidPilotTrayTest)",
                path.display().to_string().replace('\'', "''")
            ),
        )
    })?;
    let deadline = Instant::now() + Duration::from_secs(10);
    while std::fs::read_to_string(&path).as_deref().ok() != Some("session-preserved") {
        if Instant::now() >= deadline {
            save_preview(restored, "restored-terminal-failure.png", cx)?;
        }
        ensure(
            Instant::now() < deadline,
            "restored terminal lost its shell state or keyboard focus",
        )?;
        tick(cx).await;
    }
    close_from_titlebar(restored.into(), cx)?;
    let deadline = Instant::now() + Duration::from_secs(8);
    while !cx
        .update(|app| app.windows().is_empty() && app.global::<Desktop>().hidden_manager.is_some())
    {
        ensure(
            Instant::now() < deadline,
            "restored manager did not return to tray",
        )?;
        tick(cx).await;
    }
    let posted = cx.update(|app| unsafe {
        let tray = app.global::<Desktop>().tray.handle.as_ref().unwrap();
        PostMessageW(tray.window_handle(), WM_COMMAND, quit as usize, 0)
    });
    ensure(posted != 0, "failed to deliver the tray quit command")
}

async fn relaunch(directory: &std::path::Path, cx: &mut AsyncApp) -> gpui::Result<()> {
    let mut command = crate::instance::tests::secondary(directory);
    let status = cx
        .background_executor()
        .spawn(async move { command.status() })
        .await?;
    ensure(
        status.success(),
        "second application process did not exit successfully",
    )
}

fn device_output(serial: &str, args: &[&str]) -> gpui::Result<String> {
    let mut command = vec!["-s", serial];
    command.extend_from_slice(args);
    let out = run_adb(&command).map_err(io::Error::other)?;
    ensure(out.status.success(), &String::from_utf8_lossy(&out.stderr))?;
    Ok(String::from_utf8(out.stdout)?.trim().to_owned())
}

fn volume(serial: &str) -> gpui::Result<u32> {
    let text = device_output(
        serial,
        &[
            "shell",
            "cmd",
            "media_session",
            "volume",
            "--stream",
            "3",
            "--get",
        ],
    )?;
    let value = text
        .split("volume is ")
        .nth(1)
        .and_then(|s| s.split_whitespace().next())
        .ok_or_else(|| io::Error::other(text.clone()))?;
    Ok(value.parse()?)
}

fn click_rail(handle: WindowHandle<Mirror>, y: f32, cx: &mut AsyncApp) -> gpui::Result<()> {
    let pos = handle.update(cx, |_, win, _| {
        point(
            win.viewport_size().width - px(crate::style::RAIL_WIDTH * 0.5),
            crate::titlebar::mirror_height(win) + px(y),
        )
    })?;
    click_at(handle, pos, cx)
}

fn mirror_size(win: WindowHandle<Mirror>, cx: &AsyncApp) -> gpui::Result<(u16, u16)> {
    win.read_with(cx, |v, _| v.picture.as_deref().map(super::dimensions))?
        .ok_or_else(|| io::Error::other("no device picture").into())
}

async fn hidden_rotation(
    win: WindowHandle<Mirror>,
    peer: WindowHandle<Mirror>,
    serial: &str,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    device_output(serial, &["shell", "wm", "user-rotation", "lock", "0"])?;
    device_output(
        serial,
        &[
            "shell",
            "am",
            "start",
            "-W",
            "-a",
            "android.settings.SETTINGS",
        ],
    )?;
    let start = Instant::now();
    while mirror_size(win, cx)?.0 >= mirror_size(win, cx)?.1 {
        ensure(
            start.elapsed() < Duration::from_secs(8),
            "expected portrait settings fixture",
        )?;
        tick(cx).await;
    }
    let size = mirror_size(win, cx)?;
    win.update(cx, |_, w, _| w.minimize_window())?;
    let start = Instant::now();
    while win.update(cx, |_, w, _| w.is_visible())? {
        ensure(
            start.elapsed() < Duration::from_secs(6),
            "minimize did not change visibility",
        )?;
        tick(cx).await;
    }
    ensure(
        peer.update(cx, |_, w, _| w.is_visible())?,
        "peer lost visibility",
    )?;
    device_output(serial, &["shell", "wm", "user-rotation", "lock", "1"])?;
    let rotated = (size.1, size.0);
    let start = Instant::now();
    while win.read_with(cx, |v, _| v.frame_size)? != Some(rotated) {
        ensure(
            start.elapsed() < Duration::from_secs(10),
            "hidden rotation not received",
        )?;
        tick(cx).await;
    }
    ensure(
        mirror_size(win, cx)? == size,
        "minimized mirror converted the rotated picture",
    )?;
    win.update(cx, |_, w, _| w.activate_window())?;
    let start = Instant::now();
    while mirror_size(win, cx)? != rotated {
        ensure(
            start.elapsed() < Duration::from_secs(8),
            "restored window did not present latest picture",
        )?;
        tick(cx).await;
    }
    println!(
        "Minimized mirror kept receiving geometry with no new display image. Restoring showed the rotated frame while the peer remained visible."
    );
    Ok(())
}

fn inspect_movie(path: &std::path::Path) -> gpui::Result<(u16, u16)> {
    use openh264::{decoder::Decoder, formats::YUVSource};
    let mut movie = mp4::read_mp4(std::fs::File::open(path)?)?;
    let track = &movie.tracks()[&1];
    let size = (track.width(), track.height());
    ensure(
        track.sample_count() > 0 && !movie.duration().is_zero(),
        "empty MP4 track",
    )?;
    let mut annex_b = Vec::new();
    for param in [
        track.sequence_parameter_set()?,
        track.picture_parameter_set()?,
    ] {
        annex_b.extend_from_slice(&[0, 0, 0, 1]);
        annex_b.extend_from_slice(param);
    }
    let first = movie
        .read_sample(1, 1)?
        .ok_or_else(|| io::Error::other("missing first sample"))?;
    ensure(first.is_sync, "MP4 does not start with a keyframe")?;
    let mut data = first.bytes.as_ref();
    while !data.is_empty() {
        let length = u32::from_be_bytes(
            data.get(..4)
                .ok_or_else(|| io::Error::other("truncated AVC length"))?
                .try_into()?,
        ) as usize;
        let nal = data
            .get(4..4 + length)
            .ok_or_else(|| io::Error::other("truncated AVC sample"))?;
        annex_b.extend_from_slice(&[0, 0, 0, 1]);
        annex_b.extend_from_slice(nal);
        data = &data[4 + length..];
    }
    let mut decoder = Decoder::new()?;
    let frame = decoder
        .decode(&annex_b)?
        .ok_or_else(|| io::Error::other("cannot decode the initial MP4 keyframe"))?;
    ensure(
        frame.dimensions() == (size.0.into(), size.1.into()),
        "decoded frame and container size disagree",
    )?;
    println!(
        "Playable {}: {}x{}, duration {:?}",
        path.file_name().unwrap().to_string_lossy(),
        size.0,
        size.1,
        movie.duration()
    );
    Ok(size)
}

async fn device_controls(
    devices: &[AdbDevice; 2],
    a: WindowHandle<Mirror>,
    b: WindowHandle<Mirror>,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    let [first, second] = devices.each_ref().map(|d| d.serial.as_str());
    let temp = tempfile::tempdir()?;
    let previous = cx.update(|cx| cx.global::<Desktop>().preferences.clone());
    let mut prefs = previous.clone();
    prefs.computer = temp.path().into();
    cx.update(|cx| crate::save_preferences(prefs, cx))
        .map_err(io::Error::other)?;
    for device in [first, second] {
        device_output(device, &["shell", "wm", "user-rotation", "lock", "0"])?;
        device_output(
            device,
            &[
                "shell",
                "am",
                "start",
                "-W",
                "-a",
                "android.settings.SETTINGS",
            ],
        )?;
    }
    let start = Instant::now();
    loop {
        let first = mirror_size(a, cx)?;
        let second = mirror_size(b, cx)?;
        if first.1 > first.0 && second.1 > second.0 {
            break;
        }
        ensure(
            start.elapsed() < Duration::from_secs(8),
            "expected portrait fixtures after rotation lock",
        )?;
        tick(cx).await;
    }
    a.update(cx, |_, w, _| {
        w.activate_window();
        w.resize(gpui::size(px(440.), px(600.)));
    })?;
    tick(cx).await;
    let size_a = mirror_size(a, cx)?;
    let size_b = mirror_size(b, cx)?;
    let gain_b = volume(second)?;
    device_output(
        first,
        &[
            "shell",
            "cmd",
            "media_session",
            "volume",
            "--stream",
            "3",
            "--set",
            "8",
            "--show",
        ],
    )?;
    // Let Android finish showing its volume panel before measuring individual key presses.
    cx.background_executor()
        .timer(Duration::from_millis(800))
        .await;
    for (row, wanted) in [(298., 9), (336., 8), (374., 0), (374., 8)] {
        click_rail(a, row, cx)?;
        let start = Instant::now();
        loop {
            let actual = volume(first)?;
            if actual == wanted {
                break;
            }
            ensure(
                start.elapsed() < Duration::from_secs(4),
                &format!("volume expected {wanted}, got {actual}"),
            )?;
            tick(cx).await;
        }
    }
    ensure(volume(second)? == gain_b, "volume crossed devices")?;
    let sensor = |id: &str| device_output(id, &["emu", "sensor", "get", "acceleration"]);
    let original = sensor(first)?;
    let other = sensor(second)?;
    ensure(
        original.contains("acceleration =") && other.contains("acceleration ="),
        "test requires an emulator console with an accelerometer",
    )?;
    click_rail(a, 180., cx)?;
    let mut saw_pulse = false;
    let start = Instant::now();
    loop {
        saw_pulse |= sensor(first)? != original;
        if !a.read_with(cx, |v, _| v.shaking)? {
            break;
        }
        ensure(start.elapsed() < Duration::from_secs(6), "shake timed out")?;
        cx.background_executor()
            .timer(Duration::from_millis(25))
            .await;
    }
    ensure(
        saw_pulse && sensor(first)? == original && sensor(second)? == other,
        "shake pulse, restoration or isolation failed",
    )?;
    click_rail(a, 252., cx)?;
    click_rail(b, 252., cx)?;
    ensure(
        a.read_with(cx, |v, _| v.recording.is_some())?
            && b.read_with(cx, |v, _| v.recording.is_some())?,
        "record buttons did not start both sessions",
    )?;
    cx.background_executor()
        .timer(Duration::from_millis(1300))
        .await;
    // The last toolbar click targeted B. A must own keyboard focus before receiving Ctrl+S.
    a.update(cx, |v, w, cx| {
        w.activate_window();
        w.focus(&v.focus, cx);
    })?;
    let start = Instant::now();
    while !a.update(cx, |_, w, _| w.is_window_active())? {
        ensure(
            start.elapsed() < Duration::from_secs(5),
            "screenshot window did not receive keyboard focus",
        )?;
        tick(cx).await;
    }
    cx.update_window(a.into(), |_, w, cx| {
        w.dispatch_keystroke(Keystroke::parse("ctrl-s").unwrap(), cx);
    })?;
    let start = Instant::now();
    let png = loop {
        if let Some(png) = std::fs::read_dir(temp.path())?
            .filter_map(Result::ok)
            .map(|f| f.path())
            .find(|p| p.extension().is_some_and(|e| e == "png"))
        {
            break png;
        }
        ensure(
            start.elapsed() < Duration::from_secs(4),
            "quick screenshot missing",
        )?;
        tick(cx).await;
    };
    let shot = image::open(png)?;
    ensure(
        (shot.width(), shot.height()) == (size_a.0.into(), size_a.1.into()),
        "screenshot dimensions incorrect",
    )?;
    save_preview(a, "recording-toolbar.png", cx)?;
    click_rail(a, 142., cx)?;
    let start = Instant::now();
    let rotated = loop {
        let size = mirror_size(a, cx)?;
        if size == (size_a.1, size_a.0) {
            break size;
        }
        ensure(
            start.elapsed() < Duration::from_secs(10),
            "rotate button did not rotate the device stream",
        )?;
        tick(cx).await;
    };
    ensure(mirror_size(b, cx)? == size_b, "rotation crossed devices")?;
    cx.background_executor()
        .timer(Duration::from_millis(700))
        .await;
    save_preview(a, "recording-rotated.png", cx)?;
    click_at(
        a,
        point(px(65.), px(crate::titlebar::MIRROR_HEIGHT + 20.)),
        cx,
    )?; // Stop in the overlay while landscape rail is short
    let start = Instant::now();
    while a.read_with(cx, |v, _| v.recording.is_some())? {
        ensure(
            start.elapsed() < Duration::from_secs(6),
            "stop overlay did not finalize recording",
        )?;
        tick(cx).await;
    }
    ensure(
        b.read_with(cx, |v, _| v.recording.is_some())?,
        "stopping A also stopped B",
    )?;
    b.update(cx, |_, w, _| w.remove_window())?;
    let start = Instant::now();
    let mut videos = loop {
        let files: Vec<_> = std::fs::read_dir(temp.path())?
            .filter_map(Result::ok)
            .map(|f| f.path())
            .filter(|p| p.extension().is_some_and(|e| e == "mp4"))
            .collect();
        if files.len() >= 3 {
            break files;
        }
        ensure(
            start.elapsed() < Duration::from_secs(6),
            &format!(
                "expected 2 segments on A and 1 on B, found {files:?}; {:?}",
                a.read_with(cx, |v, cx| v.toasts.message(cx))?
            ),
        )?;
        tick(cx).await;
    };
    videos.sort();
    let mut shapes_a = Vec::new();
    let mut shapes_b = Vec::new();
    for video in videos {
        let size = inspect_movie(&video)?;
        let name = video.file_name().unwrap().to_string_lossy();
        if name.contains(first) {
            shapes_a.push(size);
        } else if name.contains(second) {
            shapes_b.push(size);
        }
    }
    ensure(
        shapes_a.len() == 2
            && shapes_a.contains(&size_a)
            && shapes_a.contains(&rotated)
            && shapes_b == [size_b],
        "incorrect recording parts or targets",
    )?;
    cx.update(|cx| crate::save_preferences(previous, cx))
        .map_err(io::Error::other)?;
    println!(
        "Verified per-device rotation, volume and mute, accelerometer pulses, PNG, and concurrent H.264 MP4 capture across rotation, stop and window close."
    );
    Ok(())
}

async fn queue_idle(queue: &gpui::Entity<Transfers>, cx: &mut AsyncApp) -> gpui::Result<()> {
    let start = Instant::now();
    while cx.update(|cx| {
        queue
            .read(cx)
            .records
            .iter()
            .any(|r| matches!(r.state, State::Queued(_) | State::Running))
    }) {
        ensure(
            start.elapsed() < Duration::from_secs(50),
            "transfer queue timed out",
        )?;
        tick(cx).await;
    }
    Ok(())
}

async fn drop_files<V: Render>(
    win: WindowHandle<V>,
    paths: Vec<PathBuf>,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    use gpui::{ExternalPaths, FileDropEvent};
    let position = point(px(42.), px(124.));
    cx.update_window(win.into(), |_, w, cx| {
        w.dispatch_event(
            PlatformInput::FileDrop(FileDropEvent::Entered {
                position,
                paths: ExternalPaths(paths.into_iter().collect()),
            }),
            cx,
        );
    })?;
    tick(cx).await;
    cx.update_window(win.into(), |_, w, cx| {
        w.dispatch_event(
            PlatformInput::FileDrop(FileDropEvent::Pending { position }),
            cx,
        );
        w.dispatch_event(
            PlatformInput::FileDrop(FileDropEvent::Submit { position }),
            cx,
        );
        w.dispatch_event(PlatformInput::FileDrop(FileDropEvent::Ended), cx);
    })?;
    Ok(())
}

async fn probe_terminal<V: Render>(
    handle: WindowHandle<V>,
    path: &std::path::Path,
    serial: Option<&str>,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    handle.update(cx, |_, w, _| w.activate_window())?;
    cx.background_executor()
        .timer(Duration::from_millis(1600))
        .await;
    let target = match serial {
        Some(_) => "(adb get-serialno)",
        None => "($env:ANDROID_SERIAL+'|'+((adb devices) -join [char]10))",
    };
    let command = format!(
        "[IO.File]::WriteAllText('{}',((Get-Command adb).Source+'|'+{target})); adb version",
        path.display().to_string().replace('\'', "''")
    );
    cx.update_window(handle.into(), |_, w, cx| {
        type_text(&command, w, cx);
        w.dispatch_keystroke(Keystroke::parse("enter").unwrap(), cx);
    })?;
    let start = Instant::now();
    let data = loop {
        if let Ok(s) = std::fs::read_to_string(path)
            && s.contains('|')
        {
            break s;
        }
        if start.elapsed() > Duration::from_secs(15) {
            save_preview(handle, "terminal-failure.png", cx)?;
            return Err(
                io::Error::other("integrated terminal did not execute typed command").into(),
            );
        }
        tick(cx).await;
    };
    let (adb, actual) = data.split_once('|').unwrap();
    let target_matches = match serial {
        Some(serial) => actual.trim() == serial,
        None => {
            actual.starts_with("|List of devices attached")
                && actual.lines().skip(1).any(|l| l.ends_with("\tdevice"))
        }
    };
    ensure(
        std::fs::canonicalize(adb)? == std::fs::canonicalize(droidpilot_device::get_adb_path())?
            && target_matches,
        &format!("terminal used unexpected ADB or serial: {data}"),
    )
}

async fn file_and_terminal_windows(
    devices: &[AdbDevice; 2],
    mirror: WindowHandle<Mirror>,
    apk: PathBuf,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    let pc = tempfile::tempdir()?;
    let output = pc.path().join("receive");
    std::fs::create_dir(&output)?;
    let folder = pc.path().join("资料 ' folder");
    std::fs::create_dir(&folder)?;
    let sample = "notes ' 蓝.bin";
    let bytes: Vec<_> = (0..8192).map(|i| (i * 23 % 251) as u8).collect();
    std::fs::write(folder.join(sample), &bytes)?;
    let [a, b] = devices.each_ref().map(|d| d.serial.as_str());
    let root = format!(
        "/sdcard/Download/Pilot-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_micros()
    );
    let dir_a = Location::device(a, &root);
    let dir_b = Location::device(b, &root);
    let map = io::Error::other;
    let manager = cx.update(|cx| cx.global::<Desktop>().manager.unwrap());
    cx.update(|cx| -> gpui::Result<()> {
        let mut prefs = cx.global::<Desktop>().preferences.clone();
        ensure(
            prefs.mode == Mode::System && prefs.accent == crate::style::DEFAULT_BLUE,
            "unexpected first-launch appearance",
        )?;
        prefs.set_directory(&dir_a);
        prefs.set_directory(&dir_b);
        prefs.set_directory(&Location::Computer(output.clone()));
        Ok(crate::save_preferences(prefs, cx).map_err(map)?)
    })?;
    let qa = cx.update(|cx| Transfers::for_device(a, cx));
    let qb = cx.update(|cx| Transfers::for_device(b, cx));
    drop_files(
        mirror,
        vec![
            folder.join(sample),
            folder.clone(),
            apk.clone(),
            pc.path().join("missing.bin"),
        ],
        cx,
    )
    .await?;
    queue_idle(&qa, cx).await?;
    let decision = cx.update(|cx| {
        let q = qa.read(cx);
        for r in &q.records {
            if let State::Finished(result) = &r.state {
                println!("{}: {result:?}", r.name);
            }
        }
        let ok = q
            .records
            .iter()
            .filter(|r| matches!(r.state, State::Finished(Ok(_))))
            .count();
        let failed = q
            .records
            .iter()
            .filter(|r| matches!(r.state, State::Finished(Err(_))))
            .count();
        let pending = q
            .records
            .iter()
            .find(|r| matches!(r.state, State::ChooseApk(_)))
            .map(|r| r.id);
        (ok, failed, pending)
    });
    ensure(
        decision.0 == 2 && decision.1 == 1 && decision.2.is_some(),
        &format!("mixed file drop routing: {decision:?}"),
    )?;
    let tools = cx.update(|cx| cx.global::<Desktop>().tools[a]);
    save_preview(tools, "transfers.png", cx)?;
    cx.update(|cx| {
        qa.update(cx, |q, cx| {
            q.decide(decision.2.unwrap(), ApkChoice::Install, cx)
        })
    });
    queue_idle(&qa, cx).await?;
    let app = std::env::var("DROIDPILOT_TEST_PACKAGE")
        .unwrap_or_else(|_| "test.droidpilot.transferfixture".to_owned());
    for (id, wanted) in [(a, true), (b, false)] {
        let pm = run_adb(&["-s", id, "shell", "pm", "path", &app]).map_err(map)?;
        ensure(
            String::from_utf8_lossy(&pm.stdout).contains("package:") == wanted,
            "APK install target mismatch",
        )?;
    }
    let sub = folder.file_name().unwrap().to_str().unwrap();
    let src = dir_a.child(sub).map_err(map)?;
    cx.update(|cx| {
        qa.update(cx, |q, cx| {
            q.submit(
                [(
                    Job::Copy {
                        source: src,
                        directory: dir_b.clone(),
                    },
                    false,
                )],
                cx,
            )
        })
    });
    queue_idle(&qa, cx).await?;
    let list = dir_b.list().map_err(map)?;
    ensure(
        list.iter().any(|e| e.directory && e.location.name() == sub),
        "peer directory missing",
    )?;
    let received = dir_b.child(sub).map_err(map)?;
    cx.update(|cx| {
        qb.update(cx, |q, cx| {
            q.submit(
                [(
                    Job::Copy {
                        source: received.clone(),
                        directory: Location::Computer(output.clone()),
                    },
                    false,
                )],
                cx,
            )
        })
    });
    queue_idle(&qb, cx).await?;
    ensure(
        std::fs::read(output.join(sub).join(sample))? == bytes,
        "relay or download changed bytes",
    )?;
    ensure(
        crate::storage::copy(&received, &Location::Computer(output.clone())).is_err(),
        "overwrote existing directory",
    )?;
    let mut dir = dir_b.child("temporary ' 目录").map_err(map)?;
    dir.mkdir().map_err(map)?;
    dir.rename("renamed").map_err(map)?;
    dir = dir_b.child("renamed").map_err(map)?;
    dir.remove(true).map_err(map)?;
    manager.update(cx, |_, w, _| w.activate_window())?;
    tick(cx).await;
    let viewport = manager.update(cx, |_, w, _| w.viewport_size())?;
    let width = viewport.width;
    let narrow = width < px(660.);
    let header_center = if narrow {
        (width * 0.5 - px(5.5)).min(width - px(292.))
    } else {
        width * 0.5
    };
    let compact = width < px(700.);
    let inset = if compact { 35. } else { 43. };
    let header = if compact { 62. } else { 72. };
    let heading = if viewport.height < px(400.) {
        0.
    } else if compact {
        62.
    } else {
        67.
    };
    let row_height = if viewport.height < px(490.) { 48. } else { 64. };
    let setting = |from_right: f32, row: f32| {
        point(
            width - px(inset + from_right),
            px(header + heading + (row + 0.5) * row_height),
        )
    };
    click_at(
        manager,
        point(header_center + px(if narrow { 40. } else { 60. }), px(32.)),
        cx,
    )?; // Settings
    tick(cx).await;
    click_at(manager, setting(115., 0.), cx)?; // Light
    tick(cx).await;
    if cx.update(|cx| cx.global::<Desktop>().preferences.mode != Mode::Light) {
        save_preview(manager, "settings-control-failure.png", cx)?;
        return Err(map("light mode control did not apply".to_string()).into());
    }
    tools.update(cx, |v, w, cx| v.select_tab(Tab::Files, w, cx))?;
    cx.background_executor()
        .timer(Duration::from_millis(650))
        .await;
    save_preview(tools, "files-light.png", cx)?;
    save_preview(manager, "settings-light.png", cx)?;
    click_at(manager, setting(200., 0.), cx)?; // Follow system again
    ensure(
        cx.update(|cx| cx.global::<Desktop>().preferences.mode == Mode::System),
        "system mode control did not apply",
    )?;
    click_at(manager, setting(40., 0.), cx)?; // Dark
    tick(cx).await;
    click_at(manager, setting(95., 1.), cx)?; // Indigo preset
    ensure(
        cx.update(|cx| cx.global::<Desktop>().preferences.accent == 0x6352b9),
        "preset did not apply",
    )?;
    click_at(manager, setting(145., 2.), cx)?; // Custom hex field
    tick(cx).await;
    cx.update_window(manager.into(), |_, w, cx| {
        w.dispatch_keystroke(Keystroke::parse("ctrl-a").unwrap(), cx);
        type_text("#316ABA", w, cx);
    })?;
    tick(cx).await;
    click_at(manager, setting(38., 2.), cx)?; // Apply
    let saved = cx
        .update(|cx| Preferences::load(&cx.global::<Desktop>().preferences_file))
        .map_err(map)?;
    ensure(
        saved.mode == Mode::Dark && saved.accent == 0x316aba && saved.device(a) == dir_a,
        &format!(
            "saved settings did not match the controls: {:?}, #{:06X}",
            saved.mode, saved.accent
        ),
    )?;
    tick(cx).await;
    save_preview(manager, "settings-dark.png", cx)?;
    save_preview(tools, "files-dark.png", cx)?;
    click_at(manager, point(header_center - px(24.), px(32.)), cx)?; // Terminal defaults to the PC
    probe_terminal(manager, &pc.path().join("local.txt"), None, cx).await?;
    manager.update(cx, |v, w, cx| v.open_terminal(Some(b.into()), w, cx))?;
    probe_terminal(manager, &pc.path().join("main.txt"), Some(b), cx).await?;
    tick(cx).await;
    save_preview(manager, "main-terminal.png", cx)?;
    manager.update(cx, |_, w, cx| open_tools(a, Tab::Terminal, w, cx))??;
    probe_terminal(tools, &pc.path().join("device.txt"), Some(a), cx).await?;
    save_preview(tools, "device-terminal.png", cx)?;
    println!(
        "Mixed native file drop, APK on A, folder relay A to B, byte-exact download, saved theme and both integrated ADB terminals verified."
    );
    Ok(())
}
