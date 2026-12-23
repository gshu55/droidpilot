#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

mod android;
mod automation;
mod control;
mod device_id;
mod feedback;
mod instance;
mod manager;
mod mirror;
mod preview;
mod recording;
mod settings;
mod storage;
mod stream;
mod style;
mod terminal;
mod titlebar;
mod transfers;
mod tray;
mod updater;
mod window_pin;
mod workspace;

use droidpilot_device::AdbDevice;
use gpui::{prelude::*, *};
use manager::Manager;
use mirror::Mirror;
use std::{cell::RefCell, collections::HashMap, rc::Rc};
use stream::Streams;
use transfers::{Preferences, Transfers};
use workspace::{DeviceTools, Tab};

struct Desktop {
    manager: Option<WindowHandle<Manager>>,
    hidden_manager: Option<(Entity<Manager>, WindowBounds, Option<DisplayId>)>,
    tray: tray::Tray,
    updater: Entity<updater::Updater>,
    script_library: Entity<mirror::ScriptLibrary>,
    devices: HashMap<String, WindowHandle<Mirror>>,
    tools: HashMap<String, WindowHandle<DeviceTools>>,
    transfers: HashMap<String, Entity<Transfers>>,
    directory_updates: Entity<transfers::DirectoryUpdates>,
    preferences: Preferences,
    preferences_file: std::path::PathBuf,
    palette: style::Palette,
    preference_error: Option<String>,
    clipboard_revision: u64,
    file_clipboard: Option<(String, storage::Location)>,
    // On Linux the selection owner must live until another application takes the clipboard.
    system_files: Option<arboard::Clipboard>,
    streams: Rc<RefCell<Streams>>,
}

impl Global for Desktop {}

fn write_clipboard(item: ClipboardItem, cx: &mut App) {
    // A delayed device response must not replace a newer copy from another window.
    cx.global_mut::<Desktop>().clipboard_revision += 1;
    cx.write_to_clipboard(item);
}

fn main() -> anyhow::Result<()> {
    let restarting = std::env::args_os()
        .skip(1)
        .any(|argument| argument == updater::RESTART_ARG);
    let directory = dirs::cache_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("DroidPilot");
    let Some(instance) = instance::Instance::acquire(&directory, restarting)? else {
        return Ok(());
    };
    let activations = instance.events.clone();
    let streams = Rc::new(RefCell::new(Streams::default()));
    let running = streams.clone();
    let app = gpui_platform::application().with_quit_mode(QuitMode::Explicit);
    app.on_reopen(|cx| {
        if cx.has_global::<Desktop>() {
            let _ = show_manager(cx);
        }
    });
    app.run(move |cx| {
        initialize(cx, running);
        watch_launches(activations, cx);
        cx.activate(true);
    });
    streams.borrow_mut().shutdown();
    drop(instance);
    Ok(())
}

fn watch_launches(activations: async_channel::Receiver<()>, cx: &mut App) {
    cx.spawn(async move |cx| {
        while activations.recv().await.is_ok() {
            cx.update(|cx| {
                if show_manager(cx).is_ok() {
                    cx.activate(true);
                }
            });
        }
    })
    .detach();
}

fn initialize(cx: &mut App, running: Rc<RefCell<Streams>>) {
    initialize_at(cx, running, Preferences::file());
    show_manager(cx).expect("无法打开发现设备窗口");
    if std::env::args_os()
        .skip(1)
        .any(|a| a == updater::RESTART_ARG)
    {
        let toasts = cx.global::<Desktop>().updater.read(cx).toasts.clone();
        toasts.show(format!("已更新至 v{}", updater::VERSION), cx);
    }
}

