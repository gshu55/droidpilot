#[cfg(windows)]
use super::Mode;
use super::{AndroidManager, Desktop, Job, Screen, Settings, SystemImage, Toasts, Work};
#[cfg(windows)]
use gpui::{AsyncApp, QuitMode};
use gpui::{Modifiers, TestAppContext, VisualTestContext, point, px, size};
#[cfg(windows)]
use std::time::Duration;

fn isolated(root: &std::path::Path) -> Settings {
    Settings {
        tool_dir: root.join("cli"),
        sdk_dir: root.join("sdk"),
        data_dir: root.join("data"),
        custom_images: Vec::new(),
    }
}

fn click(ui: &mut VisualTestContext, selector: &'static str) {
    ui.update(|w, cx| w.draw(cx).clear(cx));
    let bounds = ui.debug_bounds(selector).expect(selector);
    ui.simulate_click(bounds.center(), Modifiers::default());
    ui.run_until_parked();
}

fn example_catalog() -> Vec<SystemImage> {
    let mut images = Vec::new();
    for api in (21..=37).rev() {
        for tag in [
            "google_apis",
            "google_apis_playstore",
            "default",
            "android-tv",
            "google_atd",
            "android-wear",
        ] {
            images.push(SystemImage {
                package: format!("system-images/android-{api}/{tag}/x86_64"),
                api: api.to_string(),
                tag: tag.into(),
                abi: "x86_64".into(),
                description: String::new(),
                directory: (api == 31 && tag == "google_apis_playstore").then(|| "local".into()),
            });
        }
    }
    images
}

#[gpui::test]
fn catalog_scroll_search_and_row_actions_keep_the_creation_draft(cx: &mut TestAppContext) {
    let temp = tempfile::tempdir().unwrap();
    cx.update(|app| {
        crate::initialize_at(app, Default::default(), temp.path().join("prefs.json"));
        app.global_mut::<Desktop>().preferences.android = isolated(temp.path());
    });
    let (view, ui) = cx.add_window_view(|w, cx| {
        let toasts = Toasts::new(cx);
        let mut v = AndroidManager::new(w, toasts, cx);
        v.replace_images(example_catalog(), true);
        v.screen = Screen::Create;
        v.name
            .update(cx, |field, cx| field.set_value("保留的草稿", w, cx));
        v
    });
    ui.simulate_resize(size(px(500.), px(330.)));
    click(ui, "android-fetch-images");
    ui.update(|w, cx| w.draw(cx).clear(cx));
    let search = ui.debug_bounds("image-search").unwrap();
    let scroll = view.read_with(ui, |v, _| v.catalog.scroll.0.borrow().base_handle.clone());
    assert!(scroll.max_offset().y > px(3000.));
    assert!(scroll.bounds().top() >= search.bottom());
    ui.simulate_event(gpui::ScrollEvent {
        position: scroll.bounds().center(),
        delta: gpui::ScrollDelta::Pixels(point(px(0.), px(-510.))),
        ..Default::default()
    });
    ui.run_until_parked();
    ui.update(|w, cx| w.draw(cx).clear(cx));
    let offset = scroll.offset().y;
    assert!(offset < px(-200.));
    assert_eq!(ui.debug_bounds("image-search"), Some(search));
    click(ui, "android-job");
    assert!(ui.debug_bounds("android-popup").is_some());
    ui.simulate_keystrokes("escape");
    ui.update(|w, cx| w.draw(cx).clear(cx));
    assert!(ui.debug_bounds("android-popup").is_none());
    assert_eq!(scroll.offset().y, offset);
    click(ui, "image-search");
    ui.simulate_input("23 play");
    ui.run_until_parked();
    ui.update(|w, cx| w.draw(cx).clear(cx));
    assert_eq!(scroll.offset().y, px(0.));
    assert_eq!(scroll.max_offset().y, px(0.));
    let row = "android-use-system-images/android-23/google_apis_playstore/x86_64";
    assert!(ui.debug_bounds(row).unwrap().right() <= px(500.));
    // No CLI exists in the sandbox. A failed download keeps the working image and filter.
    click(ui, row);
    assert!(view.read_with(ui, |v, cx| {
        v.screen == Screen::Images
            && v.toasts
                .message(cx)
                .unwrap()
                .contains("请先安装 Android CLI")
            && v.selected().unwrap().api == "31"
    }));
    click(ui, "image-clear");
    click(ui, "image-installed");
    click(
        ui,
        "android-use-system-images/android-31/google_apis_playstore/x86_64",
    );
    assert!(view.read_with(ui, |v, cx| v.screen == Screen::Create
        && v.name.read(cx).value() == "保留的草稿"
        && v.selected().unwrap().directory.is_some()));
}

