use crate::feedback::Toasts;
use crate::settings::Settings;
use crate::{Desktop, open_device, open_tools, style::*, terminal::Terminal, workspace::Tab};
use droidpilot_device::{AdbDevice, list_devices};
use gpui::{prelude::*, *};
use std::collections::HashMap;
use std::ops::Range;
use std::time::Duration;

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum Page {
    #[default]
    Devices,
    Terminal,
    Settings,
    About,
}

pub struct Manager {
    pub devices: Vec<AdbDevice>,
    device_scroll: UniformListScrollHandle,
    scanning: bool,
    scanned: bool,
    error: Option<String>,
    page: Page,
    settings: Option<Entity<Settings>>,
    choosing_target: bool,
    target: Option<String>,
    terminals: HashMap<Option<String>, Entity<Terminal>>,
    toasts: Toasts,
}

impl Manager {
    pub(crate) fn restored(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.page == Page::Terminal
            && let Some(terminal) = self.terminals.get(&self.target)
        {
            w.focus(&terminal.read(cx).focus.clone(), cx);
        }
        self.scan(cx);
    }

    pub(crate) fn tray_error(&self, err: anyhow::Error, cx: &mut App) {
        self.toasts.show(format!("系统托盘不可用 · {err}"), cx);
    }

    pub(crate) fn stop_automation(
        &self,
        target: WindowHandle<crate::mirror::Mirror>,
        cx: &mut Context<Self>,
    ) {
        let _ = target.update(cx, |view, w, cx| view.finish_automation(w, cx));
    }
    pub fn open_terminal(
        &mut self,
        target: Option<String>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.target = target.clone();
        self.page = Page::Terminal;
        self.choosing_target = false;
        let terminal = self
            .terminals
            .entry(target.clone())
            .or_insert_with(|| cx.new(|cx| Terminal::new(target, w, cx)));
        w.focus(&terminal.read(cx).focus.clone(), cx);
        cx.notify();
    }

    pub fn open_settings(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.settings
            .get_or_insert_with(|| cx.new(|cx| Settings::new(w, self.toasts.clone(), cx)));
        self.choosing_target = false;
        self.page = Page::Settings;
        cx.notify();
    }

    fn navigation(&self, page: Page, cx: &mut Context<Self>) -> Stateful<Div> {
        let theme = Palette::get(cx);
        let active = self.page == page;
        let (id, label, symbol) = match page {
            Page::Devices => ("main-manager", "设备管理", Icon::Devices),
            Page::Terminal => ("main-terminal", "终端", Icon::Terminal),
            Page::Settings => ("main-settings", "设置", Icon::Settings),
            Page::About => ("main-about", "关于", Icon::Info),
        };
        let fg = if active { theme.accent } else { theme.muted };
        div()
            .id(id)
            .debug_selector(move || id.to_owned())
            .flex()
            .items_center()
            .gap(px(6.))
            .h(px(32.))
            .px(px(11.))
            .rounded(px(CONTROL_RADIUS))
            .text_color(rgb(fg))
            .text_size(px(12.))
            .font_weight(FontWeight::SEMIBOLD)
            .when(active, |d| d.bg(rgb(theme.tint)))
            .cursor_pointer()
            .hover(move |s| s.bg(rgb(theme.tint)))
            .child(icon(symbol, 15., fg))
            .child(label)
            .on_click(cx.listener(move |v, _, w, cx| match page {
                Page::Terminal => v.open_terminal(v.target.clone(), w, cx),
                Page::Settings => v.open_settings(w, cx),
                Page::Devices | Page::About => {
                    v.page = page;
                    v.choosing_target = false;
                    cx.notify();
                }
            }))
    }

