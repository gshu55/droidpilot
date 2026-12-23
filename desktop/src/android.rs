use crate::{Desktop, feedback::Toasts, save_preferences, style::*};
use droidpilot_device::{
    AdbDevice,
    android::{DeviceSpec, Job, Settings, SystemImage, VirtualDevice},
};
use gpui::{prelude::*, *};
use gpui_base::input::{InputEvent, InputState};
use std::{path::PathBuf, time::Duration};

mod catalog;
mod panels;
use catalog::Catalog;
use panels::Panel;

pub(crate) struct Back;
impl EventEmitter<Back> for AndroidManager {}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Screen {
    Devices,
    Create,
    Images,
    Environment,
}

enum Work {
    Refresh,
    Fetch,
    Download(String),
    Other(&'static str),
    Cancelling,
}

impl Work {
    fn label(&self) -> &'static str {
        match self {
            Self::Refresh => "刷新中…",
            Self::Fetch => "获取中…",
            Self::Download(_) => "下载中…",
            Self::Other(text) => text,
            Self::Cancelling => "取消中…",
        }
    }
}

#[derive(Default)]
struct Update {
    message: String,
    devices: Option<Vec<VirtualDevice>>,
    images: Option<Vec<SystemImage>>,
    downloaded: Option<SystemImage>,
    version: Option<String>,
    imported: Option<PathBuf>,
}

pub struct AndroidManager {
    config: Settings,
    tool_dir: Entity<InputState>,
    sdk_dir: Entity<InputState>,
    data_dir: Entity<InputState>,
    name: Entity<InputState>,
    cores: Entity<InputState>,
    ram: Entity<InputState>,
    disk: Entity<InputState>,
    width: Entity<InputState>,
    height: Entity<InputState>,
    density: Entity<InputState>,
    gpu: String,
    screen: Screen,
    devices: Vec<VirtualDevice>,
    images: Vec<SystemImage>,
    selected_image: Option<String>,
    catalog: Catalog,
    busy: Option<(Work, Job)>,
    panel: Option<Panel>,
    panel_focus: FocusHandle,
    previous_focus: Option<FocusHandle>,
    panel_scroll: ScrollHandle,
    log: String,
    version: Option<String>,
    toasts: Toasts,
}

impl Drop for AndroidManager {
    fn drop(&mut self) {
        if let Some((_, job)) = &self.busy {
            job.cancel();
        }
    }
}

fn field(value: &str, w: &mut Window, cx: &mut App) -> Entity<InputState> {
    cx.new(|cx| InputState::new(w, cx).default_value(value.to_owned()))
}

