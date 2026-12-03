// A separate executable lets AppKit create both native windows on the main thread.
#[cfg(unix)]
#[path = "../src/window_pin.rs"]
mod window_pin;

#[cfg(unix)]
use gpui::{AppContext, AsyncApp, Empty, Window, WindowHandle};
#[cfg(unix)]
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

#[cfg(target_os = "macos")]
fn pinned(w: &Window) -> anyhow::Result<bool> {
    use objc2_app_kit::{NSFloatingWindowLevel, NSView};
    let RawWindowHandle::AppKit(handle) = HasWindowHandle::window_handle(w)?.as_raw() else {
        anyhow::bail!("expected AppKit");
    };
    let view = unsafe { handle.ns_view.cast::<NSView>().as_ref() };
    Ok(view.window().unwrap().level() == NSFloatingWindowLevel)
}

#[cfg(target_os = "linux")]
fn pinned(w: &Window) -> anyhow::Result<bool> {
    use x11rb::protocol::xproto::{AtomEnum, ConnectionExt};
    let id = match HasWindowHandle::window_handle(w)?.as_raw() {
        RawWindowHandle::Xcb(h) => h.window.get(),
        RawWindowHandle::Xlib(h) => h.window.try_into()?,
        _ => anyhow::bail!("expected X11"),
    };
    let (conn, _) = x11rb::connect(None)?;
    let above = conn
        .intern_atom(false, b"_NET_WM_STATE_ABOVE")?
        .reply()?
        .atom;
    let state = conn.intern_atom(false, b"_NET_WM_STATE")?.reply()?.atom;
    let reply = conn
        .get_property(false, id, state, AtomEnum::ATOM, 0, 128u32)?
        .reply()?;
    Ok(reply
        .value32()
        .is_some_and(|mut atoms| atoms.any(|a| a == above)))
}

#[cfg(unix)]
async fn check(
    a: WindowHandle<Empty>,
    b: WindowHandle<Empty>,
    cx: &mut AsyncApp,
) -> anyhow::Result<()> {
    use std::time::{Duration, Instant};
    cx.background_executor()
        .timer(Duration::from_millis(500))
        .await;
    for (handle, enable, expected) in [
        (a, true, [true, false]),
        (b, true, [true, true]),
        (a, false, [false, true]),
        (b, false, [false, false]),
    ] {
        handle.update(cx, |_, w, _| {
            anyhow::ensure!(
                !window_pin::uses_system_menu(w),
                "unexpected compositor menu"
            );
            window_pin::set(w, enable)
        })??;
        let deadline = Instant::now() + Duration::from_secs(8);
        loop {
            if [
                a.update(cx, |_, w, _| pinned(w))??,
                b.update(cx, |_, w, _| pinned(w))??,
            ] == expected
            {
                break;
            }
            anyhow::ensure!(
                Instant::now() < deadline,
                "native window levels did not change independently"
            );
            cx.background_executor()
                .timer(Duration::from_millis(50))
                .await;
        }
    }
    Ok(())
}

#[cfg(unix)]
fn main() {
    if std::env::var_os("DROIDPILOT_TEST_WINDOW_PIN").is_none() {
        return;
    }
    let (send, recv) = std::sync::mpsc::channel();
    gpui_platform::application().run(move |cx| {
        let a = cx
            .open_window(Default::default(), |_, cx| cx.new(|_| Empty))
            .unwrap();
        let b = cx
            .open_window(Default::default(), |_, cx| cx.new(|_| Empty))
            .unwrap();
        cx.spawn(async move |cx| {
            send.send(check(a, b, cx).await).unwrap();
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
    recv.recv().unwrap().unwrap();
}

#[cfg(windows)]
fn main() {} // The Windows native_pin_and_tray_restore test also checks shell-session continuity.
