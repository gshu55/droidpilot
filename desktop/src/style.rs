use gpui::{
    AnyView, App, Context, Div, FontWeight, SharedString, Stateful, Svg, Window, WindowAppearance,
    div, prelude::*, px, rgb, svg,
};
use serde::{Deserialize, Serialize};

pub const DEFAULT_BLUE: u32 = 0x205bd8;
pub const WHITE: u32 = 0xffffff;
pub const RAIL: u32 = 0x12151a;
pub const RAIL_TEXT: u32 = 0xe7eaf0;
pub const RAIL_WIDTH: f32 = 46.0;
pub const CONTROL_RADIUS: f32 = 6.0;
pub const TOOL_SIZE: f32 = 36.0;

struct Hint {
    label: SharedString,
    shortcut: Option<&'static str>,
}

pub fn hint(label: SharedString, shortcut: Option<&'static str>, cx: &mut App) -> AnyView {
    cx.new(|_| Hint { label, shortcut }).into()
}

impl Render for Hint {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Palette::get(cx);
        gpui_base::Tooltip::new("tool-hint")
            .flex()
            .items_center()
            .gap(px(10.))
            .px(px(9.))
            .py(px(5.))
            .border_1()
            .border_color(rgb(theme.line))
            .rounded(px(CONTROL_RADIUS))
            .bg(rgb(theme.surface))
            .font_family(typeface())
            .text_size(px(12.))
            .line_height(px(16.))
            .text_color(rgb(theme.ink))
            .whitespace_nowrap()
            .child(self.label.clone())
            .when_some(self.shortcut, |hint, keys| {
                hint.child(div().text_color(rgb(theme.muted)).child(keys))
            })
    }
}

