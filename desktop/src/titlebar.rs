use crate::style::{Icon, Palette, alpha, icon};
use gpui::{prelude::*, *};

pub const MIRROR_HEIGHT: f32 = 44.;
const RESIZE_EDGE: f32 = 4.;

// A Linux compositor can insist on drawing its own frame, even when we request one.
fn custom(w: &Window) -> bool {
    !w.is_fullscreen()
        && (!cfg!(target_os = "linux")
            || matches!(w.window_decorations(), Decorations::Client { .. }))
}

pub fn mirror_height(w: &Window) -> Pixels {
    px(if custom(w) { MIRROR_HEIGHT } else { 0. })
}

/// The drag surface sits behind the navigation and caption buttons. Both groups
/// occlude it so clicking them can never begin a window move.
pub fn bar(height: f32, inset: f32, w: &mut Window, cx: &mut App) -> Div {
    let bar = div()
        .debug_selector(|| "titlebar".into())
        .relative()
        .flex_none()
        .flex()
        .items_center()
        .w_full()
        .h(px(height))
        .px(px(inset));
    if !custom(w) {
        return bar;
    }
    let drag = div().absolute().inset_0();
    if cfg!(windows) {
        return bar.child(drag.window_control_area(WindowControlArea::Drag));
    }

    // Wait for movement before starting the platform's drag loop so the second
    // press of a double-click can still reach the title bar.
    let pending = w.use_state(cx, |_, _| false);
    let drag = drag
        .on_mouse_down(
            MouseButton::Left,
            w.listener_for(&pending, |pending, e: &MouseDownEvent, w, _| {
                *pending = e.click_count == 1;
                if e.click_count == 2 {
                    if cfg!(target_os = "macos") {
                        w.titlebar_double_click();
                    } else if w.window_controls().maximize {
                        w.zoom_window();
                    }
                }
            }),
        )
        .on_mouse_up_out(
            MouseButton::Left,
            w.listener_for(&pending, |pending, _, _, _| *pending = false),
        )
        .on_mouse_up(
            MouseButton::Left,
            w.listener_for(&pending, |pending, _, _, _| *pending = false),
        )
        .on_mouse_move(
            w.listener_for(&pending, |pending, e: &MouseMoveEvent, w, _| {
                if std::mem::take(pending) && e.pressed_button == Some(MouseButton::Left) {
                    w.start_window_move();
                }
            }),
        )
        .when(
            cfg!(target_os = "linux") && w.window_controls().window_menu,
            |d| d.on_mouse_down(MouseButton::Right, |e, w, _| w.show_window_menu(e.position)),
        );
    bar.when(cfg!(target_os = "macos"), |bar| bar.pl(px(84.)))
        .child(drag)
}

pub fn controls(w: &Window, theme: Palette) -> Option<Div> {
    if !custom(w) || cfg!(target_os = "macos") {
        return None;
    }
    let supported = w.window_controls();
    let button = |id: &'static str, label: &'static str, glyph, area| {
        let hover = if area == WindowControlArea::Close {
            alpha(0xee4949, if theme.dark { 0.55 } else { 0.26 })
        } else {
            alpha(theme.ink, 0.12)
        };
        div()
            .id(id)
            .debug_selector(move || id.into())
            .role(Role::Button)
            .aria_label(label)
            .flex_none()
            .w(px(36.))
            .h(px(30.))
            .rounded_full()
            .flex()
            .items_center()
            .justify_center()
            .hover(move |s| s.bg(hover))
            .active(move |s| s.bg(alpha(theme.ink, 0.22)))
            .child(icon(glyph, 16., theme.ink))
            // Windows delivers native caption commands (including WM_CLOSE) for
            // these hit regions. Handling on_click as well would run them twice.
            .when(cfg!(windows), |b| b.window_control_area(area))
            .when(cfg!(target_os = "linux"), |b| {
                b.on_click(move |_, w, cx| match area {
                    WindowControlArea::Min => w.minimize_window(),
                    WindowControlArea::Max => w.zoom_window(),
                    WindowControlArea::Close => {
                        if crate::tray::on_manager_close(w, cx) {
                            w.remove_window();
                        }
                    }
                    WindowControlArea::Drag => unreachable!(),
                })
            })
    };
    let (label, glyph) = if w.is_maximized() {
        ("还原", Icon::WindowRestore)
    } else {
        ("最大化", Icon::WindowMaximize)
    };
    Some(
        theme
            .panel()
            .occlude()
            .flex()
            .flex_none()
            .items_center()
            .rounded_full()
            .p(px(2.))
            .shadow_none()
            .border_color(theme.divider())
            .when(!w.is_window_active(), |d| d.opacity(0.76))
            .when(supported.minimize, |d| {
                d.child(button(
                    "window-min",
                    "最小化",
                    Icon::WindowMinimize,
                    WindowControlArea::Min,
                ))
            })
            .when(supported.maximize, |d| {
                d.child(button("window-max", label, glyph, WindowControlArea::Max))
            })
            .child(button(
                "window-close",
                "关闭",
                Icon::Close,
                WindowControlArea::Close,
            )),
    )
}

