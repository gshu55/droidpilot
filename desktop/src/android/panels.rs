use super::{AndroidManager, Work, control};
use crate::style::*;
use gpui::{prelude::*, *};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Panel {
    Help,
    Log,
}

const HELP: &str = "系统镜像\n可按 API 级别、Google Play、Google APIs 或镜像名称搜索。列表只显示与电脑架构匹配的镜像。点击「下载并使用」会在安装成功后选中镜像，切回「创建」。\n\n导入镜像\n完整目录需包含 source.properties、内核、ramdisk.img、system.img 以及初始化数据（data 目录或 userdata.img）。单独导入 system.img 时，先选中 Android 版本、架构和分区布局兼容的已安装镜像。程序在副本中替换文件。\n\n硬件配置\nAPI 24 及以上或 Google Play 镜像至少需要 6 GiB 内部存储，按需增长。屏幕宽高按像素填写，配合 DPI 调整显示密度。\n\n安装与目录\n先保存目录，再安装 CLI 和运行组件。可输入尚未创建的绝对路径。设备位于数据根目录的 avd 子目录，CLI 缓存位于 cli 子目录。更换目录不会迁移已有文件。Google 下载服务需要网络连接。Windows 使用 WHPX，macOS 使用 Hypervisor.framework，Linux 使用 KVM。\n\n设备管理\n虚拟设备启动后，可在设备管理页投屏、安装应用和传输文件。";

impl AndroidManager {
    pub(super) fn cancel(&mut self, cx: &mut Context<Self>) {
        if let Some((work, job)) = &mut self.busy {
            job.cancel();
            *work = Work::Cancelling;
            cx.notify();
        }
    }

    pub(super) fn open_panel(&mut self, panel: Panel, w: &mut Window, cx: &mut Context<Self>) {
        self.previous_focus = w.focused(cx);
        self.panel = Some(panel);
        self.panel_scroll.set_offset(Point::default());
        w.focus(&self.panel_focus, cx);
        cx.notify();
    }

    pub(super) fn close_panel(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.panel = None;
        if let Some(focus) = self.previous_focus.take() {
            w.focus(&focus, cx);
        } else {
            w.blur(cx);
        }
        cx.notify();
    }

    fn log_text(&self) -> String {
        self.busy
            .as_ref()
            .map(|(_, job)| job.text())
            .unwrap_or_else(|| self.log.clone())
    }

    pub(super) fn popup(&self, panel: Panel, p: Palette, cx: &mut Context<Self>) -> Stateful<Div> {
        let log = panel == Panel::Log;
        let title = if log {
            "操作日志"
        } else {
            "虚拟设备帮助"
        };
        let text = if log {
            self.log_text()
        } else {
            HELP.to_string()
        };
        let can_copy = !text.is_empty();
        let work = self.busy.as_ref().map(|(work, _)| work);
        let canceling = matches!(work, Some(Work::Cancelling));
        div()
            .id("android-popup")
            .debug_selector(|| "android-popup".into())
            .absolute()
            .inset_0()
            .occlude()
            .bg(rgba(0x00000060))
            .flex()
            .items_center()
            .justify_center()
            .p(px(12.))
            .track_focus(&self.panel_focus)
            .on_key_down(cx.listener(|v, e: &KeyDownEvent, w, cx| {
                if e.keystroke.key == "escape" {
                    cx.stop_propagation();
                    v.close_panel(w, cx);
                }
            }))
            .on_click(cx.listener(|v, _, w, cx| v.close_panel(w, cx)))
            .child(
                div()
                    .id("android-dialog")
                    .role(Role::Dialog)
                    .aria_label(title)
                    .occlude()
                    .w_full()
                    .max_w(px(670.))
                    .h_full()
                    .max_h(px(430.))
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .p(px(14.))
                    .bg(p.overlay())
                    .border_1()
                    .border_color(p.rim())
                    .rounded(px(PANEL_RADIUS))
                    .shadow_lg()
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .gap(px(8.))
                            .child(
                                div()
                                    .flex_1()
                                    .text_size(px(16.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(title),
                            )
                            .when(log, |d| {
                                d.when_some(work, |d, work| {
                                    d.child(work.label()).child(
                                        control(
                                            p,
                                            "android-cancel-job",
                                            "取消操作",
                                            false,
                                            !canceling,
                                        )
                                        .on_click(cx.listener(|v, _, _, cx| v.cancel(cx))),
                                    )
                                })
                                .child(
                                    control(p, "android-copy-log", "复制日志", false, can_copy)
                                        .on_click(cx.listener(|v, _, _, cx| {
                                            crate::write_clipboard(
                                                ClipboardItem::new_string(v.log_text()),
                                                cx,
                                            );
                                            v.toasts.show("日志已复制", cx);
                                        })),
                                )
                            })
                            .child(
                                square_button("android-close-panel", "关闭", 30.)
                                    .cursor_pointer()
                                    .debug_selector(|| "android-close-panel".into())
                                    .hover(move |s| s.bg(rgb(p.tint)))
                                    .child(icon(Icon::Close, 14., p.ink))
                                    .on_click(cx.listener(|v, _, w, cx| {
                                        cx.stop_propagation();
                                        v.close_panel(w, cx);
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .min_h_0()
                            .child(
                                div()
                                    .id("android-panel-text")
                                    .size_full()
                                    .overflow_y_scroll()
                                    .track_scroll(&self.panel_scroll)
                                    .pr(px(12.))
                                    .text_size(px(if log { 12. } else { 13. }))
                                    .line_height(px(20.))
                                    .child(if can_copy {
                                        text
                                    } else if work.is_some() {
                                        "正在等待命令输出…".into()
                                    } else {
                                        "暂无操作日志".into()
                                    }),
                            )
                            .child(tool_scrollbar(&self.panel_scroll, p)),
                    ),
            )
    }
}
