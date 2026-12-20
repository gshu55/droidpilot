use gpui::{
    AnyView, App, Background, BoxShadow, Context, Div, FontWeight, Hsla, Image, ImageFormat, Img,
    ObjectFit, SharedString, Stateful, Svg, Window, WindowAppearance, WindowBackgroundAppearance,
    div, img, linear_color_stop, linear_gradient, prelude::*, px, rgb, svg,
};
use serde::{Deserialize, Serialize};
use std::sync::{Arc, LazyLock};

pub const DEFAULT_BLUE: u32 = 0x205bd8;
pub const DEFAULT_SILVER: u32 = 0xe2e2e2;
pub const WHITE: u32 = 0xffffff;
pub const RAIL: u32 = 0x151515;
pub const RAIL_TEXT: u32 = 0xeaeaea;
pub const RAIL_WIDTH: f32 = 46.0;
pub const CONTROL_RADIUS: f32 = 10.0;
pub const PANEL_RADIUS: f32 = 20.0;
pub const TOOL_SIZE: f32 = 36.0;

pub const WINDOW_MATERIAL: WindowBackgroundAppearance = if cfg!(any(windows, target_os = "macos")) {
    WindowBackgroundAppearance::Blurred
} else {
    WindowBackgroundAppearance::Opaque
};

pub fn default_accent(dark: bool) -> u32 {
    if dark { DEFAULT_SILVER } else { DEFAULT_BLUE }
}

pub fn alpha(color: u32, opacity: f32) -> Hsla {
    Hsla::from(rgb(color)).alpha(opacity)
}

