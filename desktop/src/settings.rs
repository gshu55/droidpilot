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
        let hex = accent_text(prefs.accent_override());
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
            self.save(|p| p.set_accent(Some(color)), cx);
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

fn accent_text(color: Option<u32>) -> String {
    color.map(|c| format!("#{c:06X}")).unwrap_or_default()
}

impl Render for Settings {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Palette::get(cx);
        let prefs = &cx.global::<Desktop>().preferences;
        let mode = prefs.mode;
        let accent = prefs.accent_override();
        let folder = SharedString::from(prefs.computer.display().to_string());
        let compact = w.viewport_size().width < px(700.);
        // Keep the controls above the notice even at the minimum height. Base this on
        // the viewport alone so showing or dismissing a message never moves the rows.
        let short = w.viewport_size().height < px(490.);
        let show_heading = w.viewport_size().height >= px(400.);
        let inset = if compact { 16. } else { 24. };
        let row = |label: &'static str| {
            div()
                .flex()
                .items_center()
                .justify_between()
                .min_h(px(if short { 48. } else { 64. }))
                .gap(px(12.))
                .child(
                    div()
                        .text_size(px(14.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(label),
                )
        };
        let modes = segments(theme)
            .bg(alpha(theme.ink, 0.07))
            .border_color(theme.divider())
            .shadow_none()
            .children(
                [
                    (Mode::System, "跟随系统", Icon::Computer),
                    (Mode::Light, "浅色", Icon::Sun),
                    (Mode::Dark, "暗色", Icon::Moon),
                ]
                .into_iter()
                .map(|(choice, name, glyph)| {
                    segment(theme, name, name, glyph, mode == choice)
                        .on_click(cx.listener(move |v, _, _, cx| v.save(|p| p.mode = choice, cx)))
                }),
            );
        let swatches = div().flex().items_center().gap(px(10.)).children(
            [
                (None, "默认"),
                (Some(0x394457), "石墨"),
                (Some(0x6352b9), "靛紫"),
                (Some(0x007887), "青蓝"),
                (Some(0xad432e), "陶红"),
            ]
            .into_iter()
            .map(|(color, name)| {
                let selected = color == accent;
                let fill = color.unwrap_or_else(|| default_accent(theme.dark));
                square_button(name, name, 30.)
                    .debug_selector(move || name.into())
                    .aria_toggled(selected.into())
                    .tooltip(move |_, cx| hint(name.into(), None, cx))
                    .rounded_full()
                    .border_2()
                    .border_color(if selected {
                        rgb(theme.ink).into()
                    } else {
                        theme.divider()
                    })
                    .bg(rgb(fill))
                    .cursor_pointer()
                    .hover(move |s| s.border_color(rgb(theme.ink)))
                    .when(selected, |d| {
                        d.child(icon(Icon::Check, 16., theme.on_primary))
                    })
                    .on_click(cx.listener(move |v, _, w, cx| {
                        v.color
                            .update(cx, |field, cx| field.set_value(accent_text(color), w, cx));
                        v.save(|p| p.set_accent(color), cx);
                    }))
            }),
        );
        let custom = div()
            .flex()
            .items_center()
            .gap(px(10.))
            .child(
                div()
                    .debug_selector(|| "accent-field".into())
                    .w(px(120.))
                    .h(px(34.))
                    .border_1()
                    .border_color(theme.divider())
                    .bg(rgb(theme.surface))
                    .rounded(px(CONTROL_RADIUS))
                    .px(px(7.))
                    .flex()
                    .items_center()
                    .child(gpui_base::Input::new(&self.color)),
            )
            .child(
                button(theme, "apply-accent", "应用", Icon::Check, false)
                    .debug_selector(|| "apply-accent".into())
                    .on_click(cx.listener(|v, _, _, cx| v.apply_hex(cx))),
            );
        div()
            .size_full()
            .flex()
            .flex_col()
            .text_size(px(13.))
            .when(show_heading, |page| {
                page.child(
                    div()
                        .flex_none()
                        .flex()
                        .items_center()
                        .mt(px(if compact { 6. } else { 11. }))
                        .h(px(42.))
                        .px(px(inset))
                        .text_size(px(25.))
                        .font_weight(FontWeight::BOLD)
                        .child("设置"),
                )
            })
            .child(
                div()
                    .id("settings-body")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px(px(inset))
                    .when(show_heading, |body| body.pt(px(14.)))
                    .pb(px(inset))
                    .flex()
                    .flex_col()
                    .gap(px(if short { 8. } else { 16. }))
                    .child(
                        theme
                            .panel()
                            .flex_none()
                            .px(px(18.))
                            .child(row("外观模式").child(modes))
                            .child(
                                row("主题色")
                                    .border_y_1()
                                    .border_color(theme.divider())
                                    .child(swatches),
                            )
                            .child(row("自定义颜色").child(custom)),
                    )
                    .child(
                        theme
                            .panel()
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap(px(12.))
                            .px(px(18.))
                            .py(px(if short { 6. } else { 18. }))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .when(short, |d| d.items_center().gap(px(12.)))
                                    .when(!short, |d| d.flex_col().gap(px(5.)))
                                    .child(
                                        div()
                                            .flex_none()
                                            .text_size(px(14.))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child("电脑接收目录"),
                                    )
                                    .child(
                                        div()
                                            .id("receive-path")
                                            .truncate()
                                            .text_color(rgb(theme.muted))
                                            .child(folder.clone())
                                            .tooltip(move |_, cx| hint(folder.clone(), None, cx)),
                                    ),
                            )
                            .child(
                                button(theme, "main-save-dir", "选择目录", Icon::Folder, false)
                                    .debug_selector(|| "receive-folder".into())
                                    .on_click(cx.listener(|v, _, _, cx| v.pick_directory(cx))),
                            ),
                    ),
            )
    }
}