fn resizable_edges(w: &Window) -> Option<Tiling> {
    if !cfg!(target_os = "linux") || w.is_maximized() || w.is_fullscreen() {
        return None;
    }
    match w.window_decorations() {
        Decorations::Client { tiling } => Some(tiling),
        Decorations::Server => None,
    }
}

// Keep the entire touchable image clear of the left and bottom resize handles.
// The other two edges are already occupied by the title bar and side rail.
pub fn mirror_inset(w: &Window) -> Size<Pixels> {
    let Some(tiling) = resizable_edges(w) else {
        return Size::default();
    };
    size(
        px(if tiling.left { 0. } else { RESIZE_EDGE }),
        px(if tiling.bottom { 0. } else { RESIZE_EDGE * 2. }),
    )
}

// Windows and AppKit still resize the native frame. On Linux a client-decorated
// window supplies its own handles and must leave tiled edges to the compositor.
pub fn resize_edges(w: &Window) -> Vec<Div> {
    let Some(tiling) = resizable_edges(w) else {
        return Vec::new();
    };
    use CursorStyle::*;
    use ResizeEdge::*;
    let grip = |edge, cursor| {
        div().absolute().occlude().cursor(cursor).on_mouse_down(
            MouseButton::Left,
            move |_, w, cx| {
                cx.stop_propagation();
                w.start_window_resize(edge);
            },
        )
    };
    let mut edges = Vec::with_capacity(8);
    for (top, tiled) in [(true, tiling.top), (false, tiling.bottom)] {
        if !tiled {
            let edge = grip(if top { Top } else { Bottom }, ResizeUpDown)
                .w_full()
                .h(px(RESIZE_EDGE));
            edges.push(if top { edge.top_0() } else { edge.bottom_0() });
        }
    }
    for (left, tiled) in [(true, tiling.left), (false, tiling.right)] {
        if tiled {
            continue;
        }
        let align = |d: Div| if left { d.left_0() } else { d.right_0() };
        edges.push(align(
            grip(if left { Left } else { Right }, ResizeLeftRight)
                .w(px(RESIZE_EDGE))
                .h_full(),
        ));
        if !tiling.top {
            let corner = if left {
                grip(TopLeft, ResizeUpLeftDownRight)
            } else {
                grip(TopRight, ResizeUpRightDownLeft)
            };
            edges.push(align(corner.top_0().size(px(RESIZE_EDGE * 2.))));
        }
        if !tiling.bottom {
            let corner = if left {
                grip(BottomLeft, ResizeUpRightDownLeft)
            } else {
                grip(BottomRight, ResizeUpLeftDownRight)
            };
            edges.push(align(corner.bottom_0().size(px(RESIZE_EDGE * 2.))));
        }
    }
    edges
}