fn gradient(angle: f32, from: Hsla, to: Hsla) -> Background {
    linear_gradient(
        angle,
        linear_color_stop(from, 0.),
        linear_color_stop(to, 1.),
    )
}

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
            .border_color(theme.rim())
            .rounded(px(CONTROL_RADIUS))
            .bg(theme.overlay())
            .shadow_sm()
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
    pub fn new(mode: Mode, accent: Option<u32>, system: WindowAppearance) -> Self {
        let dark = matches!(
            mode.appearance().unwrap_or(system),
            WindowAppearance::Dark | WindowAppearance::VibrantDark
        );
        let (paper, surface, ink, muted, line) = if dark {
            (0x111111, 0x232323, 0xf6f6f6, 0xc4c4c4, 0x454545)
        } else {
            (0xf4f7fc, WHITE, 0x101c32, 0x43536b, 0xd5dfec)
        };
        let primary = accent.unwrap_or_else(|| default_accent(dark)) & 0xffffff;
        let on_primary = if luminance(primary) > 0.179 {
            0x000000
        } else {
            WHITE
        };
        let tint = if dark {
            0x424242
        } else {
            mix(surface, primary, 0.085)
        };
        let mut accent = primary;
        // Keep links and selected tabs readable even for a very light or very dark custom color.
        let glass = if dark { 0x535353 } else { 0xdce6f4 };
        while contrast(accent, tint) < 4.5 || contrast(accent, glass) < 4.5 {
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

    pub fn rim(self) -> Hsla {
        alpha(WHITE, if self.dark { 0.18 } else { 0.87 })
    }

    pub fn divider(self) -> Hsla {
        alpha(self.ink, if self.dark { 0.13 } else { 0.1 })
    }

    pub fn backdrop(self) -> Background {
        // Keep the window legible even when the compositor doesn't supply blur.
        let opacity = if WINDOW_MATERIAL == WindowBackgroundAppearance::Opaque {
            1.
        } else {
            0.94
        };
        if self.dark {
            return gradient(145., alpha(0x0b0b0b, opacity), alpha(0x181818, opacity));
        }
        gradient(
            145.,
            alpha(mix(self.paper, self.primary, 0.04), opacity),
            alpha(mix(self.paper, self.primary, 0.15), opacity),
        )
    }

    pub fn reflections(self) -> Img {
        static ART: LazyLock<Arc<Image>> = LazyLock::new(|| {
            Arc::new(Image::from_bytes(
                ImageFormat::Svg,
                include_bytes!("../assets/reflections.svg").to_vec(),
            ))
        });
        img(ART.clone())
            .absolute()
            .inset_0()
            .size_full()
            .object_fit(ObjectFit::Fill)
            .grayscale(self.dark)
            .opacity(if self.dark { 0.26 } else { 0.76 })
    }

    pub fn frost(self) -> Background {
        if self.dark {
            gradient(155., alpha(0x393939, 0.77), alpha(0x202020, 0.72))
        } else {
            gradient(155., alpha(WHITE, 0.79), alpha(0xf6fbff, 0.57))
        }
    }

    // Popovers can sit directly over text, so they need a denser material.
    pub fn overlay(self) -> Background {
        gradient(160., alpha(self.surface, 0.99), alpha(self.paper, 0.96))
    }

    pub fn panel(self) -> Div {
        div()
            .rounded(px(PANEL_RADIUS))
            .border_1()
            .border_color(self.rim())
            .bg(self.frost())
            .shadow(vec![
                BoxShadow::new(
                    px(0.),
                    px(6.),
                    if self.dark {
                        alpha(0, 0.36)
                    } else {
                        alpha(0x061b42, 0.11)
                    },
                )
                .blur_radius(px(18.))
                .spread_radius(px(-4.)),
                BoxShadow::new(
                    px(0.),
                    px(1.),
                    alpha(WHITE, if self.dark { 0.13 } else { 0.62 }),
                )
                .blur_radius(px(2.))
                .inset(),
            ])
    }

    pub fn success(self) -> u32 {
        if self.dark { 0x80d8ae } else { 0x006c52 }
    }

    pub fn warning(self) -> u32 {
        if self.dark { 0xffce7a } else { 0x914900 }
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
        let updated = Palette::new(
            app.preferences.mode,
            app.preferences.accent_override(),
            w.appearance(),
        );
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
        (
            DWMWA_CAPTION_COLOR,
            bgr(if p.dark {
                p.paper
            } else {
                mix(p.paper, p.primary, 0.06)
            }),
        ),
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
    WindowMinimize,
    WindowMaximize,
    WindowRestore,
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
    static LOGO: LazyLock<Arc<gpui::Image>> = LazyLock::new(|| {
        Arc::new(gpui::Image::from_bytes(
            gpui::ImageFormat::Png,
            include_bytes!("../../src-tauri/icons/128x128.png").to_vec(),
        ))
    });
    gpui::img(LOGO.clone()).size(px(size)).flex_none()
}

pub fn connection_art(width: f32) -> Img {
    static CONNECT: LazyLock<Arc<Image>> = LazyLock::new(|| {
        Arc::new(Image::from_bytes(
            ImageFormat::Svg,
            include_bytes!("../assets/connect.svg").to_vec(),
        ))
    });
    img(CONNECT.clone())
        .w(px(width))
        .h(px(width * 140. / 220.))
        .flex_none()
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

pub fn segments(p: Palette) -> Div {
    p.panel()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(2.))
        .p(px(4.))
        .rounded_full()
}

pub fn segment(
    p: Palette,
    id: &'static str,
    label: &'static str,
    glyph: Icon,
    selected: bool,
) -> Stateful<Div> {
    let fg = if selected { p.accent } else { p.ink };
    div()
        .id(id)
        .debug_selector(move || id.to_owned())
        .role(gpui::Role::Button)
        .aria_label(label)
        .aria_toggled(selected.into())
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .h(px(34.))
        .px(px(12.))
        .gap(px(6.))
        .rounded_full()
        .text_size(px(13.))
        .font_weight(if selected {
            FontWeight::SEMIBOLD
        } else {
            FontWeight::MEDIUM
        })
        .text_color(rgb(fg))
        .cursor_pointer()
        .when(selected, |s| {
            s.bg(if p.dark {
                gradient(165., alpha(0x535353, 1.), alpha(0x414141, 1.))
            } else {
                gradient(165., alpha(WHITE, 1.), alpha(0xf4f9ff, 0.96))
            })
            .shadow(vec![
                BoxShadow::new(px(0.), px(1.), alpha(0, 0.2)).blur_radius(px(4.)),
                BoxShadow::new(px(0.), px(1.), p.rim()).inset(),
            ])
        })
        .when(!selected, |s| s.hover(move |s| s.bg(alpha(p.ink, 0.06))))
        .active(move |s| s.bg(rgb(p.tint)))
        .child(icon(glyph, 16., fg))
        .child(label)
}

pub fn action_button(
    p: Palette,
    id: impl Into<gpui::ElementId>,
    label: impl Into<SharedString>,
    primary: bool,
) -> Stateful<Div> {
    let fg = if primary { p.on_primary } else { p.ink };
    let edge = if p.on_primary == WHITE { 0 } else { WHITE };
    let fill = if primary {
        // Shade away from the label color so custom accents retain contrast.
        let shade = mix(p.primary, edge, 0.12);
        let (top, bottom) = if edge == 0 {
            (p.primary, shade)
        } else {
            (shade, p.primary)
        };
        gradient(180., rgb(top).into(), rgb(bottom).into())
    } else if p.dark {
        gradient(165., alpha(0x686868, 0.54), alpha(0x484848, 0.50))
    } else {
        gradient(165., alpha(WHITE, 0.97), alpha(0xf4f9ff, 0.76))
    };
    let shadow = if p.dark {
        0
    } else if primary {
        mix(0x0c1836, p.primary, 0.6)
    } else {
        0x081937
    };
    div()
        .id(id)
        .role(gpui::Role::Button)
        .aria_label(label)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .rounded_full()
        .border_1()
        .border_color(if primary {
            alpha(p.on_primary, 0.23)
        } else {
            p.rim()
        })
        .bg(fill)
        .shadow(vec![
            BoxShadow::new(
                px(0.),
                px(2.),
                alpha(shadow, if primary { 0.26 } else { 0.14 }),
            )
            .blur_radius(px(5.))
            .spread_radius(px(-1.)),
            BoxShadow::new(
                px(0.),
                px(1.),
                alpha(WHITE, if p.dark { 0.16 } else { 0.35 }),
            )
            .blur_radius(px(2.))
            .inset(),
        ])
        .text_color(rgb(fg))
        .text_size(px(12.))
        .font_weight(FontWeight::MEDIUM)
        .cursor_pointer()
        .hover(move |s| {
            s.bg(rgb(if primary {
                mix(p.primary, edge, 0.12)
            } else {
                p.tint
            }))
            .border_color(alpha(p.accent, 0.32))
        })
        .active(move |s| {
            s.shadow_none().bg(rgb(if primary {
                mix(p.primary, edge, 0.25)
            } else {
                mix(p.tint, p.ink, 0.09)
            }))
        })
}

pub fn button(
    p: Palette,
    id: impl Into<gpui::ElementId>,
    label: impl Into<gpui::SharedString>,
    symbol: Icon,
    primary: bool,
) -> Stateful<Div> {
    let label = label.into();
    let fg = if primary { p.on_primary } else { p.ink };
    action_button(p, id, label.clone(), primary)
        .gap(px(7.))
        .h(px(34.))
        .px(px(14.))
        .child(icon(symbol, 15., fg))
        .child(label)
}

#[cfg(test)]
mod theme_tests {
    use super::*;

    #[test]
    fn dark_materials_stay_neutral_with_any_accent() {
        let base = Palette::new(Mode::Dark, None, WindowAppearance::Light);
        for accent in [None, Some(0xde2800), Some(DEFAULT_BLUE)] {
            let p = Palette::new(Mode::System, accent, WindowAppearance::VibrantDark);
            let neutral = |color| {
                let [_, r, g, b] = u32::to_be_bytes(color);
                assert!(r == g && g == b, "unexpected hue #{color:06x}");
            };
            for color in [p.paper, p.surface, p.ink, p.muted, p.line, p.tint] {
                neutral(color);
            }
            if accent.is_none() {
                neutral(p.accent);
                neutral(p.primary);
            }
            assert_eq!(p.backdrop(), base.backdrop());
            assert_eq!(p.frost(), base.frost());
            assert_eq!(p.overlay(), base.overlay());
        }
    }

    #[test]
    fn mode_override_system_changes_and_custom_accent_contrast() {
        for system in [WindowAppearance::Light, WindowAppearance::Dark] {
            for (mode, dark) in [
                (Mode::System, system == WindowAppearance::Dark),
                (Mode::Light, false),
                (Mode::Dark, true),
            ] {
                for color in [DEFAULT_BLUE, 0, WHITE, 0x838383, 0xffedca] {
                    let p = Palette::new(mode, Some(color), system);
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