#[derive(Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Debug)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    #[default]
    System,
    Light,
    Dark,
}
impl Mode {
    pub fn appearance(self) -> Option<WindowAppearance> {
        match self {
            Self::System => None,
            Self::Light => Some(WindowAppearance::Light),
            Self::Dark => Some(WindowAppearance::Dark),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Palette {
    pub dark: bool,
    pub ink: u32,
    pub muted: u32,
    pub paper: u32,
    pub surface: u32,
    pub line: u32,
    pub accent: u32,
    pub tint: u32,
    pub primary: u32,
    pub on_primary: u32,
}
impl Palette {
    pub fn apply_input_colors(self, cx: &mut App) {
        use gpui_base::{ColorTokens, Theme, ThemeAppearance};
        let base = Theme::global_mut(cx);
        base.appearance = if self.dark {
            ThemeAppearance::Dark
        } else {
            ThemeAppearance::Light
        };
        let mut colors = if self.dark {
            ColorTokens::dark()
        } else {
            ColorTokens::light()
        };
        colors.foreground = rgb(self.ink).into();
        colors.surface = rgb(self.surface).into();
        colors.primary = rgb(self.primary).into();
        colors.primary_foreground = rgb(self.on_primary).into();
        colors.ring = rgb(self.accent).into();
        colors.selection = gpui::Hsla::from(rgb(self.accent)).alpha(0.28);
        base.tokens.colors = colors;
        base.tokens.radius.sm = px(CONTROL_RADIUS);
        base.tokens.radius.md = px(CONTROL_RADIUS);
        base.tokens.radius.lg = px(CONTROL_RADIUS);
        base.tokens.radius.xl = px(CONTROL_RADIUS);
    }
    pub fn get(cx: &App) -> Self {
        cx.global::<crate::Desktop>().palette
    }
    pub fn new(mode: Mode, accent: u32, system: WindowAppearance) -> Self {
        let dark = matches!(
            mode.appearance().unwrap_or(system),
            WindowAppearance::Dark | WindowAppearance::VibrantDark
        );
        let (paper, surface, ink, muted, line) = if dark {
            (0x111317, 0x1b1e24, 0xf0f2f5, 0xa9b1bd, 0x373d47)
        } else {
            (0xf5f6f8, WHITE, 0x15181e, 0x596476, 0xdce1e8)
        };
        let primary = accent & 0xffffff;
        let on_primary = if luminance(primary) > 0.179 {
            0x000000
        } else {
            WHITE
        };
        let tint = mix(surface, primary, if dark { 0.19 } else { 0.085 });
        let mut accent = primary;
        // Keep links and selected tabs readable even for a very light or very dark custom color.
        while contrast(accent, tint) < 4.5 || contrast(accent, surface) < 4.5 {
            accent = mix(accent, if dark { WHITE } else { 0 }, 0.12);
        }
        Self {
            dark,
            ink,
            muted,
            paper,
            surface,
            line,
            accent,
            tint,
            primary,
            on_primary,
        }
    }
}

pub(crate) fn mix(a: u32, b: u32, amount: f32) -> u32 {
    let ch = |shift: u32| {
        let x = ((a >> shift) & 255) as f32;
        let y = ((b >> shift) & 255) as f32;
        (x + (y - x) * amount).round() as u32
    };
    (ch(16) << 16) | (ch(8) << 8) | ch(0)
}
fn luminance(rgb: u32) -> f32 {
    let ch = |shift: u32| {
        let v = ((rgb >> shift) & 255) as f32 / 255.;
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * ch(16) + 0.7152 * ch(8) + 0.0722 * ch(0)
}
pub(crate) fn contrast(a: u32, b: u32) -> f32 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

pub fn watch_appearance(w: &mut Window, cx: &mut App) {
    apply_chrome(w, Palette::get(cx));
    w.observe_window_appearance(|w, cx| {
        let app = cx.global::<crate::Desktop>();
        let updated = Palette::new(app.preferences.mode, app.preferences.accent, w.appearance());
        if updated != app.palette {
            cx.global_mut::<crate::Desktop>().palette = updated;
            updated.apply_input_colors(cx);
            cx.refresh_windows();
        }
        apply_chrome(w, updated);
    })
    .detach();
}

#[cfg(windows)]
pub fn apply_chrome(w: &Window, p: Palette) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows_sys::Win32::Graphics::Dwm::{
        DWMWA_CAPTION_COLOR, DWMWA_TEXT_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute,
    };
    let Ok(handle) = HasWindowHandle::window_handle(w) else {
        return;
    };
    let RawWindowHandle::Win32(raw) = handle.as_raw() else {
        return;
    };
    let bgr = |c: u32| ((c & 255) << 16) | (c & 0xff00) | (c >> 16);
    for (attr, value) in [
        (DWMWA_USE_IMMERSIVE_DARK_MODE, u32::from(p.dark)),
        (DWMWA_CAPTION_COLOR, bgr(p.surface)),
        (DWMWA_TEXT_COLOR, bgr(p.ink)),
    ] {
        // DWM copies this DWORD synchronously for the live window handle.
        unsafe {
            DwmSetWindowAttribute(
                raw.hwnd.get() as _,
                attr as u32,
                (&value as *const u32).cast(),
                4,
            );
        }
    }
}
#[cfg(not(windows))]
pub fn apply_chrome(_: &Window, _: Palette) {}

pub fn typeface() -> &'static str {
    if cfg!(target_os = "windows") {
        "Microsoft YaHei UI"
    } else if cfg!(target_os = "macos") {
        "PingFang SC"
    } else {
        "sans-serif"
    }
}

#[derive(Clone, Copy)]
pub enum Icon {
    Phone,
    Devices,
    Refresh,
    Open,
    Back,
    Home,
    Recent,
    Camera,
    Copy,
    Paste,
    Expand,
    Pin,
    Trash,
    VolumeUp,
    VolumeDown,
    Mute,
    Rotate,
    Shake,
    Record,
    Automation,
    Play,
    Pause,
    Stop,
    Folder,
    Drive,
    File,
    Terminal,
    Upload,
    Transfer,
    Settings,
    Up,
    Sun,
    Moon,
    Check,
    Close,
    Computer,
    Info,
}

include!(concat!(env!("OUT_DIR"), "/action_icons.rs"));

pub fn icon(kind: Icon, size: f32, color: u32) -> Svg {
    svg()
        .data(icon_data(kind))
        .size(px(size))
        .flex_none()
        .text_color(rgb(color))
}

pub fn app_icon(size: f32) -> gpui::Img {
    use std::sync::{Arc, LazyLock};
    static LOGO: LazyLock<Arc<gpui::Image>> = LazyLock::new(|| {
        Arc::new(gpui::Image::from_bytes(
            gpui::ImageFormat::Png,
            include_bytes!("../../src-tauri/icons/128x128.png").to_vec(),
        ))
    });
    gpui::img(LOGO.clone()).size(px(size)).flex_none()
}

pub fn dot(color: u32) -> Div {
    div().size(px(7.)).flex_none().rounded_full().bg(rgb(color))
}

pub fn square_button(
    id: impl Into<gpui::ElementId>,
    label: impl Into<gpui::SharedString>,
    edge: f32,
) -> Stateful<Div> {
    div()
        .id(id)
        .role(gpui::Role::Button)
        .aria_label(label)
        .size(px(edge))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(CONTROL_RADIUS))
}

pub fn tool_scrollbar(handle: &gpui::ScrollHandle, theme: Palette) -> gpui_base::Scrollbar {
    let track = |s: gpui_base::ScrollbarTrackStyle| {
        s.width(px(8.))
            .bg(gpui::transparent_black())
            .border_color(gpui::transparent_black())
    };
    let thumb = |s: gpui_base::ScrollbarThumbStyle| {
        s.width(px(3.))
            .radius(px(2.))
            .inset(px(1.))
            .bg(gpui::Hsla::from(rgb(theme.muted)).alpha(0.55))
    };
    let active = |s: gpui_base::ScrollbarThumbStyle| {
        s.width(px(4.))
            .radius(px(2.))
            .inset(px(1.))
            .bg(rgb(theme.muted))
    };
    gpui_base::Scrollbar::vertical(handle)
        .mode(gpui_base::ScrollbarMode::Always)
        .styles(|s| {
            s.track(track)
                .track_hover(track)
                .track_active(track)
                .thumb(thumb)
                .thumb_hover(active)
                .thumb_active(active)
        })
}

#[cfg(test)]
mod theme_tests {
    use super::*;
    #[test]
    fn mode_override_system_changes_and_custom_accent_contrast() {
        for system in [WindowAppearance::Light, WindowAppearance::Dark] {
            for (mode, dark) in [
                (Mode::System, system == WindowAppearance::Dark),
                (Mode::Light, false),
                (Mode::Dark, true),
            ] {
                for color in [DEFAULT_BLUE, 0, WHITE, 0x838383, 0xffedca] {
                    let p = Palette::new(mode, color, system);
                    assert_eq!(p.dark, dark);
                    assert_eq!(p.primary, color);
                    assert!(
                        contrast(p.accent, p.tint) >= 4.5 && contrast(p.accent, p.surface) >= 4.5
                    );
                    assert!(contrast(p.primary, p.on_primary) >= 4.5);
                }
            }
        }
    }
}

pub fn button(
    p: Palette,
    id: impl Into<gpui::ElementId>,
    label: impl Into<gpui::SharedString>,
    symbol: Icon,
    primary: bool,
) -> Stateful<Div> {
    let (bg, fg, border, hover) = if primary {
        (
            p.primary,
            p.on_primary,
            p.accent,
            mix(p.primary, p.on_primary, 0.12),
        )
    } else {
        (p.surface, p.ink, p.line, p.tint)
    };
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .gap(px(7.))
        .h(px(33.))
        .px(px(12.))
        .border_1()
        .border_color(rgb(border))
        .rounded(px(CONTROL_RADIUS))
        .bg(rgb(bg))
        .text_color(rgb(fg))
        .text_size(px(12.))
        .font_weight(FontWeight::MEDIUM)
        .cursor_pointer()
        .hover(move |s| s.bg(rgb(hover)))
        .child(icon(symbol, 14., fg))
        .child(label.into())
}