    pub fn new(cx: &mut Context<Self>) -> Self {
        let mut manager = Self::empty(cx);
        manager.scan(cx);
        cx.spawn(async move |view, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(3)).await;
                if view
                    .update(cx, |manager, cx| {
                        if cx.global::<Desktop>().hidden_manager.is_none() {
                            manager.scan(cx);
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        manager
    }

    fn empty(cx: &mut Context<Self>) -> Self {
        let updater = cx.global::<Desktop>().updater.clone();
        cx.observe(&updater, |v: &mut Self, _, cx| {
            if v.page == Page::About {
                cx.notify();
            }
        })
        .detach();
        Self {
            devices: Vec::new(),
            device_scroll: Default::default(),
            scanning: false,
            scanned: false,
            error: None,
            page: Page::Devices,
            settings: None,
            choosing_target: false,
            target: None,
            terminals: HashMap::new(),
            toasts: updater.read(cx).toasts.clone(),
        }
    }

    fn scan(&mut self, cx: &mut Context<Self>) {
        if self.scanning {
            return;
        }
        self.scanning = true;
        let result = cx.background_executor().spawn(async { list_devices() });
        cx.spawn(async move |view, cx| {
            let result = result.await;
            let _ = view.update(cx, |manager, cx| {
                manager.scanning = false;
                let first_scan = !manager.scanned;
                manager.scanned = true;
                match result {
                    Ok(mut devices) => {
                        // Keep a disconnected open window reachable under its original serial.
                        for known in &manager.devices {
                            if cx.global::<Desktop>().devices.contains_key(&known.serial)
                                && !devices.iter().any(|row| row.serial == known.serial)
                            {
                                let mut offline = known.clone();
                                offline.status = "offline".into();
                                devices.push(offline);
                            }
                        }
                        devices.sort_by(|a, b| a.model.cmp(&b.model).then(a.serial.cmp(&b.serial)));
                        if !first_scan && devices == manager.devices && manager.error.is_none() {
                            return;
                        }
                        manager.devices = devices;
                        manager.error = None;
                    }
                    Err(error) => {
                        if manager.error.as_ref() == Some(&error) {
                            return;
                        }
                        manager.error = Some(error);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn open(&mut self, device: AdbDevice, window: &Window, cx: &mut Context<Self>) {
        if let Err(err) = open_device(device, window, cx) {
            self.toasts.show(err.to_string(), cx);
        }
        cx.notify();
    }

    fn row(&self, device: &AdbDevice, compact: bool, cx: &mut Context<Self>) -> Div {
        let theme = Palette::get(cx);
        let opened = cx.global::<Desktop>().devices.contains_key(&device.serial);
        let mirror = cx.global::<Desktop>().devices.get(&device.serial).copied();
        let automation = mirror.and_then(|window| window.read(cx).ok()?.automation_status());
        let ready = device.status == "device";
        let (status, color) = match device.status.as_str() {
            "device" if opened => ("已打开", theme.accent),
            "device" => ("在线", theme.accent),
            "unauthorized" => ("待授权", theme.muted),
            "offline" => ("离线", theme.muted),
            _ => (device.status.as_str(), theme.muted),
        };
        let child = device.clone();
        let serial = device.serial.clone();
        let model: SharedString = device
            .model
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("Android 设备")
            .to_owned()
            .into();
        let row_button = |id: String, label: &'static str, glyph, primary| {
            let id = SharedString::from(id);
            if compact {
                square_button(id, label, 32.)
                    .cursor_pointer()
                    .bg(rgb(if primary {
                        theme.primary
                    } else {
                        theme.surface
                    }))
                    .border_1()
                    .border_color(rgb(theme.line))
                    .tooltip(move |_, cx| hint(label.into(), None, cx))
                    .child(icon(
                        glyph,
                        16.,
                        if primary { theme.on_primary } else { theme.ink },
                    ))
            } else {
                button(theme, id, label, glyph, primary)
            }
        };
        let action = if ready || opened {
            row_button(
                format!("open-{}", device.serial),
                if opened {
                    "定位窗口"
                } else {
                    "打开投屏"
                },
                Icon::Open,
                !opened,
            )
            .on_click(cx.listener(move |this, _, window, cx| this.open(child.clone(), window, cx)))
            .into_any_element()
        } else {
            div()
                .w(px(88.))
                .text_center()
                .text_size(px(11.))
                .text_color(rgb(theme.muted))
                .child(if device.status == "unauthorized" {
                    "请在设备上授权"
                } else {
                    "等待设备连接"
                })
                .into_any_element()
        };
        div()
            .w_full()
            .h(px(78.))
            .flex()
            .items_center()
            .gap(px(9.))
            .px(px(12.))
            .border_b_1()
            .border_color(rgb(theme.line))
            .bg(rgb(theme.surface))
            .child(
                div()
                    .size(px(44.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(CONTROL_RADIUS))
                    .bg(rgb(if ready { theme.tint } else { theme.paper }))
                    .child(icon(
                        Icon::Phone,
                        25.,
                        if ready { theme.accent } else { theme.muted },
                    )),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(
                        div()
                            .id(SharedString::from(format!("model-{serial}")))
                            .aria_label(model.clone())
                            .tooltip({
                                let model = model.clone();
                                move |_, cx| hint(model.clone(), None, cx)
                            })
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(px(15.))
                            .child(model),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(5.))
                            .text_size(px(11.))
                            .text_color(rgb(theme.muted))
                            .child(crate::device_id::serial_label(
                                &device.serial,
                                &device.serial,
                                theme,
                            ))
                            .child(div().flex_none().child(transport(device))),
                    )
                    .when_some(automation.clone(), |details, progress| {
                        details.child(
                            div()
                                .truncate()
                                .text_size(px(11.))
                                .text_color(rgb(theme.accent))
                                .child(progress),
                        )
                    }),
            )
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .text_size(px(11.))
                    .text_color(rgb(color))
                    .child(dot(color))
                    .child(status.to_owned()),
            )
            .when_some(mirror.filter(|_| automation.is_some()), |row, target| {
                row.child(
                    square_button(
                        SharedString::from(format!("stop-{}", device.serial)),
                        "停止此设备的自动操作",
                        30.,
                    )
                    .child(icon(Icon::Stop, 14., theme.accent))
                    .bg(rgb(theme.tint))
                    .cursor_pointer()
                    .on_click(cx.listener(move |manager, _, _, cx| {
                        manager.stop_automation(target, cx);
                    })),
                )
            })
            .when(ready, |row| {
                row.child(
                    row_button(format!("files-{serial}"), "文件", Icon::Folder, false).on_click(
                        cx.listener(move |v, _, w, cx| {
                            if let Err(e) = open_tools(&serial, Tab::Files, w, cx) {
                                v.toasts.show(e.to_string(), cx);
                            }
                        }),
                    ),
                )
            })
            .child(action)
    }
}

fn transport(device: &AdbDevice) -> &'static str {
    if device.serial.starts_with("emulator-") {
        "模拟器"
    } else if !device.usb
        && (device.serial.contains("._adb")
            || device
                .serial
                .rsplit_once(':')
                .is_some_and(|(_, p)| p.parse::<u16>().is_ok()))
    {
        "无线"
    } else {
        "USB"
    }
}

impl Manager {
    fn content(&self, compact: bool, cx: &mut Context<Self>) -> Div {
        let theme = Palette::get(cx);
        let opened = &cx.global::<Desktop>().devices;
        let open_count = opened.len();
        let online = self.devices.iter().filter(|d| d.status == "device").count();
        let multiple_unopened = self
            .devices
            .iter()
            .filter(|d| d.status == "device" && !opened.contains_key(&d.serial))
            .nth(1)
            .is_some();
        let summary = format!("{online} 个在线连接   ·   {open_count} 个投屏窗口");
        let empty = if !self.scanned {
            "正在查找 Android 设备…"
        } else if self.error.is_some() {
            "暂时无法读取设备列表"
        } else {
            "还没有连接的设备"
        };

        let root = div()
            .size_full()
            .flex()
            .flex_col()
            .font_family(typeface())
            .bg(rgb(theme.paper))
            .text_color(rgb(theme.ink))
            .child(
                div()
                    .flex_none()
                    .h(px(57.))
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px(px(24.))
                    .bg(rgb(theme.surface))
                    .border_b_1()
                    .border_color(rgb(theme.line))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .child(
                                div()
                                    .size(px(30.))
                                    .rounded(px(CONTROL_RADIUS))
                                    .bg(rgb(theme.primary))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(icon(Icon::Phone, 21., theme.on_primary)),
                            )
                            .when(!compact, |brand| {
                                brand.child(
                                    div()
                                        .text_size(px(18.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child("DroidPilot"),
                                )
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(3.))
                            .child(self.navigation(Page::Devices, cx))
                            .child(self.navigation(Page::Terminal, cx))
                            .child(self.navigation(Page::Settings, cx))
                            .child(self.navigation(Page::About, cx)),
                    )
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(rgb(theme.muted))
                            .flex()
                            .items_center()
                            .gap(px(7.))
                            .child(dot(if self.error.is_some() {
                                theme.muted
                            } else {
                                theme.accent
                            }))
                            .when(!compact, |status| {
                                status.child(if self.error.is_some() {
                                    "ADB 异常"
                                } else if !self.scanned {
                                    "正在检测 ADB"
                                } else {
                                    "ADB 就绪"
                                })
                            })
                            .child(
                                square_button("manager-tray", "收起到托盘", 32.)
                                    .cursor_pointer()
                                    .tooltip(|_, cx| hint("收起到托盘".into(), None, cx))
                                    .hover(move |s| s.bg(rgb(theme.tint)))
                                    .child(icon(Icon::Tray, 17., theme.ink))
                                    .on_click(cx.listener(|_, _, w, cx| crate::tray::hide(w, cx))),
                            ),
                    ),
            );
        if self.page == Page::About {
            return root.child(self.about(cx));
        }
        if self.page == Page::Settings {
            return root.child(
                div()
                    .flex_1()
                    .min_h_0()
                    .child(self.settings.as_ref().unwrap().clone()),
            );
        }
        if self.page == Page::Terminal {
            let choices = std::iter::once((None, "本机".to_owned())).chain(
                self.devices
                    .iter()
                    .filter(|d| d.status == "device")
                    .map(|d| {
                        (
                            Some(d.serial.clone()),
                            format!("{} · {}", d.model.as_deref().unwrap_or("Android"), d.serial),
                        )
                    }),
            );
            let picker = div()
                .flex_none()
                .flex()
                .items_center()
                .px(px(15.))
                .gap(px(9.))
                .h(px(41.))
                .border_b_1()
                .border_color(rgb(theme.line))
                .bg(rgb(theme.paper))
                .child(
                    div()
                        .text_color(rgb(theme.muted))
                        .text_size(px(12.))
                        .child("默认目标"),
                )
                .child(
                    div()
                        .id("terminal-target")
                        .cursor_pointer()
                        .rounded(px(CONTROL_RADIUS))
                        .bg(rgb(theme.surface))
                        .border_1()
                        .border_color(rgb(theme.line))
                        .px(px(9.))
                        .py(px(3.))
                        .text_size(px(12.))
                        .text_color(rgb(theme.accent))
                        .child(format!("{}  ▾", self.target.as_deref().unwrap_or("本机")))
                        .on_click(cx.listener(|v, _, _, cx| {
                            v.choosing_target = !v.choosing_target;
                            cx.notify();
                        })),
                );
            return root
                .child(picker)
                .when(self.choosing_target, |d| {
                    d.child(
                        div()
                            .id("main-target-options")
                            .max_h(px(132.))
                            .overflow_y_scroll()
                            .bg(rgb(theme.surface))
                            .px(px(15.))
                            .children(choices.map(|(target, label)| {
                                div()
                                    .id(SharedString::from(format!("target-{label}")))
                                    .cursor_pointer()
                                    .px(px(7.))
                                    .py(px(5.))
                                    .text_size(px(12.))
                                    .hover(move |s| s.bg(rgb(theme.tint)))
                                    .child(label)
                                    .on_click(cx.listener(move |v, _, w, cx| {
                                        v.open_terminal(target.clone(), w, cx)
                                    }))
                            })),
                    )
                })
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .child(self.terminals[&self.target].clone()),
                );
        }
        root.child(
            div()
                .px(px(24.))
                .py(px(20.))
                .flex_none()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(5.))
                        .child(
                            div()
                                .text_size(px(25.))
                                .font_weight(FontWeight::BOLD)
                                .child("设备管理"),
                        )
                        .child(
                            div()
                                .text_size(px(12.))
                                .text_color(rgb(theme.muted))
                                .child(summary),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .when(multiple_unopened, |row| {
                            row.child(
                                button(theme, "open-all", "全部打开", Icon::Devices, true)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        let opened = &cx.global::<Desktop>().devices;
                                        let remaining: Vec<_> = this
                                            .devices
                                            .iter()
                                            .filter(|d| {
                                                d.status == "device"
                                                    && !opened.contains_key(&d.serial)
                                            })
                                            .cloned()
                                            .collect();
                                        for device in remaining {
                                            this.open(device, window, cx);
                                        }
                                    })),
                            )
                        })
                        .child(
                            button(theme, "refresh", "刷新", Icon::Refresh, false)
                                .on_click(cx.listener(|this, _, _, cx| this.scan(cx))),
                        ),
                ),
        )
        .child(
            div()
                .mx(px(24.))
                .mb(px(21.))
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .border_1()
                .border_color(rgb(theme.line))
                .rounded(px(CONTROL_RADIUS))
                .bg(rgb(theme.surface))
                .overflow_hidden()
                .child(
                    div()
                        .h(px(35.))
                        .px(px(16.))
                        .flex_none()
                        .flex()
                        .items_center()
                        .text_size(px(11.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(theme.muted))
                        .bg(rgb(theme.paper))
                        .child("设备列表"),
                )
                .when_some(self.error.clone(), |list, e| {
                    list.child(
                        div()
                            .px(px(16.))
                            .py(px(8.))
                            .bg(rgb(theme.tint))
                            .text_size(px(12.))
                            .child(e),
                    )
                })
                .when(self.devices.is_empty(), |list| {
                    list.child(
                        div()
                            .flex_1()
                            .flex()
                            .flex_col()
                            .items_center()
                            .justify_center()
                            .gap(px(10.))
                            .p(px(14.))
                            .child(icon(Icon::Devices, 34., theme.muted))
                            .child(div().font_weight(FontWeight::SEMIBOLD).child(empty))
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(rgb(theme.muted))
                                    .text_center()
                                    .child("连接 USB 并允许调试，或使用 ADB 连接无线设备。"),
                            ),
                    )
                })
                .when(!self.devices.is_empty(), |list| {
                    list.child(
                        div()
                            .relative()
                            .flex_1()
                            .min_h_0()
                            .child(
                                uniform_list(
                                    "device-list",
                                    self.devices.len(),
                                    cx.processor(move |v, range: Range<usize>, _, cx| {
                                        range.map(|ix| v.row(&v.devices[ix], compact, cx)).collect()
                                    }),
                                )
                                .size_full()
                                .track_scroll(&self.device_scroll),
                            )
                            .child(tool_scrollbar(
                                &self.device_scroll.0.borrow().base_handle,
                                theme,
                            )),
                    )
                }),
        )
    }
}

impl Manager {
    fn about(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let theme = Palette::get(cx);
        let updater = cx.global::<Desktop>().updater.clone();
        let phase = updater.read(cx).phase;
        let busy = phase != crate::updater::Phase::Idle;
        div()
            .id("about-page")
            .size_full()
            .min_h_0()
            .overflow_y_scroll()
            .p(px(24.))
            .child(
                div()
                    .max_w(px(650.))
                    .flex()
                    .flex_col()
                    .gap(px(16.))
                    .child(
                        div()
                            .text_size(px(25.))
                            .font_weight(FontWeight::BOLD)
                            .child("关于 DroidPilot"),
                    )
                    .child(
                        div()
                            .text_size(px(13.))
                            .text_color(rgb(theme.muted))
                            .child("Android 设备管理、投屏控制与文件传输。"),
                    )
                    .child(
                        div()
                            .rounded(px(CONTROL_RADIUS))
                            .border_1()
                            .border_color(rgb(theme.line))
                            .bg(rgb(theme.surface))
                            .p(px(16.))
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(12.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap(px(6.))
                                    .child(
                                        div()
                                            .text_size(px(16.))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(format!(
                                                "当前版本 v{}",
                                                crate::updater::VERSION
                                            )),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(12.))
                                            .text_color(rgb(theme.muted))
                                            .child("检查到新版本后将自动下载、安装并重启。"),
                                    ),
                            )
                            .child(
                                button(theme, "app-update", phase.label(), Icon::Refresh, true)
                                    .debug_selector(|| "app-update".into())
                                    .when(busy, |b| b.opacity(0.65).cursor_default())
                                    .when(!busy, |b| {
                                        b.on_click(move |_, _, cx| {
                                            updater.update(cx, |v, cx| v.start(cx));
                                        })
                                    }),
                            ),
                    ),
            )
    }
}

impl Render for Manager {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.content(w.viewport_size().width < px(700.), cx)
            .relative()
            .child(self.toasts.clone())
    }
}

#[cfg(all(test, feature = "window-tests"))]
mod tests {
    use super::{AdbDevice, Manager};
    use gpui::{ScrollDelta, ScrollEvent, ScrollStrategy, TestAppContext, point, px};

