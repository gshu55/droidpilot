use crate::{Desktop, feedback::Toasts, save_preferences, style::*, transfers::Preferences};
use gpui::{prelude::*, *};
use gpui_base::input::{InputEvent, InputState};

pub struct Settings {
    color: Entity<InputState>,
    toasts: Toasts,
}

impl Settings {
    pub fn new(w: &mut Window, toasts: Toasts, cx: &mut Context<Self>) -> Self {
        let prefs = &cx.global::<Desktop>().preferences;
        let hex = format!("#{:06X}", prefs.accent);
        let color = cx.new(|cx| {
            InputState::new(w, cx)
                .default_value(hex)
                .placeholder("#RRGGBB")
        });
        cx.subscribe(&color, |v: &mut Self, _, e: &InputEvent, cx| {
            if matches!(e, InputEvent::PressEnter { .. }) {
                v.apply_hex(cx);
            }
        })
        .detach();
        if let Some(error) = cx.global::<Desktop>().preference_error.clone() {
            toasts.show(error, cx);
        }
        Self { color, toasts }
    }

    fn save(&mut self, change: impl FnOnce(&mut Preferences), cx: &mut Context<Self>) {
        let mut prefs = cx.global::<Desktop>().preferences.clone();
        change(&mut prefs);
        match save_preferences(prefs, cx) {
            Ok(()) => self.toasts.show("设置已保存", cx),
            Err(error) => self.toasts.show(error, cx),
        }
        cx.notify();
    }

    fn apply_hex(&mut self, cx: &mut Context<Self>) {
        let input = self.color.read(cx).value();
        let digits = input.trim().strip_prefix('#').unwrap_or(input.trim());
        if digits.len() == 6
            && digits.bytes().all(|b| b.is_ascii_hexdigit())
            && let Ok(color) = u32::from_str_radix(digits, 16)
        {
            self.save(|p| p.accent = color, cx);
        } else {
            self.toasts.show("请输入六位十六进制颜色，如 #205BD8", cx);
        }
    }

    fn pick_directory(&mut self, cx: &mut Context<Self>) {
        let dialog = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("选择电脑接收目录".into()),
        });
        cx.spawn(async move |view, cx| {
            let Ok(result) = dialog.await else { return };
            let _ = view.update(cx, |v, cx| match result {
                Ok(Some(paths)) => {
                    if let Some(path) = paths.into_iter().next() {
                        v.save(|p| p.computer = path, cx);
                    }
                }
                Err(e) => {
                    v.toasts.show(e.to_string(), cx);
                }
                _ => {}
            });
        })
        .detach();
    }
}

impl Render for Settings {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Palette::get(cx);
        let prefs = cx.global::<Desktop>().preferences.clone();
        let section = || {
            div()
                .flex()
                .flex_col()
                .gap(px(11.))
                .p(px(15.))
                .rounded(px(CONTROL_RADIUS))
                .border_1()
                .border_color(rgb(theme.line))
                .bg(rgb(theme.surface))
        };
        let label = |name: &'static str| {
            div()
                .text_size(px(13.))
                .font_weight(FontWeight::SEMIBOLD)
                .child(name)
        };
        div()
            .id("settings-body")
            .size_full()
            .overflow_y_scroll()
            .p(px(22.))
            .text_size(px(13.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .child(
                        div()
                            .text_size(px(23.))
                            .font_weight(FontWeight::BOLD)
                            .child("设置"),
                    )
                    .child(
                        section().child(label("外观模式")).child(
                            div().flex().gap(px(7.)).children(
                                [
                                    (Mode::System, "跟随系统", Icon::Computer),
                                    (Mode::Light, "浅色", Icon::Sun),
                                    (Mode::Dark, "暗色", Icon::Moon),
                                ]
                                .into_iter()
                                .map(|(mode, name, glyph)| {
                                    button(theme, name, name, glyph, prefs.mode == mode).on_click(
                                        cx.listener(move |v, _, _, cx| {
                                            v.save(|p| p.mode = mode, cx)
                                        }),
                                    )
                                }),
                            ),
                        ),
                    )
                    .child(
                        section()
                            .child(label("主题色"))
                            .child(
                                div().flex().items_center().gap(px(7.)).children(
                                    [
                                        (DEFAULT_BLUE, "蓝色"),
                                        (0x394457, "石墨"),
                                        (0x6352b9, "靛紫"),
                                        (0x007887, "青蓝"),
                                        (0xad432e, "陶红"),
                                    ]
                                    .into_iter()
                                    .map(|(color, name)| {
                                        div()
                                            .id(name)
                                            .size(px(28.))
                                            .rounded(px(CONTROL_RADIUS))
                                            .border_2()
                                            .border_color(rgb(if color == prefs.accent {
                                                theme.ink
                                            } else {
                                                theme.line
                                            }))
                                            .bg(rgb(color))
                                            .cursor_pointer()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .when(color == prefs.accent, |d| {
                                                d.child(icon(Icon::Check, 15., WHITE))
                                            })
                                            .on_click(cx.listener(move |v, _, w, cx| {
                                                v.color.update(cx, |field, cx| {
                                                    field.set_value(format!("#{color:06X}"), w, cx)
                                                });
                                                v.save(|p| p.accent = color, cx);
                                            }))
                                    }),
                                ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(9.))
                                    .child(
                                        div()
                                            .text_size(px(12.))
                                            .text_color(rgb(theme.muted))
                                            .child("自定义颜色"),
                                    )
                                    .child(
                                        div()
                                            .w(px(112.))
                                            .h(px(30.))
                                            .border_1()
                                            .border_color(rgb(theme.line))
                                            .rounded(px(CONTROL_RADIUS))
                                            .px(px(7.))
                                            .child(gpui_base::Input::new(&self.color)),
                                    )
                                    .child(
                                        button(theme, "apply-accent", "应用", Icon::Check, false)
                                            .on_click(cx.listener(|v, _, _, cx| v.apply_hex(cx))),
                                    ),
                            ),
                    )
                    .child(
                        section().child(label("电脑接收目录")).child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(12.))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_color(rgb(theme.muted))
                                        .child(prefs.computer.display().to_string()),
                                )
                                .child(
                                    button(theme, "main-save-dir", "选择目录", Icon::Folder, false)
                                        .on_click(cx.listener(|v, _, _, cx| v.pick_directory(cx))),
                                ),
                        ),
                    ),
            )
    }
}
