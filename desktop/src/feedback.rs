use crate::style::{Icon, PANEL_RADIUS, Palette, button, square_button, typeface};
use gpui::{prelude::*, *};
use std::time::Duration;

/// One instance per window, shared with its child views.
#[derive(Clone)]
pub struct Toasts(Entity<ToastView>);

#[derive(Default)]
struct ToastView {
    message: Option<SharedString>,
    timer: Option<Task<()>>,
}

impl Toasts {
    pub fn new(cx: &mut App) -> Self {
        Self(cx.new(|_| ToastView::default()))
    }

    /// Mount once per window, outside the current page and any scrollable content.
    pub fn overlay(&self) -> Div {
        div()
            .absolute()
            .bottom(px(12.))
            .right(px(12.))
            .left(px(12.))
            .child(self.0.clone())
    }

    pub fn show(&self, message: impl Into<SharedString>, cx: &mut App) {
        self.0.update(cx, |v, cx| {
            v.message = Some(message.into());
            v.timer = Some(cx.spawn(async |view, cx| {
                cx.background_executor().timer(Duration::from_secs(4)).await;
                let _ = view.update(cx, |v, cx| {
                    v.message = None;
                    cx.notify();
                });
            }));
            cx.notify();
        });
    }

    #[cfg(all(test, feature = "window-tests"))]
    pub(crate) fn message(&self, cx: &App) -> Option<SharedString> {
        self.0.read(cx).message.clone()
    }
}

impl Render for ToastView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Palette::get(cx);
        div()
            .flex()
            .justify_end()
            .when_some(self.message.clone(), |layer, message| {
                layer.child(
                    gpui_base::Toast::new("notice")
                        .debug_selector(|| "notice-area".into())
                        .occlude()
                        .flex()
                        .items_center()
                        .gap(px(9.))
                        .max_w(px(360.))
                        .min_w_0()
                        .px(px(13.))
                        .py(px(8.))
                        .bg(theme.overlay())
                        .border_1()
                        .border_color(theme.rim())
                        .rounded(px(PANEL_RADIUS))
                        .shadow_md()
                        .font_family(typeface())
                        .text_size(px(12.))
                        .text_color(rgb(theme.ink))
                        .child(div().min_w_0().child(message))
                        .child(
                            square_button("dismiss-notice", "关闭提示", 23.)
                                .debug_selector(|| "dismiss-notice".into())
                                .cursor_pointer()
                                .hover(move |s| s.bg(rgb(theme.tint)))
                                .child(crate::style::icon(Icon::Close, 13., theme.muted))
                                .on_click(cx.listener(|v, _, _, cx| {
                                    v.timer = None;
                                    v.message = None;
                                    cx.stop_propagation();
                                    cx.notify();
                                })),
                        ),
                )
            })
    }
}

pub fn confirm(
    title: &str,
    detail: &str,
    cancel: &'static str,
    accept: &'static str,
    w: &mut Window,
    cx: &mut App,
) -> impl Future<Output = bool> + use<> {
    let answer = w.prompt(
        PromptLevel::Warning,
        title,
        Some(detail),
        &[PromptButton::cancel(cancel), PromptButton::ok(accept)],
        cx,
    );
    async move { answer.await == Ok(1) }
}

pub fn init(cx: &mut App) {
    cx.set_prompt_builder(|_, title, detail, buttons, handle, w, cx| {
        let view = cx.new(|cx| Confirmation {
            title: title.to_owned().into(),
            detail: detail.map(|s| SharedString::from(s.to_owned())),
            buttons: buttons.to_vec(),
            selected: buttons
                .iter()
                .position(PromptButton::is_cancel)
                .unwrap_or(0),
            focus: cx.focus_handle(),
        });
        handle.with_view(view, w, cx)
    });
}

struct Confirmation {
    title: SharedString,
    detail: Option<SharedString>,
    buttons: Vec<PromptButton>,
    selected: usize,
    focus: FocusHandle,
}

impl EventEmitter<PromptResponse> for Confirmation {}
impl Focusable for Confirmation {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Confirmation {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Palette::get(cx);
        div()
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgba(0x00000060))
            .p(px(14.))
            .font_family(typeface())
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|v, e: &KeyDownEvent, w, cx| {
                let n = v.buttons.len();
                match e.keystroke.key.as_str() {
                    "escape" => {
                        if let Some(i) = v.buttons.iter().position(PromptButton::is_cancel) {
                            cx.emit(PromptResponse(i));
                        }
                    }
                    "enter" | "space" if !e.is_held && n > 0 => cx.emit(PromptResponse(v.selected)),
                    "left" | "tab"
                        if n > 0 && (e.keystroke.key == "left" || e.keystroke.modifiers.shift) =>
                    {
                        v.selected = (v.selected + n - 1) % n
                    }
                    "right" | "tab" if n > 0 => v.selected = (v.selected + 1) % n,
                    _ => return,
                }
                w.prevent_default();
                cx.stop_propagation();
                cx.notify();
            }))
            .child(
                div()
                    .id("confirmation")
                    .role(Role::AlertDialog)
                    .aria_label(self.title.clone())
                    .w(px(360.))
                    .max_w_full()
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .p(px(18.))
                    .rounded(px(PANEL_RADIUS))
                    .bg(theme.overlay())
                    .border_1()
                    .border_color(theme.rim())
                    .shadow_lg()
                    .text_color(rgb(theme.ink))
                    .child(
                        div()
                            .text_size(px(16.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(self.title.clone()),
                    )
                    .when_some(self.detail.clone(), |d, s| {
                        d.child(
                            div()
                                .text_size(px(13.))
                                .text_color(rgb(theme.muted))
                                .child(s),
                        )
                    })
                    .child(div().flex().justify_end().gap(px(8.)).children(
                        self.buttons.iter().enumerate().map(|(i, action)| {
                            let glyph = if action.is_cancel() {
                                Icon::Close
                            } else {
                                Icon::Check
                            };
                            button(
                                theme,
                                ("confirm-answer", i),
                                action.label().clone(),
                                glyph,
                                self.selected == i,
                            )
                            .on_click(cx.listener(
                                move |_, _, _, cx| {
                                    cx.stop_propagation();
                                    cx.emit(PromptResponse(i));
                                },
                            ))
                        }),
                    )),
            )
    }
}
