use super::{AndroidManager, Screen, Update, Work, control, input, note};
use crate::style::*;
use droidpilot_device::android::{SystemImage, inspect_image};
use gpui::{prelude::*, *};
use gpui_base::input::InputState;
use std::ops::Range;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Scope {
    All,
    Available,
    Installed,
}

pub(super) struct Catalog {
    pub search: Entity<InputState>,
    pub scroll: UniformListScrollHandle,
    pub scope: Scope,
    pub fetched: bool,
}

impl Catalog {
    pub fn new(w: &mut Window, cx: &mut App) -> Self {
        Self {
            search: cx.new(|cx| InputState::new(w, cx).placeholder("搜索 API 或镜像类型")),
            scroll: UniformListScrollHandle::new(),
            scope: Scope::All,
            fetched: false,
        }
    }

    pub fn reset_scroll(&self) {
        self.scroll.scroll_to_item_strict(0, ScrollStrategy::Top);
    }
}

fn image_title(image: &SystemImage) -> String {
    if image.package.starts_with("custom:") {
        return format!("自定义 · {}", image.description);
    }
    match image.tag.as_str() {
        "default" => "Android 开源版 (AOSP)",
        "google_apis" => "Google APIs",
        "google_apis_playstore" => "Google Play",
        "google_apis_ps16k" => "Google APIs · 16 KB",
        "google_apis_playstore_ps16k" => "Google Play · 16 KB",
        "google_apis_tablet" => "Google APIs · 平板",
        "google_apis_playstore_tablet" => "Google Play · 平板",
        "android-wear" => "Wear OS",
        "android-wear-signed" => "Wear OS · 签名版",
        "android-tv" => "Android TV",
        "google-tv" => "Google TV",
        "android-automotive" => "Android Automotive",
        "aosp_atd" => "AOSP · 自动化测试",
        "google_atd" => "Google APIs · 自动化测试",
        other => return other.replace(['-', '_'], " "),
    }
    .into()
}

impl AndroidManager {
    pub(super) fn replace_images(&mut self, mut images: Vec<SystemImage>, online: bool) {
        // A local refresh or import should not throw away the online catalog.
        if online {
            self.catalog.fetched = true;
        } else if self.catalog.fetched {
            for mut image in self.images.drain(..) {
                if !image.package.starts_with("custom:")
                    && !images.iter().any(|i| i.package == image.package)
                {
                    image.directory = None;
                    images.push(image);
                }
            }
        }
        self.images = images;
        if self.selected().is_none_or(|i| i.directory.is_none()) {
            self.selected_image = self
                .images
                .iter()
                .find(|i| i.directory.is_some())
                .map(|i| i.package.clone());
        }
    }

    pub(super) fn open_images(&mut self, scope: Scope, w: &mut Window, cx: &mut Context<Self>) {
        self.screen = Screen::Images;
        self.catalog.scope = scope;
        self.catalog
            .search
            .update(cx, |s, cx| s.set_value("", w, cx));
        self.catalog.reset_scroll();
        if scope != Scope::Installed && !self.catalog.fetched {
            self.fetch_images(cx);
        }
        cx.notify();
    }

    pub(super) fn fetch_images(&mut self, cx: &mut Context<Self>) {
        self.perform(
            Work::Fetch,
            |config, job| {
                let images = config.list_images(true, &job)?;
                Ok(Update {
                    message: format!("已更新系统镜像，共 {} 个版本", images.len()),
                    images: Some(images),
                    ..Default::default()
                })
            },
            cx,
        );
    }

