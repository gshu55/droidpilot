use crate::{Desktop, feedback, manager::Manager, show_manager, stow_manager};
use async_channel::{Receiver, Sender};
use gpui::{App, AsyncApp, Window};

#[cfg(any(windows, target_os = "macos"))]
pub type Handle = tray_icon::TrayIcon;
#[cfg(target_os = "linux")]
pub type Handle = ksni::Handle<LinuxTray>;

enum Action {
    Show,
    Quit,
    #[cfg(target_os = "linux")]
    Unavailable,
}

#[derive(Default)]
pub struct Tray {
    pub(super) handle: Option<Handle>,
    handling_close: bool,
    events: Option<(Sender<Action>, Receiver<Action>)>,
}

pub(super) fn on_manager_close(w: &mut Window, cx: &mut App) -> bool {
    let Some(manager) = w.window_handle().downcast::<Manager>() else {
        return true;
    };
    let tray = &mut cx.global_mut::<Desktop>().tray;
    if tray.handling_close {
        return false;
    }
    tray.handling_close = true;
    // Finish the native close callback before changing the window on the UI thread.
    cx.spawn(async move |cx| {
        match ensure_tray(cx).await {
            Ok(()) => {
                let _ = manager.update(cx, |_, w, cx| stow_manager(w, cx));
            }
            Err(error) => {
                let answer = manager.update(cx, |_, w, cx| {
                    feedback::confirm(
                        "系统托盘不可用",
                        &format!("关闭主窗口将结束其中的终端会话。\n{error}"),
                        "保留窗口",
                        "关闭主窗口",
                        w,
                        cx,
                    )
                });
                if let Ok(answer) = answer
                    && answer.await
                {
                    let _ = manager.update(cx, |_, w, _| w.remove_window());
                }
            }
        }
        cx.update(|cx| cx.global_mut::<Desktop>().tray.handling_close = false);
    })
    .detach();
    false
}

async fn ensure_tray(cx: &mut AsyncApp) -> anyhow::Result<()> {
    let channel = cx.update(|cx| {
        let tray = &mut cx.global_mut::<Desktop>().tray;
        if tray.handle.is_some() {
            return None;
        }
        // Native event handlers can only be registered once. Reuse them across retries.
        Some(
            tray.events
                .get_or_insert_with(|| {
                    let (send, events) = async_channel::unbounded();
                    #[cfg(any(windows, target_os = "macos"))]
                    register_events(send.clone());
                    (send, events)
                })
                .clone(),
        )
    });
    let Some((send, events)) = channel else {
        return Ok(());
    };
    let handle = create(send).await?;
    cx.update(|cx| cx.global_mut::<Desktop>().tray.handle = Some(handle));
    cx.spawn(async move |cx| {
        while let Ok(action) = events.recv().await {
            match action {
                Action::Show => cx.update(|cx| {
                    let _ = show_manager(cx);
                }),
                Action::Quit => {
                    cx.update(quit);
                    break;
                }
                #[cfg(target_os = "linux")]
                Action::Unavailable => {
                    cx.update(|cx| {
                        cx.global_mut::<Desktop>().tray.handle = None;
                        if cx.global::<Desktop>().hidden_manager.is_some() {
                            let _ = show_manager(cx);
                        }
                    });
                    break;
                }
            }
        }
    })
    .detach();
    Ok(())
}

pub(super) fn quit(cx: &mut App) {
    let desktop = cx.global_mut::<Desktop>();
    desktop.hidden_manager = None;
    desktop.tray.handle = None;
    let windows = cx.windows();
    if windows.is_empty() {
        cx.quit();
    } else {
        for handle in windows {
            let _ = handle.update(cx, |_, w, _| w.remove_window());
        }
    }
}

fn icon() -> anyhow::Result<image::RgbaImage> {
    Ok(image::load_from_memory(include_bytes!("../../src-tauri/icons/32x32.png"))?.into_rgba8())
}

