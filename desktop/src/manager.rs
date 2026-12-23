use crate::feedback::Toasts;
use crate::settings::Settings;
use crate::{
    Desktop, open_device, open_tools, style::*, terminal::Terminal, titlebar, workspace::Tab,
};
use droidpilot_device::{AdbDevice, list_devices};
use gpui::{prelude::*, *};
use std::collections::HashMap;
use std::ops::Range;
use std::time::Duration;

const DEVICE_ROW_HEIGHT: f32 = 84.;

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum Page {
    #[default]
    Devices,
    VirtualDevices,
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
    android: Option<Entity<crate::android::AndroidManager>>,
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

    pub(crate) fn open_android(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.android.is_none() {
            let android =
                cx.new(|cx| crate::android::AndroidManager::new(w, self.toasts.clone(), cx));
            cx.subscribe(&android, |v, _, _: &crate::android::Back, cx| {
                v.page = Page::Devices;
                cx.notify();
            })
            .detach();
            self.android = Some(android);
        }
        self.choosing_target = false;
        self.page = Page::VirtualDevices;
        cx.notify();
    }

    #[cfg(all(test, feature = "window-tests", target_os = "windows"))]
    pub(crate) fn android_view(&self) -> Entity<crate::android::AndroidManager> {
        self.android.as_ref().unwrap().clone()
    }

    fn navigation(&self, page: Page, cx: &mut Context<Self>) -> Stateful<Div> {
        let theme = Palette::get(cx);
        let active =
            self.page == page || (page == Page::Devices && self.page == Page::VirtualDevices);
        let (id, label, symbol) = match page {
            Page::Devices => ("main-manager", "设备管理", Icon::Devices),
            Page::VirtualDevices => ("main-avds", "虚拟设备", Icon::Phone),
            Page::Terminal => ("main-terminal", "终端", Icon::Terminal),
            Page::Settings => ("main-settings", "设置", Icon::Settings),
            Page::About => ("main-about", "关于", Icon::Info),
        };
        segment(theme, id, label, symbol, active).on_click(cx.listener(
            move |v, _, w, cx| match page {
                Page::Terminal => v.open_terminal(v.target.clone(), w, cx),
                Page::Settings => v.open_settings(w, cx),
                Page::VirtualDevices => v.open_android(w, cx),
                Page::Devices | Page::About => {
                    v.page = page;
                    v.choosing_target = false;
                    cx.notify();
                }
            },
        ))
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
        cx.observe(&updater, |v: &mut Self, updater, cx| {
            let update = updater.read(cx);
            if update.required() {
                v.page = Page::About;
            } else if v.page != Page::About && update.phase == crate::updater::Phase::Available {
                v.toasts.show("有可用更新，请在「关于」中查看", cx);
            }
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
            android: None,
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

    fn row(&self, index: usize, compact: bool, cx: &mut Context<Self>) -> Div {
        let device = &self.devices[index];
        let theme = Palette::get(cx);
        let opened = cx.global::<Desktop>().devices.contains_key(&device.serial);
        let mirror = cx.global::<Desktop>().devices.get(&device.serial).copied();
        let automation = mirror.and_then(|window| window.read(cx).ok()?.automation_status());
        let ready = device.status == "device";
        let (status, color) = match device.status.as_str() {
            "device" if opened => ("已打开", theme.accent),
            "device" => ("在线", theme.success()),
            "unauthorized" => ("待授权", theme.warning()),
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
                action_button(theme, id, label, primary)
                    .size(px(34.))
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
                .flex_none()
                .w(px(if compact { 88. } else { 187. }))
                .text_center()
                .text_size(px(12.))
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
            .h(px(DEVICE_ROW_HEIGHT))
            .relative()
            .flex()
            .items_center()
            .gap(px(if compact { 9. } else { 12. }))
            .px(px(if compact { 14. } else { 20. }))
            .when(index > 0, |row| {
                row.child(
                    div()
                        .absolute()
                        .top_0()
                        .left(px(if compact { 67. } else { 78. }))
                        .right(px(18.))
                        .h(px(1.))
                        .bg(theme.divider()),
                )
            })
            .child(
                div()
                    .size(px(if compact { 44. } else { 46. }))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(15.))
                    .border_1()
                    .border_color(theme.rim())
                    .bg(alpha(
                        if ready { theme.primary } else { theme.muted },
                        if theme.dark { 0.23 } else { 0.10 },
                    ))
                    .child(icon(
                        Icon::Phone,
                        26.,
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
                            .text_size(px(16.))
                            .child(model),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(7.))
                            .text_size(px(12.))
                            .text_color(rgb(theme.muted))
                            .child(div().flex_none().child(transport(device)))
                            .child(div().flex_none().child("·"))
                            .child(
                                crate::device_id::serial_label(
                                    &device.serial,
                                    &device.serial,
                                    theme,
                                )
                                .text_color(rgb(theme.muted))
                                .text_size(px(12.)),
                            ),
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
                    .text_size(px(12.))
                    .font_weight(FontWeight::MEDIUM)
                    .mr(px(if compact { 0. } else { 10. }))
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
    fn content(&self, w: &mut Window, cx: &mut Context<Self>) -> Div {
        let viewport = w.viewport_size();
        let theme = Palette::get(cx);
        let compact = viewport.width < px(700.);
        let narrow = viewport.width < px(660.);
        let required = cx.global::<Desktop>().updater.read(cx).required();
        let navigation = |page, cx: &mut Context<Self>| {
            self.navigation(page, cx)
                .when(narrow, |b| b.px(px(5.)).gap(px(4.)))
        };
        let short = viewport.height < px(410.);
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

        let inset = if compact { 16. } else { 24. };
        let (adb_status, adb_color) = if self.error.is_some() {
            ("ADB 异常", theme.warning())
        } else if !self.scanned {
            ("正在检测 ADB", theme.muted)
        } else {
            ("ADB 就绪", theme.success())
        };
        let root = div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .font_family(typeface())
            .bg(theme.backdrop())
            .text_color(rgb(theme.ink))
            .child(theme.reflections())
            .child(
                titlebar::bar(if compact { 62. } else { 72. }, inset, w, cx)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .child(app_icon(34.).grayscale(theme.dark))
                            .when(!compact, |brand| {
                                brand.child(
                                    div()
                                        .text_size(px(18.))
                                        .font_weight(FontWeight::BOLD)
                                        .child("DroidPilot"),
                                )
                            }),
                    )
                    .when(!required, |bar| {
                        bar.child(
                            segments(theme)
                                .occlude()
                                .child(navigation(Page::Devices, cx))
                                .child(navigation(Page::Terminal, cx))
                                .child(navigation(Page::Settings, cx))
                                .child(navigation(Page::About, cx)),
                        )
                    })
                    .child(
                        div()
                            .flex_1()
                            .when(narrow, |status| status.pl(px(11.)))
                            .flex()
                            .items_center()
                            .justify_end()
                            .gap(px(if narrow { 11. } else { 18. }))
                            .child(
                                div()
                                    .id("adb-state")
                                    .aria_label(adb_status)
                                    .tooltip(move |_, cx| hint(adb_status.into(), None, cx))
                                    .text_size(px(12.))
                                    .flex()
                                    .items_center()
                                    .gap(px(7.))
                                    .child(dot(adb_color))
                                    .when(viewport.width >= px(850.), |status| {
                                        status.child(adb_status)
                                    }),
                            )
                            .children(titlebar::controls(w, theme)),
                    ),
            );
        if required || self.page == Page::About {
            return root.child(self.about(compact, cx));
        }
        if self.page == Page::Settings {
            return root.child(
                div()
                    .flex_1()
                    .min_h_0()
                    .child(self.settings.as_ref().unwrap().clone()),
            );
        }
        if self.page == Page::VirtualDevices {
            return root.child(
                div()
                    .flex_1()
                    .min_h_0()
                    .child(self.android.as_ref().unwrap().clone()),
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
                .px(px(18.))
                .gap(px(9.))
                .h(px(43.))
                .border_b_1()
                .border_color(theme.divider())
                .child(
                    div()
                        .text_color(rgb(theme.muted))
                        .text_size(px(12.))
                        .child("默认目标"),
                )
                .child(
                    action_button(theme, "terminal-target", "选择默认目标", false)
                        .flex_shrink_1()
                        .min_w_0()
                        .px(px(12.))
                        .h(px(29.))
                        .gap(px(7.))
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .child(self.target.clone().unwrap_or_else(|| "本机".into())),
                        )
                        .child("▾")
                        .on_click(cx.listener(|v, _, _, cx| {
                            v.choosing_target = !v.choosing_target;
                            cx.notify();
                        })),
                );
            let terminal = theme
                .panel()
                .flex_1()
                .min_h_0()
                .mx(px(14.))
                .mb(px(14.))
                .flex()
                .flex_col()
                .overflow_hidden()
                .child(picker)
                .when(self.choosing_target, |d| {
                    d.child(
                        div()
                            .id("main-target-options")
                            .max_h(px(132.))
                            .overflow_y_scroll()
                            .bg(theme.overlay())
                            .px(px(15.))
                            .children(choices.map(|(target, label)| {
                                div()
                                    .id(SharedString::from(format!("target-{label}")))
                                    .cursor_pointer()
                                    .px(px(7.))
                                    .py(px(5.))
                                    .text_size(px(12.))
                                    .hover(move |s| s.bg(rgb(theme.tint)))
                                    .truncate()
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
            return root.child(terminal);
        }
        root.child(
            div()
                .px(px(inset))
                .pt(px(if compact { 6. } else { 11. }))
                .pb(px(if compact { 12. } else { 20. }))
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
                        .child(
                            button(theme, "virtual-devices", "虚拟设备", Icon::Phone, false)
                                .debug_selector(|| "virtual-devices".into())
                                .on_click(cx.listener(|v, _, w, cx| v.open_android(w, cx))),
                        )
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
            theme
                .panel()
                .mx(px(inset))
                .mb(px(inset))
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .when(!self.devices.is_empty() && self.error.is_none(), |list| {
                    list.max_h(px(DEVICE_ROW_HEIGHT * self.devices.len() as f32 + 2.))
                })
                .overflow_hidden()
                .when_some(self.error.clone(), |list, e| {
                    list.child(
                        div()
                            .flex_none()
                            .rounded_t(px(PANEL_RADIUS - 1.))
                            .px(px(16.))
                            .py(px(8.))
                            .bg(alpha(theme.warning(), 0.09))
                            .child(
                                div()
                                    .id("scan-error")
                                    .overflow_y_scroll()
                                    .max_h(px(36.))
                                    .line_height(px(18.))
                                    .text_size(px(12.))
                                    .child(e),
                            ),
                    )
                })
                .when(self.devices.is_empty(), |list| {
                    list.child(
                        div()
                            .flex_1()
                            .min_h_0()
                            .flex()
                            .flex_col()
                            .items_center()
                            .justify_center()
                            .gap(px(if short { 5. } else { 9. }))
                            .px(px(12.))
                            .when(self.error.is_none(), |d| {
                                d.child(
                                    connection_art(if short { 100. } else { 182. })
                                        .grayscale(theme.dark),
                                )
                            })
                            .child(
                                div()
                                    .text_size(px(18.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(empty),
                            )
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .text_color(rgb(theme.muted))
                                    .text_center()
                                    .child(if self.error.is_some() {
                                        "请检查 ADB 服务，然后点击刷新。"
                                    } else {
                                        "通过 USB 连接并允许调试，或使用 ADB 无线连接。"
                                    }),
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
                                        range.map(|ix| v.row(ix, compact, cx)).collect()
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
    fn about(&self, compact: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        let theme = Palette::get(cx);
        let updater = cx.global::<Desktop>().updater.clone();
        let phase = updater.read(cx).phase;
        let busy = phase.busy();
        let action = updater.clone();
        let offer = updater.read(cx).pending.as_ref();
        div()
            .id("about-page")
            .flex_1()
            .w_full()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(16.))
            .px(px(if compact { 16. } else { 24. }))
            .pt(px(if compact { 6. } else { 11. }))
            .pb(px(20.))
            .child(
                div()
                    .text_size(px(25.))
                    .font_weight(FontWeight::BOLD)
                    .child("关于 DroidPilot"),
            )
            .child(
                theme
                    .panel()
                    .debug_selector(|| "about-version-row".into())
                    .w_full()
                    .flex_none()
                    .p(px(16.))
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(12.))
                    .child(
                        div()
                            .text_size(px(16.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(format!(
                                "版本 v{} · 构建 {}",
                                crate::updater::VERSION,
                                droidpilot_updater::build()
                            )),
                    )
                    .child(
                        button(theme, "app-update", phase.label(), Icon::Refresh, true)
                            .debug_selector(|| "app-update".into())
                            .when(busy, |b| b.opacity(0.65).cursor_default())
                            .when(!busy, |b| {
                                b.on_click(move |e, _, cx| {
                                    // A double-click on "Check" must not accept the resulting offer.
                                    if e.click_count() <= 1 {
                                        action.update(cx, |v, cx| v.start(cx));
                                    }
                                })
                            }),
                    ),
            )
            .when_some(offer, |page, update| {
                let required = update.required;
                let label = if required {
                    "需要更新"
                } else {
                    "可用更新"
                };
                let cancel = updater.clone();
                page.child(
                    theme
                        .panel()
                        .w_full()
                        .flex_none()
                        .p(px(16.))
                        .flex()
                        .flex_col()
                        .gap(px(10.))
                        .text_size(px(14.))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .flex_wrap()
                                .gap(px(8.))
                                .child(div().font_weight(FontWeight::SEMIBOLD).child(format!(
                                    "{label}  v{} · 构建 {}",
                                    update.version, update.build
                                )))
                                .when(!busy, |row| {
                                    row.child(
                                        button(
                                            theme,
                                            "dismiss-update",
                                            if required { "退出应用" } else { "稍后" },
                                            Icon::Close,
                                            false,
                                        )
                                        .debug_selector(|| "dismiss-update".into())
                                        .on_click(
                                            move |_, _, cx| {
                                                if required {
                                                    cx.defer(crate::tray::quit);
                                                } else {
                                                    cancel.update(cx, |v, cx| v.dismiss(cx));
                                                }
                                            },
                                        ),
                                    )
                                }),
                        )
                        .when(!update.notes.is_empty(), |card| {
                            card.child(div().child(update.notes.clone()))
                        })
                        .child(
                            div()
                                .text_size(px(12.))
                                .text_color(rgb(theme.muted))
                                .child("安装后将自动重启，请先结束录屏、文件传输和终端任务。"),
                        ),
                )
            })
    }
}

impl Render for Manager {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.content(w, cx)
            .child(self.toasts.overlay())
            .children(titlebar::resize_edges(w))
    }
}

#[cfg(all(test, feature = "window-tests"))]
mod tests {
    use super::{AdbDevice, Manager};
    use gpui::{
        Modifiers, ScrollDelta, ScrollEvent, ScrollStrategy, TestAppContext, VisualTestContext,
        point, px,
    };

    fn click(ui: &mut VisualTestContext, id: &'static str) {
        ui.update(|w, app| w.draw(app).clear(app));
        let bounds = ui.debug_bounds(id).expect(id);
        ui.simulate_click(bounds.center(), Modifiers::default());
        ui.run_until_parked();
    }

    #[gpui::test]
    fn compact_settings_accept_changes_while_save_notice_is_visible(cx: &mut TestAppContext) {
        use crate::{
            Desktop,
            style::{DEFAULT_BLUE, DEFAULT_SILVER, Palette},
        };
        let temp = tempfile::tempdir().unwrap();
        cx.update(|app| {
            crate::initialize_at(app, Default::default(), temp.path().join("prefs.json"))
        });
        let (_, ui) = cx.add_window_view(|_, cx| Manager::empty(cx));
        ui.simulate_resize(gpui::size(px(500.), px(330.)));
        click(ui, "main-settings");
        ui.update(|w, app| w.draw(app).clear(app));
        let apply = ui.debug_bounds("apply-accent").unwrap();
        click(ui, "暗色");
        assert_eq!(
            ui.update(|_, app| Palette::get(app).primary),
            DEFAULT_SILVER
        );
        ui.update(|w, app| w.draw(app).clear(app));
        let notice = ui.debug_bounds("notice-area").unwrap();
        assert_eq!(notice.bottom_right(), point(px(488.), px(318.)));
        assert_eq!(ui.debug_bounds("apply-accent"), Some(apply));
        assert!(apply.bottom() <= notice.top());
        assert!(ui.debug_bounds("receive-folder").unwrap().bottom() <= notice.top());
        click(ui, "accent-field");
        ui.simulate_input("#205BD8");
        click(ui, "apply-accent");
        ui.update(|_, app| {
            assert_eq!(
                app.global::<Desktop>().preferences.accent_override(),
                Some(DEFAULT_BLUE)
            );
            assert_eq!(Palette::get(app).primary, DEFAULT_BLUE);
        });
        click(ui, "默认");
        assert_eq!(
            ui.update(|_, app| Palette::get(app).primary),
            DEFAULT_SILVER
        );
        click(ui, "浅色");
        assert_eq!(ui.update(|_, app| Palette::get(app).primary), DEFAULT_BLUE);
    }

    #[gpui::test]
    fn notices_stay_in_the_same_corner_across_pages(cx: &mut TestAppContext) {
        let temp = tempfile::tempdir().unwrap();
        cx.update(|app| {
            crate::initialize_at(app, Default::default(), temp.path().join("prefs.json"))
        });
        let (_, ui) = cx.add_window_view(|_, cx| Manager::empty(cx));
        for (width, height) in [(960., 620.), (960., 330.), (500., 410.), (500., 330.)] {
            ui.simulate_resize(gpui::size(px(width), px(height)));
            click(ui, "main-settings");
            ui.update(|w, app| w.draw(app).clear(app));
            #[cfg(windows)]
            {
                let about = ui.debug_bounds("main-about").unwrap();
                let min = ui.debug_bounds("window-min").unwrap();
                let close = ui.debug_bounds("window-close").unwrap();
                assert!(min.left() > about.right() && close.right() < px(width));
            }
            let folder = ui.debug_bounds("receive-folder").unwrap();
            let corner = point(px(width - 12.), px(height - 12.));
            for action in [
                "默认",
                "apply-accent",
                "main-about",
                "main-manager",
                "main-settings",
            ] {
                click(ui, action);
                ui.update(|w, app| w.draw(app).clear(app));
                let toast = ui.debug_bounds("notice-area").unwrap();
                assert_eq!(toast.bottom_right(), corner, "{action}");
                assert!(toast.top() >= folder.bottom());
            }
            click(ui, "dismiss-notice");
            ui.update(|w, app| w.draw(app).clear(app));
            assert!(ui.debug_bounds("notice-area").is_none());
            assert_eq!(ui.debug_bounds("receive-folder"), Some(folder));
        }
    }

    #[gpui::test]
    fn android_notices_share_the_window_corner_across_tabs(cx: &mut TestAppContext) {
        let temp = tempfile::tempdir().unwrap();
        cx.update(|app| {
            crate::initialize_at(app, Default::default(), temp.path().join("prefs.json"));
            app.global_mut::<crate::Desktop>().preferences.android =
                droidpilot_device::android::Settings {
                    tool_dir: temp.path().join("cli"),
                    sdk_dir: temp.path().join("sdk"),
                    data_dir: temp.path().join("data"),
                    custom_images: Vec::new(),
                };
        });
        let (_, ui) = cx.add_window_view(|_, cx| Manager::empty(cx));
        ui.simulate_resize(gpui::size(px(960.), px(740.)));
        click(ui, "virtual-devices");
        let field = ui.debug_bounds("android-path-0").unwrap();
        click(ui, "保存目录");
        ui.update(|w, app| w.draw(app).clear(app));
        assert_eq!(ui.debug_bounds("android-path-0"), Some(field));
        let corner = point(px(948.), px(728.));
        assert_eq!(
            ui.debug_bounds("notice-area").unwrap().bottom_right(),
            corner
        );
        click(ui, "android-new");
        assert_eq!(
            ui.debug_bounds("notice-area").unwrap().bottom_right(),
            corner
        );
        click(ui, "main-settings");
        assert_eq!(
            ui.debug_bounds("notice-area").unwrap().bottom_right(),
            corner
        );
        click(ui, "dismiss-notice");
        ui.update(|w, app| w.draw(app).clear(app));
        assert!(ui.debug_bounds("notice-area").is_none());
    }

    #[gpui::test]
    fn update_offers_can_be_deferred_only_when_optional(cx: &mut TestAppContext) {
        use crate::{Desktop, updater::Phase};
        let temp = tempfile::tempdir().unwrap();
        cx.update(|app| {
            crate::initialize_at(app, Default::default(), temp.path().join("prefs.json"))
        });
        let (_, ui) = cx.add_window_view(|_, cx| Manager::empty(cx));
        ui.simulate_resize(gpui::size(px(500.), px(330.)));
        let updater = ui.update(|_, app| app.global::<Desktop>().updater.clone());
        click(ui, "main-about");
        updater.update(ui, |v, cx| {
            v.pending = Some(droidpilot_updater::Update::test_offer(false));
            v.phase = Phase::Available;
            cx.notify();
        });
        click(ui, "dismiss-update");
        updater.read_with(ui, |v, _| {
            assert!(v.pending.is_none());
            assert_eq!(v.phase, Phase::Idle);
        });
        click(ui, "main-manager");
        updater.update(ui, |v, cx| {
            v.pending = Some(droidpilot_updater::Update::test_offer(false));
            v.phase = Phase::Failed;
            v.toasts.show("更新失败 · 安装程序 SHA-256 校验失败", cx);
            cx.notify();
        });
        ui.run_until_parked();
        updater.read_with(ui, |v, app| {
            assert_eq!(
                v.toasts.message(app).as_deref(),
                Some("更新失败 · 安装程序 SHA-256 校验失败")
            );
            assert_eq!(v.phase.label(), "重试安装");
        });
        updater.update(ui, |v, cx| {
            v.pending = Some(droidpilot_updater::Update::test_offer(true));
            v.phase = Phase::Available;
            v.dismiss(cx);
            assert!(v.required());
            cx.notify();
        });
        ui.run_until_parked();
        ui.update(|w, app| w.draw(app).clear(app));
        assert!(ui.debug_bounds("main-manager").is_none());
        assert!(ui.debug_bounds("app-update").is_some());
        assert!(ui.debug_bounds("dismiss-update").unwrap().bottom() <= px(330.));
    }

    #[gpui::test]
    fn about_reuses_the_same_update_button_during_a_download(cx: &mut TestAppContext) {
        use crate::{Desktop, updater::Phase};
        let temp = tempfile::tempdir().unwrap();
        cx.update(|app| {
            crate::initialize_at(app, Default::default(), temp.path().join("prefs.json"))
        });
        let (manager, ui) = cx.add_window_view(|_, cx| Manager::empty(cx));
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
        for (width, inset) in [(500., 16.), (960., 24.), (1280., 24.)] {
            ui.simulate_resize(gpui::size(px(width), px(500.)));
            ui.run_until_parked();
            ui.update(|w, app| w.draw(app).clear(app));
            let row = ui.debug_bounds("about-version-row").unwrap();
            let button = ui.debug_bounds("app-update").unwrap();
            assert_eq!(row.left(), px(inset));
            assert_eq!(row.right(), px(width - inset));
            assert!(row.contains(&button.origin) && row.contains(&button.bottom_right()));
        }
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