fn initialize_at(
    cx: &mut App,
    running: Rc<RefCell<Streams>>,
    preferences_file: std::path::PathBuf,
) {
    gpui_base::init(cx);
    feedback::init(cx);
    let prefs = Preferences::load(&preferences_file);
    let preference_error = prefs.as_ref().err().cloned();
    let preferences = prefs.unwrap_or_default();
    cx.set_window_appearance(preferences.mode.appearance());
    let palette = style::Palette::new(
        preferences.mode,
        preferences.accent_override(),
        cx.window_appearance(),
    );
    palette.apply_input_colors(cx);
    let directory_updates = cx.new(|_| transfers::DirectoryUpdates);
    let script_library = cx.new(|_| mirror::ScriptLibrary::default());
    let updater = cx.new(|cx| updater::Updater::new(cx));
    cx.set_global(Desktop {
        manager: None,
        hidden_manager: None,
        tray: Default::default(),
        updater,
        script_library,
        devices: HashMap::new(),
        tools: HashMap::new(),
        transfers: HashMap::new(),
        directory_updates,
        preferences,
        preferences_file,
        palette,
        preference_error,
        clipboard_revision: 0,
        file_clipboard: None,
        system_files: None,
        streams: running,
    });
    cx.on_window_closed(|cx, id| {
        let desktop = cx.global_mut::<Desktop>();
        desktop.devices.retain(|_, window| window.window_id() != id);
        desktop.tools.retain(|_, window| window.window_id() != id);
        if desktop
            .manager
            .is_some_and(|window| window.window_id() == id)
        {
            desktop.manager = None;
        } else if let Some(manager) = desktop.manager {
            let _ = manager.update(cx, |_, _, cx| cx.notify());
        }
        if cx.global::<Desktop>().hidden_manager.is_none() && cx.windows().is_empty() {
            // Let the platform release the closing window before stopping its event loop.
            cx.defer(|cx| {
                if cx.global::<Desktop>().hidden_manager.is_none() && cx.windows().is_empty() {
                    cx.quit();
                }
            });
        }
    })
    .detach();
}

fn open_tools(serial: &str, tab: Tab, parent: &Window, cx: &mut App) -> gpui::Result<()> {
    if let Some(handle) = cx.global::<Desktop>().tools.get(serial).copied()
        && handle
            .update(cx, |view, w, cx| {
                view.select_tab(tab, w, cx);
                w.activate_window();
            })
            .is_ok()
    {
        return Ok(());
    }
    let display = parent.display(cx);
    let available = display
        .as_ref()
        .map(|d| d.visible_bounds().size)
        .unwrap_or(size(px(1024.), px(768.)));
    let bounds = Bounds::centered(
        display.as_ref().map(|d| d.id()),
        size(
            px(940.).min(available.width),
            px(640.).min(available.height * 0.9),
        ),
        cx,
    );
    let mut options = window_options(
        format!("设备工具 · {serial} — DroidPilot"),
        bounds,
        size(px(650.), px(410.)),
    );
    options.window_background = style::WINDOW_MATERIAL;
    options.display_id = display.map(|d| d.id());
    let handle = cx.open_window(options, |w, cx| {
        style::watch_appearance(w, cx);
        cx.new(|cx| DeviceTools::new(serial, tab, w, cx))
    })?;
    cx.global_mut::<Desktop>()
        .tools
        .insert(serial.to_owned(), handle);
    Ok(())
}

fn window_options(title: String, bounds: Bounds<Pixels>, min: Size<Pixels>) -> WindowOptions {
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        window_min_size: Some(min),
        titlebar: Some(TitlebarOptions {
            title: Some(title.into()),
            appears_transparent: true,
            traffic_light_position: Some(point(px(14.), px(24.))),
        }),
        app_owns_titlebar_drag: true,
        window_decorations: Some(WindowDecorations::Client),
        app_id: Some("com.gs.droidpilot".into()),
        ..Default::default()
    }
}

fn show_manager(cx: &mut App) -> gpui::Result<()> {
    if let Some(handle) = cx.global::<Desktop>().manager
        && handle
            .update(cx, |_, window, _| {
                #[cfg(target_os = "macos")]
                {
                    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
                    if let Ok(handle) = HasWindowHandle::window_handle(window)
                        && let RawWindowHandle::AppKit(handle) = handle.as_raw()
                    {
                        // Ordering an AppKit window forward does not leave the Dock by itself.
                        let view =
                            unsafe { handle.ns_view.cast::<objc2_app_kit::NSView>().as_ref() };
                        if let Some(native) = view.window()
                            && native.isMiniaturized()
                        {
                            native.deminiaturize(None);
                        }
                    }
                }
                window.activate_window();
            })
            .is_ok()
    {
        return Ok(());
    }
    let hidden = cx.global::<Desktop>().hidden_manager.clone();
    let previous_display = hidden
        .as_ref()
        .and_then(|(_, _, id)| *id)
        .and_then(|id| cx.find_display(id));
    let display = previous_display.clone().or_else(|| cx.primary_display());
    let display_id = display.as_ref().map(|d| d.id());
    let available = display
        .as_ref()
        .map(|d| d.visible_bounds().size)
        .unwrap_or(size(px(960.), px(620.)));
    let bounds = Bounds::centered(
        display_id,
        size(
            px(960.).min(available.width),
            px(620.).min(available.height),
        ),
        cx,
    );
    let mut options = window_options(
        "DroidPilot · 设备管理".into(),
        bounds,
        size(
            px(500.).min(available.width),
            px(330.).min(available.height),
        ),
    );
    options.window_background = style::WINDOW_MATERIAL;
    options.display_id = display_id;
    if let Some((_, old_bounds, _)) = &hidden
        && previous_display.is_some()
    {
        options.window_bounds = Some(*old_bounds);
    }
    let handle = cx.open_window(options, |w, cx| {
        style::watch_appearance(w, cx);
        w.on_window_should_close(cx, tray::on_manager_close);
        if let Some((manager, _, _)) = hidden {
            manager.update(cx, |m, cx| m.restored(w, cx));
            manager
        } else {
            cx.new(Manager::new)
        }
    })?;
    let desktop = cx.global_mut::<Desktop>();
    desktop.manager = Some(handle);
    desktop.hidden_manager = None;
    Ok(())
}

