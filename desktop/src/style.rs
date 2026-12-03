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

fn mix(a: u32, b: u32, amount: f32) -> u32 {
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
fn contrast(a: u32, b: u32) -> f32 {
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
    Tray,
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

macro_rules! glyph {
    ($drawing:literal) => { concat!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="black" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round">"#, $drawing, "</svg>") };
}

pub fn icon(kind: Icon, size: f32, color: u32) -> Svg {
    let data = match kind {
        Icon::Phone => glyph!(
            r#"<rect x="6.5" y="2" width="11" height="20" rx="2.5"/><path d="M10 5h4m-3 14h2"/>"#
        ),
        Icon::Devices => glyph!(
            r#"<rect x="2" y="4" width="14" height="12" rx="2"/><path d="M6 20h6m-3-4v4"/><rect x="15" y="9" width="7" height="12" rx="1.5"/>"#
        ),
        Icon::Refresh => glyph!(
            r#"<path d="M20 10a8 8 0 0 0-13-5L3 9m0-5v5h5m-4 5a8 8 0 0 0 13 5l4-4m0 5v-5h-5"/>"#
        ),
        Icon::Open => glyph!(
            r#"<path d="M14 4h6v6m0-6-9 9m-1-8H5a1 1 0 0 0-1 1v13a1 1 0 0 0 1 1h13a1 1 0 0 0 1-1v-5"/>"#
        ),
        Icon::Back => glyph!(r#"<path d="m10 5-7 7 7 7M3 12h17"/>"#),
        Icon::Home => glyph!(r#"<path d="m3 10 9-7 9 7M5 9v11h14V9"/>"#),
        Icon::Recent => glyph!(
            r#"<rect x="8" y="4" width="12" height="14" rx="2"/><path d="M4 8v12a1 1 0 0 0 1 1h10"/>"#
        ),
        Icon::Camera => {
            glyph!(r#"<path d="M3 7h4l2-3h6l2 3h4v13H3z"/><circle cx="12" cy="13" r="3.5"/>"#)
        }
        Icon::Copy => glyph!(
            r#"<rect x="8" y="8" width="12" height="13" rx="2"/><path d="M15 8V5a2 2 0 0 0-2-2H5a2 2 0 0 0-2 2v8a2 2 0 0 0 2 2h3"/>"#
        ),
        Icon::Paste => glyph!(
            r#"<rect x="5" y="5" width="14" height="16" rx="2"/><rect x="9" y="2.5" width="6" height="5" rx="1" fill="white"/><path d="M9 12h6m-6 4h4"/>"#
        ),
        Icon::Expand => glyph!(r#"<path d="M3 9V3h6m6 0h6v6m0 6v6h-6m-6 0H3v-6"/>"#),
        Icon::Pin => glyph!(r#"<path d="m15 3 6 6-3 1-4 5-1 3-7-7 3-1 5-4zM9.5 14.5 3 21"/>"#),
        Icon::Info => glyph!(r#"<circle cx="12" cy="12" r="9"/><path d="M12 11v5m0-9v.2"/>"#),
        Icon::Tray => {
            glyph!(r#"<path d="M12 3v10m-4-4 4 4 4-4M3 14l3-5m15 5-3-5M3 14h5l2 3h4l2-3h5v6H3z"/>"#)
        }
        Icon::Trash => glyph!(r#"<path d="M3 6h18M9 6V3h6v3M5 6l1 15h12l1-15M10 10v7m4-7v7"/>"#),
        Icon::VolumeUp => glyph!(r#"<path d="M3 9h4l5-4v14l-5-4H3zM19 9v6m-3-3h6"/>"#),
        Icon::VolumeDown => glyph!(r#"<path d="M3 9h4l5-4v14l-5-4H3zM16 12h6"/>"#),
        Icon::Mute => glyph!(r#"<path d="M3 9h4l5-4v14l-5-4H3zM16 9l6 6m0-6l-6 6"/>"#),
        Icon::Rotate => glyph!(
            r#"<rect x="6" y="8" width="9" height="13" rx="2" transform="rotate(-38 10.5 14.5)"/><path d="M8 4a9 9 0 0 1 13 8m0-5v5h-5"/>"#
        ),
        Icon::Shake => glyph!(
            r#"<rect x="8" y="4" width="8" height="16" rx="2"/><path d="M4 6C1.5 9 1.5 15 4 18m16-12c2.5 3 2.5 9 0 12M6 9c-1 2-1 4 0 6m12-6c1 2 1 4 0 6"/>"#
        ),
        Icon::Record => glyph!(
            r#"<circle cx="12" cy="12" r="9"/><circle cx="12" cy="12" r="4" fill="black" stroke="none"/>"#
        ),
        Icon::Automation => glyph!(
            r#"<circle cx="10" cy="9" r="6"/><circle cx="10" cy="9" r="2"/><path d="m12 11 8 4-4 1-1 4z" fill="black"/>"#
        ),
        Icon::Play => glyph!(r#"<path d="m7 4 13 8-13 8z"/>"#),
        Icon::Pause => glyph!(r#"<path d="M8 5v14m8-14v14" stroke-width="3"/>"#),
        Icon::Stop => glyph!(
            r#"<rect x="5" y="5" width="14" height="14" rx="2" fill="black" stroke="none"/>"#
        ),
        Icon::Folder => glyph!(
            r#"<path d="M3 7V5a1 1 0 0 1 1-1h5l2 3h9a1 1 0 0 1 1 1v10a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V7z"/>"#
        ),
        Icon::Drive => glyph!(
            r#"<path d="M5 5h14l3 10v4a1 1 0 0 1-1 1H3a1 1 0 0 1-1-1v-4zM2 15h20m-5 2.5h2"/>"#
        ),
        Icon::File => glyph!(r#"<path d="M6 3h8l4 4v14H6zM14 3v5h4"/>"#),
        Icon::Terminal => glyph!(
            r#"<rect x="2" y="4" width="20" height="16" rx="2"/><path d="m5 9 3 3-3 3m6 0h5"/>"#
        ),
        Icon::Upload => glyph!(r#"<path d="M12 16V3m-5 5 5-5 5 5M4 16v4h16v-4"/>"#),
        Icon::Transfer => glyph!(r#"<path d="M3 8h17l-4-4m5 12H4l4 4"/>"#),
        Icon::Settings => glyph!(
            r#"<path d="M3 7h8m4 0h6M3 17h3m4 0h11"/><circle cx="13" cy="7" r="2"/><circle cx="8" cy="17" r="2"/>"#
        ),
        Icon::Up => glyph!(r#"<path d="M12 20V4m-7 7 7-7 7 7"/>"#),
        Icon::Sun => glyph!(
            r#"<circle cx="12" cy="12" r="4"/><path d="M12 2v2m0 16v2M2 12h2m16 0h2M5 5l2 2m10 10 2 2M19 5l-2 2M7 17l-2 2"/>"#
        ),
        Icon::Moon => glyph!(r#"<path d="M20 14A8.5 8.5 0 0 1 10 3 8.8 8.8 0 1 0 20 14z"/>"#),
        Icon::Check => glyph!(r#"<path d="m4 12 5 5L20 6"/>"#),
        Icon::Close => glyph!(r#"<path d="m6 6 12 12M18 6 6 18"/>"#),
        Icon::Computer => glyph!(
            r#"<rect x="2" y="3" width="20" height="14" rx="2"/><path d="M7 21h10m-5-4v4"/>"#
        ),
    };
    svg()
        .data(data.as_bytes())
        .size(px(size))
        .flex_none()
        .text_color(rgb(color))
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