#[gpui::test]
fn progress_help_and_logs_never_reflow_the_form_or_image_list(cx: &mut TestAppContext) {
    let temp = tempfile::tempdir().unwrap();
    cx.update(|app| {
        crate::initialize_at(app, Default::default(), temp.path().join("prefs.json"));
        app.global_mut::<Desktop>().preferences.android = isolated(temp.path());
    });
    let (view, ui) = cx.add_window_view(|w, cx| {
        let toasts = Toasts::new(cx);
        let mut v = AndroidManager::new(w, toasts, cx);
        v.replace_images(example_catalog(), true);
        v.screen = Screen::Create;
        v
    });
    ui.simulate_resize(size(px(500.), px(330.)));
    ui.update(|w, cx| w.draw(cx).clear(cx));
    let name = ui.debug_bounds("设备名称").unwrap();
    let button = ui.debug_bounds("android-job").unwrap();
    assert!(ui.debug_bounds("android-help").unwrap().right() <= px(500.));
    click(ui, "android-help");
    assert!(ui.debug_bounds("android-popup").is_some());
    click(ui, "android-close-panel");
    view.update(ui, |v, cx| {
        v.log = "长日志内容\n".repeat(200);
        cx.notify();
    });
    ui.update(|w, cx| w.draw(cx).clear(cx));
    assert_eq!(ui.debug_bounds("设备名称"), Some(name));
    click(ui, "android-images");
    let action = "android-use-system-images/android-37/google_apis/x86_64";
    let before = ui.debug_bounds(action).unwrap();
    view.update(ui, |v, cx| {
        let job = Job::default();
        job.note(&v.log);
        v.busy = Some((Work::Download(v.images[0].package.clone()), job));
        cx.notify();
    });
    ui.update(|w, cx| w.draw(cx).clear(cx));
    assert_eq!(ui.debug_bounds(action), Some(before));
    assert_eq!(ui.debug_bounds("android-job"), Some(button));
    click(ui, "android-job");
    assert!(ui.debug_bounds("取消操作").is_some());
    assert!(view.read_with(ui, |v, _| v.panel_scroll.max_offset().y > px(0.)));
    click(ui, "android-close-panel");
    click(ui, action);
    assert!(view.read_with(ui, |v, _| matches!(v.busy, Some((Work::Cancelling, _)))));
    assert_eq!(ui.debug_bounds(action), Some(before));
}

#[cfg(target_arch = "x86_64")]
#[gpui::test]
#[ignore = "downloads an API 37.2 x86_64 Android image to a disposable SDK"]
fn live_download_from_the_catalog(cx: &mut TestAppContext) {
    let temp = tempfile::tempdir().unwrap();
    let package = "system-images/android-37.2/default/x86_64";
    let cli = std::path::PathBuf::from(std::env::var_os("DROIDPILOT_ANDROID_CLI").unwrap());
    cx.update(|app| {
        crate::initialize_at(app, Default::default(), temp.path().join("prefs.json"));
        let mut config = isolated(temp.path());
        config.tool_dir = cli.parent().unwrap().to_owned();
        app.global_mut::<Desktop>().preferences.android = config;
    });
    let (view, ui) = cx.add_window_view(|w, cx| {
        let toasts = Toasts::new(cx);
        AndroidManager::new(w, toasts, cx)
    });
    ui.simulate_resize(size(px(960.), px(620.)));
    ui.run_until_parked();
    click(ui, "android-new");
    click(ui, "android-fetch-images");
    view.read_with(ui, |v, _| {
        println!("{} images from Android CLI", v.images.len());
        assert!(v.images.iter().any(|i| i.package == package), "{}", v.log);
    });
    click(ui, "image-search");
    ui.simulate_input(package);
    click(ui, "android-use-system-images/android-37.2/default/x86_64");
    view.read_with(ui, |v, _| {
        println!("{}", v.log);
        assert!(v.screen == Screen::Create);
        assert_eq!(v.selected().unwrap().package, package);
        assert!(
            v.selected()
                .unwrap()
                .directory
                .as_ref()
                .unwrap()
                .join("system.img")
                .is_file()
        );
    });
    click(ui, "创建虚拟设备");
    view.read_with(ui, |v, _| {
        println!("{}", v.log);
        assert_eq!(v.devices.len(), 1, "{}", v.log);
        assert_eq!(v.devices[0].name, "DroidPilot Phone");
    });
}