fn stow_manager(w: &mut Window, cx: &mut Context<Manager>) {
    let saved = (
        cx.entity(),
        w.window_bounds(),
        w.display(cx).map(|d| d.id()),
    );
    cx.global_mut::<Desktop>().hidden_manager = Some(saved);
    w.remove_window();
}

fn open_device(device: AdbDevice, parent: &Window, cx: &mut App) -> gpui::Result<()> {
    if let Some(handle) = cx.global::<Desktop>().devices.get(&device.serial).copied()
        && handle
            .update(cx, |_, window, _| window.activate_window())
            .is_ok()
    {
        return Ok(());
    }
    if device.status != "device" {
        return Ok(());
    }
    let serial = device.serial.clone();
    let title = format!(
        "{} · {} — DroidPilot",
        device.model.as_deref().unwrap_or("Android"),
        serial
    );
    let display = parent.display(cx);
    let viewport = parent.viewport_size();
    let available = display
        .as_ref()
        .map_or(viewport, |d| d.visible_bounds().size);
    let min = size(
        px(245.).min(available.width),
        px(225.).min(available.height),
    );
    // Only the loading window uses the host viewport. Its first frame sets the device aspect.
    let edge = viewport.width.min(viewport.height) * 0.75;
    let mut bounds = Bounds::centered(
        display.as_ref().map(|d| d.id()),
        size(
            (edge + px(style::RAIL_WIDTH)).clamp(min.width, available.width),
            edge.clamp(min.height, available.height),
        ),
        cx,
    );
    let offset = px((cx.global::<Desktop>().devices.len() % 5) as f32 * 28.);
    if let Some(display) = &display {
        let area = display.visible_bounds();
        bounds.origin.x = (bounds.origin.x + offset)
            .min(area.right() - bounds.size.width)
            .max(area.left());
        bounds.origin.y = (bounds.origin.y + offset)
            .min(area.bottom() - bounds.size.height)
            .max(area.top());
    }
    let mut options = window_options(title, bounds, min);
    if let Some(bar) = &mut options.titlebar {
        bar.traffic_light_position = Some(point(px(12.), px(15.)));
    }
    options.display_id = display.map(|d| d.id());
    let handle = cx.open_window(options, |window, cx| {
        style::watch_appearance(window, cx);
        cx.new(|cx| Mirror::new(device, window, cx))
    })?;
    cx.global_mut::<Desktop>().devices.insert(serial, handle);
    Ok(())
}

fn save_preferences(prefs: Preferences, cx: &mut App) -> Result<(), String> {
    let app = cx.global::<Desktop>();
    prefs.save(&app.preferences_file)?;
    if app.preferences.mode != prefs.mode {
        cx.set_window_appearance(prefs.mode.appearance());
    }
    let palette = style::Palette::new(prefs.mode, prefs.accent_override(), cx.window_appearance());
    let app = cx.global_mut::<Desktop>();
    let changed = app.palette != palette;
    app.preferences = prefs;
    app.preference_error = None;
    app.palette = palette;
    if changed {
        palette.apply_input_colors(cx);
        cx.defer(move |cx| {
            for handle in cx.windows() {
                let _ = handle.update(cx, |_, w, _| style::apply_chrome(w, palette));
            }
        });
    }
    cx.refresh_windows();
    Ok(())
}