    fn use_image(&mut self, package: &str, cx: &mut Context<Self>) {
        if self.busy.is_some() {
            return;
        }
        let Some(mut image) = self.images.iter().find(|i| i.package == package).cloned() else {
            return;
        };
        if image.directory.is_some() {
            self.selected_image = Some(image.package);
            self.screen = Screen::Create;
            cx.notify();
            return;
        }
        self.perform(
            Work::Download(image.package.clone()),
            move |config, job| {
                config.install_package(&image.package, &job)?;
                // Check the installed package locally. A second network request must
                // not be required to use a download that has already succeeded.
                let dir = config.sdk_dir.join(&image.package);
                let installed =
                    inspect_image(&dir).map_err(|e| format!("镜像安装检查失败 · {e}"))?;
                if installed.abi != image.abi {
                    return Err("安装的镜像架构与所选版本不匹配".into());
                }
                image.directory = Some(dir);
                Ok(Update {
                    message: format!("API {} 镜像已下载并选中", image.api),
                    downloaded: Some(image),
                    ..Default::default()
                })
            },
            cx,
        );
    }

    pub(super) fn finish_download(&mut self, image: SystemImage) {
        self.selected_image = Some(image.package.clone());
        if let Some(existing) = self.images.iter_mut().find(|i| i.package == image.package) {
            *existing = image;
        } else {
            self.images.push(image);
        }
        if self.screen == Screen::Images {
            self.screen = Screen::Create;
        }
    }