    #[gpui::test]
    fn about_reuses_the_same_update_button_during_a_download(cx: &mut TestAppContext) {
        use crate::{Desktop, updater::Phase};
        use gpui::Modifiers;
        let temp = tempfile::tempdir().unwrap();
        cx.update(|app| {
            crate::initialize_at(app, Default::default(), temp.path().join("prefs.json"))
        });
        let (manager, ui) = cx.add_window_view(|_, cx| Manager::empty(cx));
        let click = |ui: &mut gpui::VisualTestContext, id| {
            ui.update(|w, app| w.draw(app).clear(app));
            let bounds = ui.debug_bounds(id).expect(id);
            ui.simulate_click(bounds.center(), Modifiers::default());
            ui.run_until_parked();
        };
        click(ui, "main-about");
        ui.update(|w, app| {
            w.draw(app).clear(app);
            let updater = app.global::<Desktop>().updater.clone();
            updater.update(app, |v, cx| {
                v.phase = Phase::Downloading(33);
                cx.notify();
            });
        });
        click(ui, "app-update");
        click(ui, "main-manager");
        click(ui, "main-about");
        manager.read_with(ui, |v, app| {
            assert!(v.page == super::Page::About);
            assert_eq!(
                app.global::<Desktop>().updater.read(app).phase,
                Phase::Downloading(33)
            );
        });
    }