impl AndroidManager {
    pub fn new(w: &mut Window, toasts: Toasts, cx: &mut Context<Self>) -> Self {
        let config = cx.global::<Desktop>().preferences.android.clone();
        let installed = config.cli_path().is_file();
        let mut view = Self {
            tool_dir: field(&config.tool_dir.to_string_lossy(), w, cx),
            sdk_dir: field(&config.sdk_dir.to_string_lossy(), w, cx),
            data_dir: field(&config.data_dir.to_string_lossy(), w, cx),
            name: field("DroidPilot Phone", w, cx),
            cores: field("4", w, cx),
            ram: field("4096", w, cx),
            disk: field("16", w, cx),
            width: field("1080", w, cx),
            height: field("1920", w, cx),
            density: field("420", w, cx),
            catalog: Catalog::new(w, cx),
            gpu: "auto".into(),
            screen: if installed {
                Screen::Devices
            } else {
                Screen::Environment
            },
            config,
            devices: Vec::new(),
            images: Vec::new(),
            selected_image: None,
            busy: None,
            panel: None,
            panel_focus: cx.focus_handle(),
            previous_focus: None,
            panel_scroll: ScrollHandle::new(),
            log: String::new(),
            version: None,
            toasts,
        };
        cx.subscribe(
            &view.catalog.search,
            |v: &mut Self, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    v.catalog.reset_scroll();
                    cx.notify();
                }
            },
        )
        .detach();
        if installed {
            view.refresh(cx);
        }
        view
    }

    fn fail(&mut self, message: impl Into<String>, cx: &mut Context<Self>) {
        let message = message.into();
        let detail = message.trim();
        self.log.push_str(&format!("\n{detail}\n"));
        let first = detail.lines().next().unwrap_or("操作失败");
        let summary = if first.len() != detail.len() || first.chars().count() > 58 {
            format!(
                "{}… 详见操作日志",
                first.chars().take(54).collect::<String>()
            )
        } else {
            first.to_owned()
        };
        self.toasts.show(summary, cx);
        cx.notify();
    }

    fn perform(
        &mut self,
        work: Work,
        action: impl FnOnce(Settings, Job) -> Result<Update, String> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        if self.busy.is_some() {
            return;
        }
        let config = self.config.clone();
        let job = Job::default();
        self.busy = Some((work, job.clone()));
        self.log.clear();
        let worker = job.clone();
        let ticker = cx.spawn(async |view, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(300))
                    .await;
                if view
                    .update(cx, |v, cx| {
                        if v.panel == Some(Panel::Log) {
                            cx.notify();
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        });
        let result = cx
            .background_executor()
            .spawn(async move { action(config, worker) });
        cx.spawn(async move |view, cx| {
            let result = result.await;
            drop(ticker);
            let _ = view.update(cx, |v, cx| {
                v.log = job.text();
                let work = v.busy.take().map(|(work, _)| work);
                // The user may have opened the catalog during the startup scan.
                let fetch_next = matches!(work, Some(Work::Refresh))
                    && v.screen == Screen::Images
                    && v.catalog.scope != catalog::Scope::Installed
                    && !v.catalog.fetched;
                match result {
                    Ok(update) => {
                        if let Some(devices) = update.devices {
                            v.devices = devices;
                        }
                        if let Some(images) = update.images {
                            v.replace_images(images, matches!(work, Some(Work::Fetch)));
                        }
                        if let Some(image) = update.downloaded {
                            v.finish_download(image);
                        }
                        if let Some(version) = update.version {
                            v.version = Some(version);
                        }
                        if let Some(path) = update.imported {
                            if let Some(image) = v
                                .images
                                .iter()
                                .find(|i| i.directory.as_ref() == Some(&path))
                            {
                                v.selected_image = Some(image.package.clone());
                            }
                            v.config.custom_images.push(path.clone());
                            let mut prefs = cx.global::<Desktop>().preferences.clone();
                            prefs.android = v.config.clone();
                            if let Err(error) = save_preferences(prefs, cx) {
                                v.fail(
                                    format!("镜像已导入 {}，保存设置失败：{error}", path.display()),
                                    cx,
                                );
                                return;
                            }
                        }
                        if !fetch_next {
                            v.toasts.show(update.message, cx);
                        }
                    }
                    Err(error) => v.fail(error, cx),
                }
                if fetch_next {
                    v.fetch_images(cx);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        self.perform(
            Work::Refresh,
            move |config, job| {
                let version = config.version(&job)?;
                let devices = config.list_devices(&job)?;
                let images = config.list_images(false, &job)?;
                Ok(Update {
                    message: "列表已更新".into(),
                    devices: Some(devices),
                    images: Some(images),
                    version: Some(version),
                    ..Default::default()
                })
            },
            cx,
        );
    }

    fn apply_paths(&mut self, cx: &mut Context<Self>) {
        if self.busy.is_some() {
            return;
        }
        let config = Settings {
            tool_dir: PathBuf::from(self.tool_dir.read(cx).value().trim()),
            sdk_dir: PathBuf::from(self.sdk_dir.read(cx).value().trim()),
            data_dir: PathBuf::from(self.data_dir.read(cx).value().trim()),
            custom_images: self.config.custom_images.clone(),
        };
        if let Err(e) = config.validate() {
            self.fail(e, cx);
            return;
        }
        let mut prefs = cx.global::<Desktop>().preferences.clone();
        prefs.android = config.clone();
        if let Err(e) = save_preferences(prefs, cx) {
            self.fail(e, cx);
            return;
        }
        self.config = config;
        self.devices.clear();
        self.images.clear();
        self.selected_image = None;
        self.catalog.fetched = false;
        self.catalog.reset_scroll();
        self.version = None;
        self.toasts.show("目录已保存", cx);
        cx.notify();
    }

    fn browse(&mut self, which: usize, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy.is_some() {
            return;
        }
        let dialog = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("选择目录".into()),
        });
        cx.spawn_in(w, async move |view, cx| {
            let Ok(Ok(Some(paths))) = dialog.await else {
                return;
            };
            let Some(path) = paths.first() else { return };
            let _ = view.update_in(cx, |v, w, cx| {
                if v.busy.is_some() {
                    return;
                }
                let field = match which {
                    0 => &v.tool_dir,
                    1 => &v.sdk_dir,
                    _ => &v.data_dir,
                };
                field.update(cx, |f, cx| {
                    f.set_value(path.to_string_lossy().into_owned(), w, cx)
                });
                cx.notify();
            });
        })
        .detach();
    }

    fn selected(&self) -> Option<&SystemImage> {
        self.images
            .iter()
            .find(|i| Some(&i.package) == self.selected_image.as_ref())
    }

    fn create(&mut self, cx: &mut Context<Self>) {
        if self.busy.is_some() {
            return;
        }
        let Some(image) = self.selected().cloned() else {
            self.fail("请选择系统镜像", cx);
            return;
        };
        let numeric = |field: &Entity<InputState>, label: &str| -> Result<u32, String> {
            field
                .read(cx)
                .value()
                .trim()
                .parse()
                .map_err(|_| format!("{label} 请输入正整数"))
        };
        let spec = (|| -> Result<DeviceSpec, String> {
            Ok(DeviceSpec {
                name: self.name.read(cx).value().trim().into(),
                cores: numeric(&self.cores, "CPU 核心数")?,
                ram_mb: numeric(&self.ram, "内存")?,
                disk_gb: numeric(&self.disk, "磁盘")?,
                width: numeric(&self.width, "屏幕宽度")?,
                height: numeric(&self.height, "屏幕高度")?,
                density: numeric(&self.density, "DPI")?,
                gpu: self.gpu.clone(),
            })
        })();
        let spec = match spec {
            Ok(spec) => spec,
            Err(e) => {
                self.fail(e, cx);
                return;
            }
        };
        self.perform(
            Work::Other("创建中…"),
            move |config, job| {
                let id = config.create_device(&image, &spec, &job)?;
                let devices = config
                    .list_devices(&job)
                    .map_err(|e| format!("设备 {id} 已创建，但刷新列表失败：{e}"))?;
                Ok(Update {
                    message: format!("已创建 {}，可在「虚拟设备」中启动", spec.name),
                    devices: Some(devices),
                    ..Default::default()
                })
            },
            cx,
        );
    }

    fn lifecycle(&mut self, action: &'static str, id: String, cold: bool, cx: &mut Context<Self>) {
        let label = match action {
            "start" => "启动虚拟设备",
            "stop" => "停止虚拟设备",
            _ => "删除虚拟设备",
        };
        self.perform(
            Work::Other(match action {
                "start" => "启动中…",
                "stop" => "停止中…",
                _ => "删除中…",
            }),
            move |config, job| {
                config.lifecycle(action, &id, cold, &job)?;
                let devices = config
                    .list_devices(&job)
                    .map_err(|e| format!("{label}命令已完成，但刷新失败：{e}"))?;
                Ok(Update {
                    message: format!("{label}命令已完成"),
                    devices: Some(devices),
                    ..Default::default()
                })
            },
            cx,
        );
    }

    fn confirm_remove(&mut self, id: String, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy.is_some() {
            return;
        }
        let Some(device) = self.devices.iter().find(|d| d.id == id && !d.running()) else {
            return;
        };
        let answer = crate::feedback::confirm(
            "删除虚拟设备？",
            &format!(
                "将永久删除「{}」的应用和数据。系统镜像会保留。",
                device.name
            ),
            "取消",
            "删除",
            w,
            cx,
        );
        cx.spawn(async move |view, cx| {
            if answer.await {
                let _ = view.update(cx, |v, cx| v.lifecycle("remove", id, false, cx));
            }
        })
        .detach();
    }

    fn import(&mut self, single: bool, cx: &mut Context<Self>) {
        if self.busy.is_some() {
            return;
        }
        let base = self.selected().cloned();
        if single && base.as_ref().is_none_or(|i| i.directory.is_none()) {
            self.fail("请先选择已安装的基础镜像，再导入 system.img", cx);
            return;
        }
        let dialog = cx.prompt_for_paths(PathPromptOptions {
            files: single,
            directories: !single,
            multiple: false,
            prompt: Some(
                if single {
                    "选择与基础镜像匹配的 system.img"
                } else {
                    "选择完整系统镜像目录"
                }
                .into(),
            ),
        });
        cx.spawn(async move |view, cx| {
            let Ok(Ok(Some(paths))) = dialog.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let _ = view.update(cx, |v, cx| {
                v.perform(
                    Work::Other("导入中…"),
                    move |mut config, job| {
                        let path = config.import_image(&path, base.as_ref(), &job)?;
                        config.custom_images.push(path.clone());
                        let images = config
                            .list_images(false, &job)
                            .map_err(|e| format!("镜像已导入 {}，刷新失败：{e}", path.display()))?;
                        Ok(Update {
                            message: "镜像已导入并选中".into(),
                            images: Some(images),
                            imported: Some(path),
                            ..Default::default()
                        })
                    },
                    cx,
                );
            });
        })
        .detach();
    }

    fn environment(&self, p: Palette, cx: &mut Context<Self>) -> Div {
        let busy = self.busy.is_some();
        let dirs = [
            ("Android CLI 工具目录", &self.tool_dir),
            ("Android SDK 安装目录", &self.sdk_dir),
            ("虚拟设备与 CLI 数据根目录", &self.data_dir),
        ];
        section(p, "安装与存储")
            .children(dirs.into_iter().enumerate().map(|(i, (label, state))| {
                let label = if i == 0 {
                    self.version
                        .as_deref()
                        .map(|version| format!("{label} · {version}"))
                } else {
                    None
                }
                .unwrap_or_else(|| label.into());
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(div().truncate().child(label))
                    .child(
                        div()
                            .flex()
                            .gap(px(8.))
                            .child(
                                input(p, state)
                                    .debug_selector(move || format!("android-path-{i}"))
                                    .flex_1(),
                            )
                            .child(
                                control(
                                    p,
                                    SharedString::from(format!("android-dir-{i}")),
                                    "选择",
                                    false,
                                    !busy,
                                )
                                .on_click(cx.listener(move |v, _, w, cx| v.browse(i, w, cx))),
                            ),
                    )
            }))
            .child(
                control(p, "android-save-paths", "保存目录", true, !busy)
                    .on_click(cx.listener(|v, _, _, cx| v.apply_paths(cx))),
            )
            .child(div().h(px(1.)).bg(p.divider()))
            .child(
                flow()
                    .child(
                        control(p, "android-install-cli", "安装最新 CLI", false, !busy).on_click(
                            cx.listener(|v, _, _, cx| {
                                v.perform(
                                    Work::Other("安装中…"),
                                    |config, job| {
                                        config.install_cli(&job)?;
                                        Ok(Update {
                                            message: "Android CLI 已安装。接下来安装运行组件。"
                                                .into(),
                                            version: Some(config.version(&job)?),
                                            ..Default::default()
                                        })
                                    },
                                    cx,
                                );
                            }),
                        ),
                    )
                    .child(
                        control(p, "android-update-cli", "更新 CLI", false, !busy).on_click(
                            cx.listener(|v, _, _, cx| {
                                v.perform(
                                    Work::Other("更新中…"),
                                    |config, job| {
                                        config.update_cli(&job)?;
                                        Ok(Update {
                                            message: "Android CLI 已更新".into(),
                                            version: Some(config.version(&job)?),
                                            ..Default::default()
                                        })
                                    },
                                    cx,
                                );
                            }),
                        ),
                    )
                    .child(
                        control(
                            p,
                            "android-install-runtime",
                            "安装 / 更新运行组件",
                            false,
                            !busy,
                        )
                        .on_click(cx.listener(|v, _, _, cx| {
                            v.perform(
                                Work::Other("安装中…"),
                                |config, job| {
                                    config.install_package("emulator", &job)?;
                                    config.install_package("platform-tools", &job)?;
                                    Ok(Update {
                                        message: "运行组件已安装".into(),
                                        ..Default::default()
                                    })
                                },
                                cx,
                            );
                        })),
                    )
                    .child(
                        control(p, "android-accel", "检测虚拟化加速", false, !busy).on_click(
                            cx.listener(|v, _, _, cx| {
                                v.perform(
                                    Work::Other("检测中…"),
                                    |config, job| {
                                        let summary = config.acceleration(&job)?;
                                        let message = summary
                                            .lines()
                                            .find(|s| s.trim().chars().count() > 8)
                                            .unwrap_or("虚拟化检测完成，详见操作日志")
                                            .to_owned();
                                        Ok(Update {
                                            message,
                                            ..Default::default()
                                        })
                                    },
                                    cx,
                                );
                            }),
                        ),
                    ),
            )
            .child(
                control(p, "android-terms", "查看 Android SDK 许可", false, true)
                    .on_click(|_, _, cx| cx.open_url("https://developer.android.com/studio/terms")),
            )
    }

    fn creation(&self, p: Palette, cx: &mut Context<Self>) -> Div {
        let busy = self.busy.is_some();
        let can_browse = !busy || matches!(self.busy, Some((Work::Refresh, _)));
        let selected = self.selected();
        let installed = selected.is_some_and(|i| i.directory.is_some());
        let image_label = selected
            .map(SystemImage::label)
            .unwrap_or_else(|| "选择系统镜像".into());
        section(p, "创建虚拟设备")
            .child(labeled(p, "设备名称", &self.name))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(note(p, "Android 系统镜像"))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(
                                control(
                                    p,
                                    "android-image-picker",
                                    image_label.clone(),
                                    false,
                                    can_browse,
                                )
                                .flex_1()
                                .min_w_0()
                                .debug_selector(|| "android-image-picker".into())
                                .tooltip(move |_, cx| hint(image_label.clone().into(), None, cx))
                                .on_click(cx.listener(
                                    move |v, _, w, cx| {
                                        let scope = if installed {
                                            catalog::Scope::Installed
                                        } else {
                                            catalog::Scope::All
                                        };
                                        v.open_images(scope, w, cx);
                                    },
                                )),
                            )
                            .child(
                                control(
                                    p,
                                    "android-fetch-images",
                                    if self.catalog.fetched {
                                        "浏览可下载版本"
                                    } else {
                                        "获取可下载版本"
                                    },
                                    !installed,
                                    can_browse,
                                )
                                .debug_selector(|| "android-fetch-images".into())
                                .on_click(cx.listener(
                                    |v, _, w, cx| v.open_images(catalog::Scope::Available, w, cx),
                                )),
                            ),
                    ),
            )
            .child(
                flow()
                    .child(
                        control(p, "android-import-dir", "导入镜像目录", false, !busy)
                            .on_click(cx.listener(|v, _, _, cx| v.import(false, cx))),
                    )
                    .child(
                        control(
                            p,
                            "android-import-system",
                            "导入 system.img",
                            false,
                            !busy && installed,
                        )
                        .tooltip(|_, cx| hint("先选择已安装的基础镜像".into(), None, cx))
                        .on_click(cx.listener(|v, _, _, cx| v.import(true, cx))),
                    ),
            )
            .child(
                flow()
                    .child(labeled(p, "CPU 核心数", &self.cores).flex_1())
                    .child(labeled(p, "内存 (MiB)", &self.ram).flex_1())
                    .child(labeled(p, "内部存储 (GiB)", &self.disk).flex_1()),
            )
            .child(
                flow()
                    .child(labeled(p, "屏幕宽度 (px)", &self.width).flex_1())
                    .child(labeled(p, "屏幕高度 (px)", &self.height).flex_1())
                    .child(labeled(p, "显示密度 (DPI)", &self.density).flex_1()),
            )
            .child(
                flow().child("GPU").children(
                    [("auto", "自动"), ("host", "硬件"), ("software", "软件")]
                        .into_iter()
                        .map(|(value, label)| {
                            control(p, value, label, self.gpu == value, !busy)
                                .aria_toggled((self.gpu == value).into())
                                .on_click(cx.listener(move |v, _, _, cx| {
                                    if v.busy.is_none() {
                                        v.gpu = value.into();
                                        cx.notify();
                                    }
                                }))
                        }),
                ),
            )
            .child(
                control(
                    p,
                    "android-create",
                    "创建虚拟设备",
                    true,
                    !busy && installed,
                )
                .on_click(cx.listener(|v, _, _, cx| v.create(cx))),
            )
    }

    fn device_list(&self, p: Palette, cx: &mut Context<Self>) -> Div {
        let busy = self.busy.is_some();
        section(p, "虚拟设备")
            .when(self.devices.is_empty(), |d| {
                d.child(flow().child(
                    control(p, "android-first-device", "创建虚拟设备", true, true).on_click(
                        cx.listener(|v, _, _, cx| {
                            v.screen = Screen::Create;
                            cx.notify();
                        }),
                    ),
                ))
            })
            .children(self.devices.iter().map(|device| {
                let running = device.running();
                let id = device.id.clone();
                let start = id.clone();
                let cold = id.clone();
                let stop = id.clone();
                let remove = id.clone();
                let serial = device.serial.clone();
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .py(px(12.))
                    .border_t_1()
                    .border_color(p.divider())
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(dot(if running { p.success() } else { p.muted }))
                            .child(div().flex_1().min_w_0().child(device.name.clone()))
                            .child(note(p, if running { "运行中" } else { "已停止" })),
                    )
                    .child(note(
                        p,
                        format!(
                            "{} · {}{}",
                            device.id,
                            device.api,
                            device
                                .serial
                                .as_ref()
                                .map(|s| format!(" · {s}"))
                                .unwrap_or_default()
                        ),
                    ))
                    .child(
                        flow()
                            .child(
                                control(
                                    p,
                                    SharedString::from(format!("start-{id}")),
                                    "启动",
                                    true,
                                    !busy && !running,
                                )
                                .on_click(cx.listener(
                                    move |v, _, _, cx| {
                                        if !running {
                                            v.lifecycle("start", start.clone(), false, cx);
                                        }
                                    },
                                )),
                            )
                            .child(
                                control(
                                    p,
                                    SharedString::from(format!("cold-{id}")),
                                    "冷启动",
                                    false,
                                    !busy && !running,
                                )
                                .on_click(cx.listener(
                                    move |v, _, _, cx| {
                                        if !running {
                                            v.lifecycle("start", cold.clone(), true, cx);
                                        }
                                    },
                                )),
                            )
                            .child(
                                control(
                                    p,
                                    SharedString::from(format!("stop-{id}")),
                                    "停止",
                                    false,
                                    !busy && running,
                                )
                                .on_click(cx.listener(
                                    move |v, _, _, cx| {
                                        if running {
                                            v.lifecycle("stop", stop.clone(), false, cx);
                                        }
                                    },
                                )),
                            )
                            .when_some(serial, |row, serial| {
                                row.child(
                                    control(
                                        p,
                                        SharedString::from(format!("mirror-{id}")),
                                        "投屏",
                                        false,
                                        true,
                                    )
                                    .on_click(cx.listener(
                                        move |v, _, w, cx| {
                                            if let Err(e) = crate::open_device(
                                                AdbDevice {
                                                    serial: serial.clone(),
                                                    status: "device".into(),
                                                    model: Some("Android Emulator".into()),
                                                    usb: false,
                                                },
                                                w,
                                                cx,
                                            ) {
                                                v.toasts.show(e.to_string(), cx);
                                            }
                                        },
                                    )),
                                )
                            })
                            .child(
                                control(
                                    p,
                                    SharedString::from(format!("remove-{id}")),
                                    "删除",
                                    false,
                                    !busy && !running,
                                )
                                .on_click(cx.listener(
                                    move |v, _, w, cx| v.confirm_remove(remove.clone(), w, cx),
                                )),
                            ),
                    )
            }))
    }
}