    fn image_row(&self, image: &SystemImage, p: Palette, cx: &mut Context<Self>) -> Stateful<Div> {
        let package = image.package.clone();
        let action_id = format!("android-use-{package}");
        let installed = image.directory.is_some();
        let selected = self.selected_image.as_ref() == Some(&package);
        let downloading = matches!(&self.busy, Some((Work::Download(id), _)) if id == &package);
        let label = if downloading {
            "下载中 · 取消"
        } else if selected {
            "已选用"
        } else if installed {
            "使用"
        } else {
            "下载并使用"
        };
        let detail = if package.starts_with("custom:") {
            image.label()
        } else {
            format!("{}   ·   {}", image.tag, image.abi)
        };
        let title = image_title(image);
        let tooltip = image.label();
        div()
            .id(SharedString::from(format!("android-row-{package}")))
            .w_full()
            .h(px(60.))
            .px(px(12.))
            .pr(px(17.))
            .flex()
            .items_center()
            .gap(px(12.))
            .border_b_1()
            .border_color(p.divider())
            .when(selected, |row| row.bg(alpha(p.accent, 0.07)))
            .hover(move |row| row.bg(alpha(p.ink, 0.045)))
            .child(
                div()
                    .w(px(104.))
                    .flex_none()
                    .text_size(px(13.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .truncate()
                    .child(format!("API {}", image.api)),
            )
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .gap(px(3.))
                    .child(
                        div()
                            .truncate()
                            .font_weight(FontWeight::MEDIUM)
                            .child(title),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_color(rgb(p.muted))
                            .text_size(px(11.))
                            .child(detail),
                    ),
            )
            .when(installed, |row| {
                row.child(dot(p.success()))
                    .child(note(p, "已安装").flex_none())
            })
            .tooltip(move |_, cx| hint(tooltip.clone().into(), None, cx))
            .child(
                control(
                    p,
                    SharedString::from(action_id.clone()),
                    label,
                    selected || downloading,
                    self.busy.is_none() || downloading,
                )
                .debug_selector(move || action_id.clone())
                .w(px(108.))
                .aria_label(format!("{label} {}", image.label()))
                .on_click(cx.listener(move |v, _, _, cx| {
                    if downloading {
                        v.cancel(cx);
                    } else {
                        v.use_image(&package, cx);
                    }
                })),
            )
    }

    pub(super) fn image_browser(&self, p: Palette, cx: &mut Context<Self>) -> Div {
        let query = self.catalog.search.read(cx).value().trim().to_lowercase();
        let mut visible = Vec::new();
        let mut installed = 0;
        let mut total = 0;
        for (index, image) in self.images.iter().enumerate() {
            if !query.is_empty() {
                let text = format!("{} {} {}", image_title(image), image.label(), image.package)
                    .to_lowercase();
                if !query.split_whitespace().all(|part| text.contains(part)) {
                    continue;
                }
            }
            let local = image.directory.is_some();
            installed += usize::from(local);
            total += 1;
            if match self.catalog.scope {
                Scope::All => true,
                Scope::Available => !local,
                Scope::Installed => local,
            } {
                visible.push(index);
            }
        }
        let tabs = [
            (Scope::All, "image-all", "全部", total),
            (
                Scope::Available,
                "image-available",
                "可下载",
                total - installed,
            ),
            (Scope::Installed, "image-installed", "已安装", installed),
        ];
        let mut list = div().relative().flex_1().min_h_0().overflow_hidden();
        if visible.is_empty() {
            let needs_fetch = !self.catalog.fetched && self.catalog.scope != Scope::Installed;
            let empty = if !query.is_empty() {
                "没有匹配的镜像"
            } else if self.catalog.scope == Scope::Installed {
                "暂无已安装镜像"
            } else {
                "暂无可下载镜像"
            };
            list = list.child(
                div()
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(10.))
                    .when_else(
                        needs_fetch,
                        |d| {
                            d.child(
                                control(
                                    p,
                                    "image-retry",
                                    if matches!(self.busy, Some((Work::Fetch, _))) {
                                        "获取中…"
                                    } else {
                                        "获取可下载版本"
                                    },
                                    true,
                                    self.busy.is_none(),
                                )
                                .on_click(cx.listener(|v, _, _, cx| v.fetch_images(cx))),
                            )
                        },
                        |d| d.child(note(p, empty)),
                    ),
            );
        } else {
            list = list
                .child(
                    uniform_list(
                        "android-image-options",
                        visible.len(),
                        cx.processor(move |v, range: Range<usize>, _, cx| {
                            range
                                .filter_map(|ix| v.images.get(visible[ix]))
                                .map(|image| v.image_row(image, p, cx))
                                .collect()
                        }),
                    )
                    .size_full()
                    .track_scroll(&self.catalog.scroll),
                )
                .child(tool_scrollbar(
                    &self.catalog.scroll.0.borrow().base_handle,
                    p,
                ));
        }
        div()
            .px(px(16.))
            .pb(px(12.))
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(
                p.panel()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .flex_none()
                            .gap(px(6.))
                            .p(px(10.))
                            .child(
                                input(p, &self.catalog.search)
                                    .flex_1()
                                    .aria_label("搜索 API 或镜像类型")
                                    .debug_selector(|| "image-search".into())
                                    .when(!query.is_empty(), |field| {
                                        field.child(
                                            square_button("image-clear", "清空搜索", 22.)
                                                .cursor_pointer()
                                                .debug_selector(|| "image-clear".into())
                                                .child(icon(Icon::Close, 13., p.muted))
                                                .on_click(cx.listener(|v, _, w, cx| {
                                                    v.catalog
                                                        .search
                                                        .update(cx, |s, cx| s.set_value("", w, cx));
                                                    v.catalog.reset_scroll();
                                                    cx.notify();
                                                })),
                                        )
                                    }),
                            )
                            .children(tabs.into_iter().map(|(scope, id, label, count)| {
                                let selected = self.catalog.scope == scope;
                                control(p, id, format!("{label} {count}"), selected, true)
                                    .debug_selector(move || id.into())
                                    .w(px(if scope == Scope::All { 72. } else { 84. }))
                                    .px(px(5.))
                                    .aria_toggled(selected.into())
                                    .on_click(cx.listener(move |v, _, _, cx| {
                                        v.catalog.scope = scope;
                                        v.catalog.reset_scroll();
                                        if scope != Scope::Installed && !v.catalog.fetched {
                                            v.fetch_images(cx);
                                        }
                                        cx.notify();
                                    }))
                            })),
                    )
                    .child(div().h(px(1.)).flex_none().bg(p.divider()))
                    .child(list),
            )
    }
}