#[gpui::test]
fn directories_persist_and_creation_drafts_survive_navigation(cx: &mut TestAppContext) {
    let temp = tempfile::tempdir().unwrap();
    cx.update(|app| {
        crate::initialize_at(app, Default::default(), temp.path().join("prefs.json"));
        app.global_mut::<Desktop>().preferences.android = isolated(temp.path());
    });
    let (view, ui) = cx.add_window_view(|w, cx| {
        let toasts = Toasts::new(cx);
        AndroidManager::new(w, toasts, cx)
    });
    ui.simulate_resize(size(px(900.), px(740.)));
    let chosen = temp.path().join("自定义存储 data");
    ui.update(|w, app| {
        view.update(app, |v, cx| {
            v.data_dir.update(cx, |f, cx| {
                f.set_value(chosen.to_string_lossy().into_owned(), w, cx)
            })
        })
    });
    click(ui, "保存目录");
    let prefs = crate::transfers::Preferences::load(&temp.path().join("prefs.json")).unwrap();
    assert_eq!(prefs.android.data_dir, chosen);
    assert_eq!(prefs.android.avd_dir(), chosen.join("avd"));
    assert_eq!(
        view.read_with(ui, |v, cx| v.toasts.message(cx)).as_deref(),
        Some("目录已保存")
    );
    click(ui, "android-new");
    ui.update(|w, app| {
        view.update(app, |v, cx| {
            v.name
                .update(cx, |f, cx| f.set_value("我的测试手机", w, cx))
        })
    });
    click(ui, "android-environment");
    click(ui, "android-new");
    assert_eq!(
        view.read_with(ui, |v, cx| v.name.read(cx).value().to_string()),
        "我的测试手机"
    );
    // A visually disabled action must not submit, even with a mouse event.
    let notice = view.read_with(ui, |v, cx| v.toasts.message(cx));
    click(ui, "创建虚拟设备");
    assert!(view.read_with(ui, |v, _| v.busy.is_none()));
    assert_eq!(view.read_with(ui, |v, cx| v.toasts.message(cx)), notice);
    assert!(!chosen.join("avd").exists());
    click(ui, "android-environment");
    ui.update(|w, app| {
        view.update(app, |v, cx| {
            v.data_dir
                .update(cx, |f, cx| f.set_value("relative", w, cx));
        });
    });
    click(ui, "保存目录");
    assert!(view.read_with(ui, |v, cx| {
        v.toasts.message(cx).unwrap().contains("绝对路径")
    }));
    assert_eq!(view.read_with(ui, |v, _| v.config.data_dir.clone()), chosen);
    assert!(view.read_with(ui, |v, _| v.log.contains("绝对路径")));
}

#[gpui::test]
fn deletion_uses_shared_confirmation_and_cancel_keeps_device(cx: &mut TestAppContext) {
    let temp = tempfile::tempdir().unwrap();
    cx.update(|app| {
        crate::initialize_at(app, Default::default(), temp.path().join("prefs.json"));
        app.global_mut::<Desktop>().preferences.android = isolated(temp.path());
    });
    let (view, ui) = cx.add_window_view(|w, cx| {
        let toasts = Toasts::new(cx);
        let mut view = AndroidManager::new(w, toasts, cx);
        view.screen = super::Screen::Devices;
        view.devices.push(super::VirtualDevice {
            id: "DP_Test".into(),
            name: "我的测试机".into(),
            api: "android-31".into(),
            status: "Offline".into(),
            serial: None,
        });
        view
    });
    ui.simulate_resize(size(px(900.), px(740.)));
    click(ui, "删除");
    assert!(ui.update(|w, _| w.has_active_prompt()));
    ui.simulate_keystrokes("escape");
    ui.run_until_parked();
    assert!(!ui.update(|w, _| w.has_active_prompt()));
    assert!(view.read_with(ui, |v, _| v.busy.is_none()
        && v.devices.len() == 1
        && v.log.is_empty()));
    click(ui, "删除");
    ui.simulate_keystrokes("tab enter");
    ui.run_until_parked();
    assert!(!ui.update(|w, _| w.has_active_prompt()));
    // The isolated environment has no CLI. Confirming must dispatch the job
    // and report its failure through the shared notice and persistent log.
    assert!(view.read_with(ui, |v, cx| {
        v.busy.is_none()
            && v.toasts
                .message(cx)
                .unwrap()
                .contains("请先安装 Android CLI")
            && v.log.contains("请先安装 Android CLI")
    }));
    view.update(ui, |v, cx| {
        v.devices[0].status = "Online".into();
        v.devices[0].serial = Some("emulator-5554".into());
        cx.notify();
    });
    click(ui, "删除");
    assert!(!ui.update(|w, _| w.has_active_prompt()));
    assert!(view.read_with(ui, |v, _| v.busy.is_none()));
}