fn flow() -> Div {
    div().flex().flex_wrap().items_center().gap(px(8.))
}
fn note(p: Palette, text: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(12.))
        .text_color(rgb(p.muted))
        .child(text.into())
}
fn section(p: Palette, title: &'static str) -> Div {
    p.panel()
        .flex_none()
        .p(px(16.))
        .flex()
        .flex_col()
        .gap(px(12.))
        .child(
            div()
                .text_size(px(17.))
                .font_weight(FontWeight::SEMIBOLD)
                .child(title),
        )
}
fn input(p: Palette, state: &Entity<InputState>) -> Stateful<Div> {
    div()
        .id(("android-input", state.entity_id()))
        .min_w_0()
        .h(px(34.))
        .px(px(8.))
        .flex()
        .items_center()
        .rounded(px(CONTROL_RADIUS))
        .border_1()
        .border_color(p.divider())
        .bg(rgb(p.surface))
        .child(gpui_base::Input::new(state))
}
fn labeled(p: Palette, label: &'static str, state: &Entity<InputState>) -> Div {
    div()
        .min_w(px(110.))
        .flex()
        .flex_col()
        .gap(px(5.))
        .child(note(p, label))
        .child(
            input(p, state)
                .debug_selector(move || label.into())
                .aria_label(label),
        )
}
fn control(
    p: Palette,
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    primary: bool,
    enabled: bool,
) -> Stateful<Div> {
    let label = label.into();
    let selector = label.clone();
    action_button(p, id, label.clone(), primary)
        .debug_selector(move || selector.to_string())
        .h(px(32.))
        .px(px(12.))
        .child(div().min_w_0().truncate().child(label))
        .when(!enabled, |d| d.opacity(0.4).cursor_default())
        .capture_any_mouse_down(move |_, _, cx| {
            if !enabled {
                cx.stop_propagation();
            }
        })
        .capture_any_mouse_up(move |_, _, cx| {
            if !enabled {
                cx.stop_propagation();
            }
        })
}