    #[gpui::test]
    fn large_device_list_scrolls_and_keeps_its_offset(cx: &mut TestAppContext) {
        let temp = tempfile::tempdir().unwrap();
        cx.update(|app| {
            crate::initialize_at(app, Default::default(), temp.path().join("prefs.json"))
        });
        let (manager, ui) = cx.add_window_view(|_, cx| Manager::empty(cx));
        ui.run_until_parked();
        manager.update(ui, |v, cx| {
            v.devices = (1..=150)
                .map(|i| AdbDevice {
                    model: Some(format!("Android 长名称的设备 {i}")),
                    serial: format!("192.168.100.{i}:5555"),
                    status: "device".into(),
                    usb: false,
                })
                .collect();
            cx.notify();
        });
        ui.update(|w, cx| w.draw(cx).clear(cx));
        let scroll = manager.read_with(ui, |v, _| v.device_scroll.0.borrow().base_handle.clone());
        assert!(scroll.max_offset().y > px(1000.));
        ui.simulate_event(ScrollEvent {
            position: scroll.bounds().center(),
            delta: ScrollDelta::Pixels(point(px(0.), px(-420.))),
            ..Default::default()
        });
        ui.run_until_parked();
        ui.update(|w, cx| w.draw(cx).clear(cx));
        let offset = scroll.offset().y;
        assert!(offset < px(0.));
        manager.update(ui, |v, cx| {
            v.devices.last_mut().unwrap().status = "offline".into();
            cx.notify();
        });
        ui.update(|w, cx| w.draw(cx).clear(cx));
        assert_eq!(scroll.offset().y, offset);
        manager.update(ui, |v, cx| {
            v.device_scroll.scroll_to_item(149, ScrollStrategy::Nearest);
            cx.notify();
        });
        ui.update(|w, cx| w.draw(cx).clear(cx));
        assert!(scroll.offset().y < offset);
    }
}