#[gpui::test]
fn narrow_layout_keeps_tabs_visible_and_scrolls_to_create_action(cx: &mut TestAppContext) {
    let temp = tempfile::tempdir().unwrap();
    cx.update(|app| {
        crate::initialize_at(app, Default::default(), temp.path().join("prefs.json"));
        app.global_mut::<Desktop>().preferences.android = isolated(temp.path());
    });
    let (_, ui) = cx.add_window_view(|w, cx| {
        let toasts = Toasts::new(cx);
        AndroidManager::new(w, toasts, cx)
    });
    ui.simulate_resize(size(px(500.), px(330.)));
    click(ui, "android-new");
    for id in ["android-devices", "android-new", "android-environment"] {
        let bounds = ui.debug_bounds(id).unwrap();
        assert!(bounds.left() >= px(0.) && bounds.right() <= px(500.));
        assert!(bounds.top() >= px(0.) && bounds.bottom() <= px(330.));
    }
    for _ in 0..7 {
        ui.simulate_event(gpui::ScrollEvent {
            position: point(px(250.), px(240.)),
            delta: gpui::ScrollDelta::Pixels(point(px(0.), px(-200.))),
            ..Default::default()
        });
        ui.update(|w, cx| w.draw(cx).clear(cx));
    }
    let action = ui.debug_bounds("创建虚拟设备").unwrap();
    assert!(action.top() >= px(30.) && action.bottom() <= px(330.));
}

#[cfg(windows)]
#[test]
#[ignore = "renders the Android manager on a real Windows desktop using isolated preferences"]
fn native_android_manager() {
    crate::mirror::window_tests::use_test_desktop();
    let (send, receive) = std::sync::mpsc::channel();
    gpui_platform::application()
        .with_quit_mode(QuitMode::Explicit)
        .run(move |cx| {
            let temp = tempfile::tempdir().unwrap();
            crate::initialize_at(cx, Default::default(), temp.path().join("prefs.json"));
            cx.global_mut::<Desktop>().preferences.android = isolated(temp.path());
            crate::show_manager(cx).unwrap();
            cx.spawn(async move |cx| {
                let _temp = temp;
                let result = previews(cx).await;
                send.send(result.map_err(|e| e.to_string())).unwrap();
                cx.update(crate::tray::quit);
            })
            .detach();
        });
    receive.recv().unwrap().unwrap();
}

#[cfg(windows)]
async fn previews(cx: &mut AsyncApp) -> gpui::Result<()> {
    let manager = cx.update(|cx| cx.global::<Desktop>().manager.unwrap());
    let view = manager.update(cx, |v, w, cx| {
        v.open_android(w, cx);
        v.android_view()
    })?;
    view.update(cx, |v, _| v.replace_images(example_catalog(), true));
    for mode in [Mode::Light, Mode::Dark] {
        cx.update(|app| {
            let mut prefs = app.global::<Desktop>().preferences.clone();
            prefs.mode = mode;
            crate::save_preferences(prefs, app).unwrap();
        });
        for (screen, name) in [
            (Screen::Environment, "environment"),
            (Screen::Images, "images"),
            (Screen::Create, "create"),
        ] {
            view.update(cx, |v, cx| {
                v.screen = screen;
                cx.notify();
            });
            cx.background_executor()
                .timer(Duration::from_millis(200))
                .await;
            let theme = if mode == Mode::Dark { "dark" } else { "light" };
            crate::mirror::window_tests::save_preview(
                manager,
                &format!("android-{name}-{theme}.png"),
                cx,
            )?;
        }
    }
    manager.update(cx, |_, w, _| w.resize(size(px(500.), px(330.))))?;
    cx.background_executor()
        .timer(Duration::from_millis(250))
        .await;
    crate::mirror::window_tests::save_preview(manager, "android-compact.png", cx)?;
    view.update(cx, |v, cx| {
        v.screen = Screen::Images;
        let job = Job::default();
        let package = v.images[0].package.clone();
        job.note(&format!("$ android sdk install {package}\n"));
        v.busy = Some((Work::Download(package), job));
        cx.notify();
    });
    crate::mirror::window_tests::save_preview(manager, "android-images-compact.png", cx)?;
    manager.update(cx, |_, w, cx| {
        view.update(cx, |v, cx| v.open_panel(super::Panel::Log, w, cx))
    })?;
    crate::mirror::window_tests::save_preview(manager, "android-log-compact.png", cx)?;
    manager.update(cx, |_, w, cx| view.update(cx, |v, cx| v.close_panel(w, cx)))?;
    manager.update(cx, |_, w, _| w.resize(size(px(960.), px(620.))))?;
    view.update(cx, |v, cx| {
        v.busy = None;
        v.screen = Screen::Environment;
        v.apply_paths(cx);
    });
    cx.background_executor()
        .timer(Duration::from_millis(200))
        .await;
    crate::mirror::window_tests::save_preview(manager, "android-notice-dark.png", cx)?;
    Ok(())
}