#[cfg(all(test, windows, feature = "window-tests"))]
thread_local! {
    // Capture the real Win32 commands so a desktop without a mouse can exercise the tray menu.
    pub(super) static TEST_MENU_COMMANDS: std::cell::Cell<[u32; 2]> = const { std::cell::Cell::new([u32::MAX; 2]) };
}

#[cfg(any(windows, target_os = "macos"))]
async fn create(_: Sender<Action>) -> anyhow::Result<Handle> {
    use tray_icon::{
        TrayIconBuilder,
        menu::{Menu, MenuItem},
    };
    let show = MenuItem::with_id("show-manager", "显示主窗口", true, None);
    let quit = MenuItem::with_id("quit", "退出 DroidPilot", true, None);
    let menu = Menu::with_items(&[&show, &quit])?;
    #[cfg(all(test, windows, feature = "window-tests"))]
    {
        use tray_icon::menu::ContextMenu;
        use windows_sys::Win32::UI::WindowsAndMessaging::GetMenuItemID;
        TEST_MENU_COMMANDS
            .set([0, 1].map(|index| unsafe { GetMenuItemID(menu.hpopupmenu() as _, index) }));
    }
    let pixels = icon()?;
    let (w, h) = pixels.dimensions();
    let handle = TrayIconBuilder::new()
        .with_id("droidpilot")
        .with_icon(tray_icon::Icon::from_rgba(pixels.into_raw(), w, h)?)
        .with_tooltip("DroidPilot")
        .with_menu(Box::new(menu))
        .with_menu_on_left_click(false)
        .build()?;
    Ok(handle)
}

#[cfg(any(windows, target_os = "macos"))]
fn register_events(send: Sender<Action>) {
    use tray_icon::{MouseButton, MouseButtonState, TrayIconEvent, menu::MenuEvent};
    let click = send.clone();
    TrayIconEvent::set_event_handler(Some(move |event| {
        if matches!(
            event,
            TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            }
        ) {
            let _ = click.try_send(Action::Show);
        }
    }));
    MenuEvent::set_event_handler(Some(move |event: MenuEvent| match event.id.as_ref() {
        "show-manager" => {
            let _ = send.try_send(Action::Show);
        }
        "quit" => {
            let _ = send.try_send(Action::Quit);
        }
        _ => {}
    }));
}

#[cfg(target_os = "linux")]
pub struct LinuxTray {
    events: Sender<Action>,
    icon: ksni::Icon,
}

#[cfg(target_os = "linux")]
impl ksni::Tray for LinuxTray {
    fn id(&self) -> String {
        "com.gs.droidpilot".into()
    }
    fn title(&self) -> String {
        "DroidPilot".into()
    }
    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        vec![self.icon.clone()]
    }
    fn activate(&mut self, _: i32, _: i32) {
        let _ = self.events.try_send(Action::Show);
    }
    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        use ksni::menu::StandardItem;
        vec![
            StandardItem {
                label: "显示主窗口".into(),
                activate: Box::new(|t: &mut Self| {
                    let _ = t.events.try_send(Action::Show);
                }),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: "退出 DroidPilot".into(),
                activate: Box::new(|t: &mut Self| {
                    let _ = t.events.try_send(Action::Quit);
                }),
                ..Default::default()
            }
            .into(),
        ]
    }
    fn watcher_offline(&self, _: ksni::OfflineReason) -> bool {
        let _ = self.events.try_send(Action::Unavailable);
        false
    }
}

#[cfg(target_os = "linux")]
async fn create(events: Sender<Action>) -> anyhow::Result<Handle> {
    use ksni::TrayMethods;
    let pixels = icon()?;
    let (width, height) = pixels.dimensions();
    let mut data = pixels.into_raw();
    for rgba in data.as_chunks_mut::<4>().0 {
        rgba.rotate_right(1);
    }
    let tray = LinuxTray {
        events,
        icon: ksni::Icon {
            width: width as i32,
            height: height as i32,
            data,
        },
    };
    Ok(tray.spawn().await?)
}
