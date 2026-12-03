use gpui::Window;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

pub fn uses_system_menu(window: &Window) -> bool {
    matches!(
        HasWindowHandle::window_handle(window).map(|handle| handle.as_raw()),
        Ok(RawWindowHandle::Wayland(_))
    )
}

pub fn set(window: &Window, pinned: bool) -> anyhow::Result<()> {
    match HasWindowHandle::window_handle(window)?.as_raw() {
        #[cfg(windows)]
        RawWindowHandle::Win32(handle) => {
            use windows_sys::Win32::UI::WindowsAndMessaging::{
                HWND_NOTOPMOST, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetWindowPos,
            };
            // GPUI owns this HWND throughout the synchronous call on the window thread.
            let ok = unsafe {
                SetWindowPos(
                    handle.hwnd.get() as _,
                    if pinned { HWND_TOPMOST } else { HWND_NOTOPMOST },
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                )
            };
            if ok == 0 {
                return Err(std::io::Error::last_os_error().into());
            }
            Ok(())
        }
        #[cfg(target_os = "macos")]
        RawWindowHandle::AppKit(handle) => {
            use objc2_app_kit::{NSFloatingWindowLevel, NSNormalWindowLevel, NSView};
            // The raw GPUI view is live and this callback runs on AppKit's main thread.
            let view = unsafe { handle.ns_view.cast::<NSView>().as_ref() };
            let window = view
                .window()
                .ok_or_else(|| anyhow::anyhow!("找不到设备窗口"))?;
            window.setLevel(if pinned {
                NSFloatingWindowLevel
            } else {
                NSNormalWindowLevel
            });
            Ok(())
        }
        #[cfg(target_os = "linux")]
        RawWindowHandle::Xcb(handle) => set_x11(handle.window.get(), pinned),
        #[cfg(target_os = "linux")]
        RawWindowHandle::Xlib(handle) => set_x11(handle.window.try_into()?, pinned),
        _ => anyhow::bail!("当前窗口环境不支持直接切换置顶"),
    }
}

#[cfg(target_os = "linux")]
fn set_x11(window: u32, pinned: bool) -> anyhow::Result<()> {
    use x11rb::protocol::xproto::{AtomEnum, ClientMessageEvent, ConnectionExt, EventMask};
    let (conn, _) = x11rb::connect(None)?;
    let atom =
        |name: &[u8]| -> anyhow::Result<u32> { Ok(conn.intern_atom(false, name)?.reply()?.atom) };
    let root = conn.get_geometry(window)?.reply()?.root;
    let above = atom(b"_NET_WM_STATE_ABOVE")?;
    let supported = conn
        .get_property(
            false,
            root,
            atom(b"_NET_SUPPORTED")?,
            AtomEnum::ATOM,
            0,
            u32::MAX,
        )?
        .reply()?;
    anyhow::ensure!(
        supported
            .value32()
            .is_some_and(|mut atoms| atoms.any(|a| a == above)),
        "当前窗口管理器未提供置顶功能"
    );
    let event = ClientMessageEvent::new(
        32,
        window,
        atom(b"_NET_WM_STATE")?,
        [u32::from(pinned), above, 0, 1, 0],
    );
    conn.send_event(
        false,
        root,
        EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY,
        event,
    )?
    .check()?;
    Ok(())
}