fn toolbar_icon(p: Palette, id: &'static str, label: &'static str, glyph: Icon) -> Stateful<Div> {
    square_button(id, label, 32.)
        .debug_selector(move || id.into())
        .cursor_pointer()
        .hover(move |s| s.bg(rgb(p.tint)))
        .child(icon(glyph, 16., p.ink))
        .tooltip(move |_, cx| hint(label.into(), None, cx))
}

impl AndroidManager {
    fn toolbar(&self, p: Palette, compact: bool, cx: &mut Context<Self>) -> Div {
        let tabs = [
            (Screen::Devices, "android-devices", "虚拟设备"),
            (Screen::Create, "android-new", "创建"),
            (Screen::Images, "android-images", "系统镜像"),
            (Screen::Environment, "android-environment", "环境与目录"),
        ];
        let work = self.busy.as_ref().map(|(work, _)| work);
        let refresh = if self.screen == Screen::Images {
            "刷新镜像列表"
        } else {
            "刷新"
        };
        div()
            .flex()
            .flex_none()
            .items_center()
            .px(px(if compact { 10. } else { 16. }))
            .pb(px(10.))
            .pt(px(4.))
            .gap(px(if compact { 3. } else { 7. }))
            .child(
                toolbar_icon(p, "back-to-devices", "返回设备管理", Icon::Back)
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(Back))),
            )
            .children(tabs.into_iter().map(|(screen, id, label)| {
                control(p, id, label, self.screen == screen, true)
                    .when(compact, |d| d.px(px(8.)))
                    .aria_toggled((self.screen == screen).into())
                    .debug_selector(move || id.into())
                    .on_click(cx.listener(move |v, _, _, cx| {
                        v.screen = screen;
                        if screen == Screen::Images && !v.catalog.fetched {
                            v.fetch_images(cx);
                        }
                        cx.notify();
                    }))
            }))
            .child(div().flex_1())
            .child(
                toolbar_icon(p, "android-refresh", refresh, Icon::Refresh)
                    .when(work.is_some(), |d| d.opacity(0.4).cursor_default())
                    .on_click(cx.listener(|v, _, _, cx| {
                        if v.screen == Screen::Images {
                            v.fetch_images(cx);
                        } else {
                            v.refresh(cx);
                        }
                    })),
            )
            .child(
                control(
                    p,
                    "android-job",
                    work.map_or("操作日志", Work::label),
                    work.is_some(),
                    true,
                )
                .w(px(84.))
                .px(px(6.))
                .debug_selector(|| "android-job".into())
                .tooltip(|_, cx| hint("查看进度与操作日志".into(), None, cx))
                .on_click(cx.listener(|v, _, w, cx| v.open_panel(Panel::Log, w, cx))),
            )
            .child(
                toolbar_icon(p, "android-help", "虚拟设备帮助", Icon::Info)
                    .on_click(cx.listener(|v, _, w, cx| v.open_panel(Panel::Help, w, cx))),
            )
    }
}

impl Render for AndroidManager {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::get(cx);
        let content = match self.screen {
            Screen::Images => self.image_browser(p, cx).into_any_element(),
            screen => {
                let (id, page) = match screen {
                    Screen::Devices => ("android-device-body", self.device_list(p, cx)),
                    Screen::Create => ("android-create-body", self.creation(p, cx)),
                    Screen::Environment => ("android-environment-body", self.environment(p, cx)),
                    Screen::Images => unreachable!(),
                };
                div()
                    .id(id)
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px(px(16.))
                    .pb(px(16.))
                    .flex()
                    .flex_col()
                    .child(page)
                    .into_any_element()
            }
        };
        div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .text_size(px(13.))
            .child(self.toolbar(p, w.viewport_size().width < px(600.), cx))
            .child(content)
            .when_some(self.panel, |root, panel| {
                root.child(self.popup(panel, p, cx))
            })
    }
}
#[cfg(all(test, feature = "window-tests"))]
mod tests;
