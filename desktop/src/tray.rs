use crate::{Desktop, manager::Manager, show_manager, stow_manager};
use async_channel::Sender;
use gpui::{App, Context, Window, WindowHandle};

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

pub fn hide(w: &mut Window, cx: &mut Context<Manager>) {
    if cx.global::<Desktop>().tray.is_some() {
        stow_manager(w, cx);
    } else if !cx.global::<Desktop>().starting_tray
        && let Some(manager) = cx.global::<Desktop>().manager
    {
        cx.global_mut::<Desktop>().starting_tray = true;
        start(manager, cx);
    }
}

fn start(manager: WindowHandle<Manager>, cx: &mut App) {
    cx.spawn(async move |cx| {
        let (send, events) = async_channel::unbounded();
        let tray = create(send).await;
        let ready = tray.is_ok();
        cx.update(|cx| {
            cx.global_mut::<Desktop>().starting_tray = false;
            match tray {
                Ok(tray) => {
                    cx.global_mut::<Desktop>().tray = Some(tray);
                    let _ = manager.update(cx, |_, w, cx| stow_manager(w, cx));
                }
                Err(e) => {
                    let _ = manager.update(cx, |m, _, cx| m.tray_error(e, cx));
                }
            }
        });
        if !ready {
            return;
        }
        while let Ok(action) = events.recv().await {
            match action {
                Action::Show => cx.update(|cx| {
                    let _ = show_manager(cx);
                }),
                Action::Quit => {
                    cx.update(|cx| cx.quit());
                    break;
                }
                #[cfg(target_os = "linux")]
                Action::Unavailable => {
                    cx.update(|cx| {
                        cx.global_mut::<Desktop>().tray = None;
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
}

fn icon() -> anyhow::Result<image::RgbaImage> {
    Ok(image::load_from_memory(include_bytes!("../../src-tauri/icons/32x32.png"))?.into_rgba8())
}

#[cfg(any(windows, target_os = "macos"))]
async fn create(send: Sender<Action>) -> anyhow::Result<Handle> {
    use tray_icon::{
        MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent,
        menu::{Menu, MenuEvent, MenuItem},
    };
    let show = MenuItem::with_id("show-manager", "显示主窗口", true, None);
    let quit = MenuItem::with_id("quit", "退出 DroidPilot", true, None);
    let menu = Menu::with_items(&[&show, &quit])?;
    let pixels = icon()?;
    let (w, h) = pixels.dimensions();
    let handle = TrayIconBuilder::new()
        .with_id("droidpilot")
        .with_icon(tray_icon::Icon::from_rgba(pixels.into_raw(), w, h)?)
        .with_tooltip("DroidPilot")
        .with_menu(Box::new(menu))
        .with_menu_on_left_click(false)
        .build()?;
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
    Ok(handle)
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
    for rgba in data.chunks_exact_mut(4) {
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
