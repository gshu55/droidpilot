use crate::{
    Desktop,
    feedback::{self, Toasts},
    storage::{Entry, Location, computer_volumes},
    style::*,
    terminal::Terminal,
    transfers::{self, ApkChoice, Completion, State, Transfers},
};
use droidpilot_device::{AdbDevice, list_devices};
use gpui::{prelude::*, *};
use gpui_base::input::{InputEvent, InputState};
use std::{collections::HashSet, ops::Range, path::PathBuf};

#[cfg(all(test, feature = "window-tests", target_os = "windows"))]
#[path = "file_window_tests.rs"]
mod window_tests;

#[cfg(all(test, feature = "window-tests"))]
#[path = "host_file_panel_tests.rs"]
mod host_file_panel_tests;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Files,
    Terminal,
    Activity,
    Settings,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Side {
    Computer,
    Device,
}

struct Pane {
    focus: FocusHandle,
    // None is the computer's volume list, which cannot be a transfer destination.
    dir: Option<Location>,
    items: Vec<Entry>,
    selected: Option<Location>,
    generation: u64,
    loading: bool,
    error: Option<String>,
    scroll: UniformListScrollHandle,
}
impl Pane {
    fn new(dir: Location, focus: FocusHandle) -> Self {
        Self {
            focus,
            dir: Some(dir),
            items: vec![],
            selected: None,
            generation: 0,
            loading: false,
            error: None,
            scroll: Default::default(),
        }
    }
    fn selected_entry(&self) -> Option<&Entry> {
        self.items
            .iter()
            .find(|e| Some(&e.location) == self.selected.as_ref())
    }
}

#[derive(Clone, PartialEq, Eq)]
enum Edit {
    Folder(Location),
    Rename(Location),
}
struct NameEditor {
    side: Side,
    edit: Edit,
    field: Entity<InputState>,
    saving: bool,
    _subscription: Subscription,
}

struct PeerPicker {
    source: Location,
    devices: Option<Vec<AdbDevice>>,
    _scan: Task<()>,
}

pub struct DeviceTools {
    serial: String,
    tab: Tab,
    local: Pane,
    remote: Pane,
    queue: Entity<Transfers>,
    terminal: Option<Entity<Terminal>>,
    toasts: Toasts,
    local_volume: Option<Location>,
    editor: Option<NameEditor>,
    peers: Option<PeerPicker>,
}

impl DeviceTools {
    pub fn new(serial: &str, tab: Tab, w: &mut Window, cx: &mut Context<Self>) -> Self {
        let queue = Transfers::for_device(serial, cx);
        cx.observe(&queue, |v, _, cx| {
            if v.tab == Tab::Activity {
                cx.notify();
            }
        })
        .detach();
        cx.subscribe(&queue, |v: &mut Self, _, event: &Completion, cx| {
            v.toasts.show(event.message.clone(), cx);
        })
        .detach();
        let updates = cx.global::<Desktop>().directory_updates.clone();
        cx.subscribe(&updates, |v: &mut Self, _, dirs, cx| {
            if v.tab == Tab::Files {
                for side in [Side::Computer, Side::Device] {
                    if v.pane(side)
                        .dir
                        .as_ref()
                        .is_some_and(|dir| dirs.contains(dir))
                    {
                        v.load(side, false, cx);
                    }
                }
            }
        })
        .detach();
        let toasts = Toasts::new(cx);
        if let Some(error) = cx.global::<Desktop>().preference_error.clone() {
            toasts.show(error, cx);
        }
        let prefs = &cx.global::<Desktop>().preferences;
        let mut view = Self {
            serial: serial.into(),
            tab,
            queue,
            local: Pane::new(
                Location::Computer(prefs.computer.clone()),
                cx.focus_handle(),
            ),
            remote: Pane::new(prefs.device(serial), cx.focus_handle()),
            terminal: None,
            toasts,
            local_volume: None,
            editor: None,
            peers: None,
        };
        view.select_tab(tab, w, cx);
        view
    }

    pub fn select_tab(&mut self, tab: Tab, w: &mut Window, cx: &mut Context<Self>) {
        self.tab = tab;
        self.peers = None;
        self.editor = None;
        if tab == Tab::Terminal {
            let term = self.terminal.get_or_insert_with(|| {
                cx.new(|cx| Terminal::new(Some(self.serial.clone()), w, cx))
            });
            w.focus(&term.read(cx).focus.clone(), cx);
        } else if tab == Tab::Files {
            self.reload(cx);
        }
        cx.notify();
    }

    fn pane(&self, side: Side) -> &Pane {
        match side {
            Side::Computer => &self.local,
            Side::Device => &self.remote,
        }
    }
    fn pane_mut(&mut self, side: Side) -> &mut Pane {
        match side {
            Side::Computer => &mut self.local,
            Side::Device => &mut self.remote,
        }
    }

    fn device_dir(&self) -> Location {
        self.remote
            .dir
            .clone()
            .expect("device pane always has a directory")
    }

    pub fn reload(&mut self, cx: &mut Context<Self>) {
        if self.tab == Tab::Files {
            for side in [Side::Computer, Side::Device] {
                self.load(side, false, cx);
            }
        }
        cx.notify();
    }

    fn load(&mut self, side: Side, reveal_selection: bool, cx: &mut Context<Self>) {
        let pane = self.pane_mut(side);
        pane.generation += 1;
        let generation = pane.generation;
        pane.loading = true;
        let dir = pane.dir.clone();
        let list = cx.background_executor().spawn(async move {
            match dir {
                Some(dir) => dir.list(),
                None => computer_volumes(),
            }
        });
        cx.spawn(async move |view, cx| {
            let result = list.await;
            let _ = view.update(cx, |v, cx| {
                let pane = v.pane_mut(side);
                if pane.generation != generation {
                    return;
                }
                pane.loading = false;
                match result {
                    Ok(entries) => {
                        pane.items = entries;
                        if let Some(ix) = pane
                            .items
                            .iter()
                            .position(|e| Some(&e.location) == pane.selected.as_ref())
                        {
                            if reveal_selection {
                                pane.scroll.scroll_to_item(ix, ScrollStrategy::Nearest);
                            }
                        } else {
                            pane.selected = None;
                        }
                        pane.error = None;
                    }
                    Err(e) => {
                        pane.items.clear();
                        pane.selected = None;
                        pane.error = Some(e);
                    }
                }
                if let Some(editor) = &v.editor
                    && editor.side == side
                    && !editor.saving
                    && let Edit::Rename(source) = &editor.edit
                    && v.pane(side).selected.as_ref() != Some(source)
                {
                    v.editor = None;
                }
                if side == Side::Device
                    && v.peers
                        .as_ref()
                        .is_some_and(|p| Some(&p.source) != v.remote.selected.as_ref())
                {
                    v.peers = None;
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn navigate(&mut self, side: Side, dir: Option<Location>, cx: &mut Context<Self>) {
        if side == Side::Device && dir.is_none() {
            return;
        }
        let pane = self.pane_mut(side);
        pane.dir = dir;
        pane.selected = None;
        pane.items.clear();
        pane.error = None;
        pane.scroll = Default::default();
        self.peers = None;
        if self.editor.as_ref().is_some_and(|e| e.side == side) {
            self.editor = None;
        }
        self.load(side, false, cx);
    }

    fn save_directory(&mut self, dir: Location, cx: &mut Context<Self>) {
        let mut prefs = cx.global::<Desktop>().preferences.clone();
        prefs.set_directory(&dir);
        let message = match crate::save_preferences(prefs, cx) {
            Ok(()) => format!("接收位置已保存 · {}", dir.label()),
            Err(err) => format!("接收位置保存失败 · {err}"),
        };
        self.toasts.show(message, cx);
        cx.notify();
    }

    fn pick_folder(&mut self, save: bool, cx: &mut Context<Self>) {
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("选择电脑目录".into()),
        });
        cx.spawn(async move |view, cx| {
            let Ok(result) = picker.await else { return };
            let _ = view.update(cx, |v, cx| match result {
                Ok(Some(paths)) if !paths.is_empty() => {
                    let dir = Location::Computer(paths[0].clone());
                    v.navigate(Side::Computer, Some(dir.clone()), cx);
                    if save {
                        v.save_directory(dir, cx);
                    }
                }
                Err(e) => {
                    v.toasts.show(e.to_string(), cx);
                    cx.notify();
                }
                _ => {}
            });
        })
        .detach();
    }

    fn receive(&mut self, paths: Vec<PathBuf>, dir: Location, cx: &mut Context<Self>) {
        let count = paths.len();
        if transfers::receive(paths, dir, &self.queue, cx) {
            self.select_activity();
        }
        self.toasts.show(format!("已加入传输 · {count} 项"), cx);
        cx.notify();
    }

    fn pick_files(&mut self, cx: &mut Context<Self>) {
        let dir = self.device_dir();
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("选择要发送的文件".into()),
        });
        cx.spawn(async move |view, cx| {
            let Ok(result) = picker.await else { return };
            let _ = view.update(cx, |v, cx| match result {
                Ok(Some(paths)) => v.receive(paths, dir, cx),
                Err(e) => {
                    v.toasts.show(e.to_string(), cx);
                    cx.notify();
                }
                _ => {}
            });
        })
        .detach();
    }

    fn copy_to(&mut self, source: Location, directory: Location, cx: &mut Context<Self>) {
        if transfers::submit_files([source], directory, &self.queue, cx) {
            self.select_activity();
        }
        self.toasts.show("已加入传输", cx);
        cx.notify();
    }

    fn copy_file(&mut self, side: Side, cx: &mut Context<Self>) {
        let Some(source) = self.pane(side).selected.clone() else {
            return;
        };
        let name = source.name();
        let message = match transfers::copy_file(source, cx) {
            Ok(()) => format!("已复制「{name}」"),
            Err(error) => error,
        };
        self.toasts.show(message, cx);
        cx.notify();
    }

    fn paste_files(&mut self, side: Side, cx: &mut Context<Self>) {
        let Some(directory) = self.pane(side).dir.clone() else {
            return;
        };
        let paste = transfers::read_paste(cx);
        cx.spawn(async move |view, cx| {
            let content = paste.await;
            let _ = view.update(cx, |view, cx| {
                let message = match content {
                    transfers::Paste::Files(sources) => {
                        let count = sources.len();
                        if transfers::submit_files(sources, directory, &view.queue, cx) {
                            view.select_activity();
                        }
                        format!("已加入传输 · {count} 项")
                    }
                    transfers::Paste::Text(_) => "剪贴板中没有可粘贴的文件".into(),
                };
                view.toasts.show(message, cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn select_activity(&mut self) {
        self.tab = Tab::Activity;
        self.peers = None;
        self.editor = None;
    }

    fn choose_peer(&mut self, cx: &mut Context<Self>) {
        let Some(source) = self.remote.selected.clone() else {
            return;
        };
        let scan = cx.background_executor().spawn(async { list_devices() });
        let task = cx.spawn(async move |view, cx| {
            let result = scan.await;
            let _ = view.update(cx, |v, cx| {
                match result {
                    Ok(devices) => {
                        if let Some(picker) = &mut v.peers {
                            picker.devices = Some(devices);
                        }
                    }
                    Err(e) => {
                        v.peers = None;
                        v.toasts.show(e, cx);
                    }
                }
                cx.notify();
            });
        });
        self.peers = Some(PeerPicker {
            source,
            devices: None,
            _scan: task,
        });
        cx.notify();
    }

    fn edit(&mut self, side: Side, edit: Edit, w: &mut Window, cx: &mut Context<Self>) {
        if side == Side::Device {
            self.peers = None;
        }
        if let Edit::Rename(source) = &edit
            && let Some(ix) = self
                .pane(side)
                .items
                .iter()
                .position(|e| &e.location == source)
        {
            self.pane(side)
                .scroll
                .scroll_to_item(ix, ScrollStrategy::Nearest);
        }
        if let Some(editor) = &self.editor
            && editor.edit == edit
        {
            editor.field.focus_handle(cx).focus(w, cx);
            cx.notify();
            return;
        }
        let value = match &edit {
            Edit::Folder(_) => String::new(),
            Edit::Rename(file) => file.name(),
        };
        let field = cx.new(|cx| {
            InputState::new(w, cx)
                .default_value(value)
                .placeholder("输入名称")
        });
        let sub = cx.subscribe_in(&field, w, |v, _, e: &InputEvent, w, cx| {
            if matches!(e, InputEvent::PressEnter { .. }) {
                v.commit_edit(w, cx);
            }
        });
        field.update(cx, |s, cx| {
            s.focus(w, cx);
            s.select_all(w, cx);
        });
        self.editor = Some(NameEditor {
            side,
            edit,
            field,
            saving: false,
            _subscription: sub,
        });
        cx.notify();
    }

    fn cancel_edit(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(editor) = &self.editor
            && !editor.saving
        {
            w.focus(&self.pane(editor.side).focus, cx);
            self.editor = None;
            cx.notify();
        }
    }

    fn commit_edit(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = self.editor.as_mut().filter(|e| !e.saving) else {
            return;
        };
        let side = editor.side;
        let field = editor.field.clone();
        let name = field.read(cx).value().to_string();
        editor.saving = true;
        field.update(cx, |s, cx| s.set_readonly(true, cx));
        let edit = editor.edit.clone();
        let operation = cx.background_executor().spawn(async move {
            match edit {
                Edit::Folder(dir) => {
                    let folder = dir.child(&name)?;
                    folder.mkdir()?;
                    Ok(folder)
                }
                Edit::Rename(file) => file.rename(&name),
            }
        });
        cx.spawn_in(w, async move |view, cx| {
            let result = operation.await;
            let _ = view.update_in(cx, |v, w, cx| {
                let active = v.editor.as_ref().is_some_and(|e| e.field == field);
                match result {
                    Ok(dest) => {
                        if active {
                            if field.focus_handle(cx).is_focused(w) {
                                w.focus(&v.pane(side).focus, cx);
                            }
                            v.pane_mut(side).selected = Some(dest.clone());
                            v.editor = None;
                            v.toasts.show(format!("已保存 · {}", dest.name()), cx);
                        }
                        if v.tab == Tab::Files && v.pane(side).dir == dest.parent() {
                            v.load(side, active, cx);
                        }
                    }
                    Err(error) => {
                        if let Some(editor) = v.editor.as_mut().filter(|e| e.field == field) {
                            editor.saving = false;
                            field.update(cx, |s, cx| s.set_readonly(false, cx));
                        }
                        v.toasts.show(error, cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn name_controls(&self, editor: &NameEditor, theme: Palette, cx: &mut Context<Self>) -> Div {
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .gap(px(5.))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_action(cx.listener(|v, _: &gpui_base::input::Escape, w, cx| v.cancel_edit(w, cx)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h(px(27.))
                    .px(px(6.))
                    .flex()
                    .items_center()
                    .rounded(px(CONTROL_RADIUS))
                    .border_1()
                    .border_color(rgb(theme.accent))
                    .bg(rgb(theme.surface))
                    .child(gpui_base::Input::new(&editor.field)),
            )
            .child(
                button(theme, "save-name", "保存", Icon::Check, true)
                    .h(px(25.))
                    .px(px(6.))
                    .when(editor.saving, |b| b.opacity(0.5))
                    .on_click(cx.listener(|v, _, w, cx| v.commit_edit(w, cx))),
            )
            .child(
                small_action(theme, "cancel-name", "取消")
                    .when(editor.saving, |b| b.opacity(0.5))
                    .on_click(cx.listener(|v, _, w, cx| v.cancel_edit(w, cx))),
            )
    }

    fn remove(&mut self, entry: Entry, w: &mut Window, cx: &mut Context<Self>) {
        let detail = match &entry.location {
            Location::Computer(_) => format!("电脑 · {}", entry.location.label()),
            Location::Device { serial, path } => format!("{serial} · {path}"),
        };
        let prompt = feedback::confirm(
            if entry.directory {
                "删除这个空文件夹？"
            } else {
                "删除这个文件？"
            },
            &detail,
            "取消",
            "删除",
            w,
            cx,
        );
        cx.spawn(async move |view, cx| {
            if prompt.await {
                let result = cx
                    .background_executor()
                    .spawn(async move { entry.location.remove(entry.directory) })
                    .await;
                let _ = view.update(cx, |v, cx| match result {
                    Ok(()) => {
                        v.toasts.show("已删除", cx);
                        v.reload(cx);
                    }
                    Err(error) => v.toasts.show(error, cx),
                });
            }
        })
        .detach();
    }

    fn tab_button(
        &self,
        tab: Tab,
        label: &'static str,
        glyph: Icon,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let theme = Palette::get(cx);
        let selected = self.tab == tab;
        let color = if selected { theme.accent } else { theme.muted };
        div()
            .id(label)
            .flex()
            .flex_none()
            .h_full()
            .items_center()
            .gap(px(6.))
            .px(px(11.))
            .border_b_2()
            .border_color(rgb(if selected {
                theme.accent
            } else {
                theme.surface
            }))
            .text_size(px(13.))
            .text_color(rgb(color))
            .font_weight(FontWeight::SEMIBOLD)
            .hover(move |s| s.bg(rgb(theme.tint)))
            .cursor_pointer()
            .child(icon(glyph, 16., color))
            .child(label)
            .on_click(cx.listener(move |v, _, w, cx| v.select_tab(tab, w, cx)))
    }

    fn file_pane(&self, side: Side, cx: &mut Context<Self>) -> Div {
        let theme = Palette::get(cx);
        let pane = self.pane(side);
        let local = side == Side::Computer;
        let volumes = pane.dir.is_none();
        let id = if local { "computer" } else { "android" };
        let item_count = pane.items.len();
        let rows = uniform_list(
            id,
            item_count,
            cx.processor(move |v, range: Range<usize>, _, cx| {
                range
                    .filter_map(|ix| {
                        let pane = v.pane(side);
                        let entry = pane.items.get(ix)?;
                        let selected = pane.selected.as_ref() == Some(&entry.location);
                        let dir = entry.directory;
                        let dest = entry.location.clone();
                        let row = div()
                            .id((id, ix))
                            .debug_selector(|| format!("{id}-entry-{ix}"))
                            .w_full()
                            .flex()
                            .items_center()
                            .gap(px(9.))
                            .h(px(33.))
                            .px(px(12.))
                            .bg(rgb(if selected { theme.tint } else { theme.surface }))
                            .child(icon(
                                if volumes {
                                    Icon::Drive
                                } else if dir {
                                    Icon::Folder
                                } else {
                                    Icon::File
                                },
                                16.,
                                if dir { theme.accent } else { theme.muted },
                            ));
                        if let Some(editor) = &v.editor
                            && let Edit::Rename(source) = &editor.edit
                            && source == &dest
                        {
                            return Some(row.child(v.name_controls(editor, theme, cx)));
                        }
                        let name = if volumes { dest.label() } else { dest.name() };
                        let note = if dir {
                            String::new()
                        } else if let Some(bytes) = entry.bytes {
                            bytes_label(bytes)
                        } else {
                            std::path::Path::new(&name)
                                .extension()
                                .and_then(|s| s.to_str())
                                .map(|s| s.to_uppercase())
                                .unwrap_or_default()
                        };
                        Some(
                            row.cursor_pointer()
                                .when(!selected, |d| d.hover(move |s| s.bg(rgb(theme.paper))))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(px(13.))
                                        .child(name),
                                )
                                .child(
                                    div()
                                        .flex_none()
                                        .text_color(rgb(theme.muted))
                                        .text_size(px(10.))
                                        .child(note),
                                )
                                .on_click(cx.listener(move |v, e: &ClickEvent, _, cx| {
                                    if volumes {
                                        v.local_volume = Some(dest.clone());
                                        v.navigate(side, Some(dest.clone()), cx);
                                    } else if dir && e.click_count() >= 2 {
                                        v.navigate(side, Some(dest.clone()), cx);
                                    } else {
                                        if v.editor.as_ref().is_some_and(|editor| {
                                            editor.side == side
                                                && matches!(editor.edit, Edit::Rename(_))
                                        }) {
                                            v.editor = None;
                                        }
                                        if side == Side::Device {
                                            v.peers = None;
                                        }
                                        let selection = &mut v.pane_mut(side).selected;
                                        *selection = (selection.as_ref() != Some(&dest))
                                            .then(|| dest.clone());
                                        cx.notify();
                                    }
                                })),
                        )
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(&pane.scroll)
        .flex_1()
        .min_h_0();
        let current = pane.dir.clone();
        let parent = current
            .as_ref()
            .filter(|dir| !local || Some(*dir) != self.local_volume.as_ref())
            .and_then(Location::parent);
        let can_go_up = parent.is_some() || (local && !volumes);
        let selected = pane.selected_entry().cloned();
        let destination = if local {
            &self.remote.dir
        } else {
            &self.local.dir
        };
        let transfer = selected
            .as_ref()
            .map(|entry| entry.location.clone())
            .zip(destination.clone());
        div()
            .track_focus(&pane.focus)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |v, _, w, cx| w.focus(&v.pane(side).focus, cx)),
            )
            .on_key_down(cx.listener(move |v, e: &KeyDownEvent, w, cx| {
                let key = &e.keystroke;
                let mods = key.modifiers;
                if !v.pane(side).focus.is_focused(w)
                    || mods.shift
                    || mods.alt
                    || !(if cfg!(target_os = "macos") {
                        mods.platform
                    } else {
                        mods.control
                    })
                {
                    return;
                }
                match key.key.as_str() {
                    "c" => v.copy_file(side, cx),
                    "v" if !e.is_held => v.paste_files(side, cx),
                    "v" => {}
                    _ => return,
                }
                w.prevent_default();
                cx.stop_propagation();
            }))
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .bg(rgb(theme.surface))
            .border_1()
            .border_color(rgb(theme.line))
            .rounded(px(CONTROL_RADIUS))
            .overflow_hidden()
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .h(px(48.))
                    .gap(px(8.))
                    .px(px(12.))
                    .child(icon(
                        if local { Icon::Computer } else { Icon::Phone },
                        19.,
                        theme.ink,
                    ))
                    .child(
                        div()
                            .flex_1()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(px(15.))
                            .child(if local { "电脑" } else { "设备" }),
                    )
                    .when(local, |d| {
                        d.child(
                            small_action(theme, "choose-local", "选择目录")
                                .on_click(cx.listener(|v, _, _, cx| v.pick_folder(false, cx))),
                        )
                    })
                    .when_some(current.clone(), |d, make_folder| {
                        d.child(
                            small_action(
                                theme,
                                if local { "new-pc" } else { "new-phone" },
                                "新建文件夹",
                            )
                            .on_click(cx.listener(
                                move |v, _, w, cx| {
                                    v.edit(side, Edit::Folder(make_folder.clone()), w, cx)
                                },
                            )),
                        )
                    }),
            )
            .child(
                div()
                    .flex_none()
                    .h(px(33.))
                    .flex()
                    .items_center()
                    .px(px(9.))
                    .gap(px(7.))
                    .bg(rgb(theme.paper))
                    .border_y_1()
                    .border_color(rgb(theme.line))
                    .child(
                        square_button(if local { "up-pc" } else { "up-phone" }, "上一级目录", 25.)
                            .child(icon(
                                Icon::Up,
                                14.,
                                if can_go_up { theme.ink } else { theme.muted },
                            ))
                            .when(can_go_up, |d| {
                                d.cursor_pointer()
                                    .hover(move |s| s.bg(rgb(theme.line)))
                                    .on_click(cx.listener(move |v, _, _, cx| {
                                        v.navigate(side, parent.clone(), cx)
                                    }))
                            }),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .truncate()
                            .text_size(px(11.))
                            .text_color(rgb(theme.muted))
                            .child(
                                current
                                    .as_ref()
                                    .map(Location::label)
                                    .unwrap_or_else(|| "此电脑".into()),
                            ),
                    ),
            )
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .when(item_count > 0, |d| d.child(rows))
                    .when(item_count == 0, |d| {
                        d.child(
                            div()
                                .flex_1()
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_center()
                                .p(px(12.))
                                .text_size(px(12.))
                                .text_color(rgb(theme.muted))
                                .child(pane.error.clone().unwrap_or_else(|| {
                                    if pane.loading {
                                        "正在读取…".into()
                                    } else if volumes {
                                        "没有可用磁盘".into()
                                    } else {
                                        "此文件夹为空".into()
                                    }
                                })),
                        )
                    })
                    .when(!local, |d| d.child(self.toasts.clone())),
            )
            .child(
                div()
                    .flex_none()
                    .h(px(35.))
                    .flex()
                    .items_center()
                    .px(px(7.))
                    .gap(px(3.))
                    .border_t_1()
                    .border_color(rgb(theme.line))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(11.))
                            .text_color(rgb(theme.muted))
                            .child(format!("{item_count} 项")),
                    )
                    .child(
                        file_action(
                            theme,
                            if local { "from-pc" } else { "to-pc" },
                            "传输",
                            transfer.is_some(),
                        )
                        .when_some(transfer, |b, (source, directory)| {
                            b.on_click(cx.listener(move |v, _, _, cx| {
                                v.copy_to(source.clone(), directory.clone(), cx)
                            }))
                        }),
                    )
                    .when(!local, |d| {
                        d.child(
                            file_action(theme, "to-peer", "发送到其他设备", selected.is_some())
                                .when(selected.is_some(), |b| {
                                    b.on_click(cx.listener(|v, _, _, cx| v.choose_peer(cx)))
                                }),
                        )
                    })
                    .child(
                        file_action(
                            theme,
                            if local { "paste-pc" } else { "paste-phone" },
                            "粘贴",
                            !volumes,
                        )
                        .when(!volumes, |b| {
                            b.on_click(cx.listener(move |v, _, _, cx| v.paste_files(side, cx)))
                        }),
                    )
                    .child(
                        file_action(
                            theme,
                            if local { "copy-pc" } else { "copy-phone" },
                            "复制",
                            selected.is_some(),
                        )
                        .when(selected.is_some(), |b| {
                            b.on_click(cx.listener(move |v, _, _, cx| v.copy_file(side, cx)))
                        }),
                    )
                    .child(
                        file_action(
                            theme,
                            if local { "rename-pc" } else { "rename-phone" },
                            "重命名",
                            selected.is_some(),
                        )
                        .when_some(
                            selected.as_ref().map(|e| e.location.clone()),
                            |b, source| {
                                b.on_click(cx.listener(move |v, _, w, cx| {
                                    v.edit(side, Edit::Rename(source.clone()), w, cx)
                                }))
                            },
                        ),
                    )
                    .child(
                        file_action(
                            theme,
                            if local { "remove-pc" } else { "remove-phone" },
                            "删除",
                            selected.is_some(),
                        )
                        .when_some(selected, |b, entry| {
                            b.on_click(
                                cx.listener(move |v, _, w, cx| v.remove(entry.clone(), w, cx)),
                            )
                        }),
                    ),
            )
            .when_some(self.peers.as_ref().filter(|_| !local), |d, picker| {
                d.child(self.peer_list(picker, theme, cx))
            })
    }

    fn files(&self, cx: &mut Context<Self>) -> Div {
        let theme = Palette::get(cx);
        div()
            .flex()
            .flex_col()
            .size_full()
            .gap(px(10.))
            .p(px(14.))
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        button(theme, "pick-files", "选择文件发送", Icon::Upload, true)
                            .on_click(cx.listener(|v, _, _, cx| v.pick_files(cx))),
                    )
                    .child(
                        button(theme, "reload-files", "刷新", Icon::Refresh, false)
                            .on_click(cx.listener(|v, _, _, cx| v.reload(cx))),
                    )
                    .child(
                        div()
                            .flex_1()
                            .text_right()
                            .text_size(px(11.))
                            .text_color(rgb(theme.muted))
                            .child(if self.local.dir.is_none() {
                                "单击打开磁盘，双击打开文件夹"
                            } else {
                                "双击打开文件夹"
                            }),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .gap(px(10.))
                    .child(self.file_pane(Side::Computer, cx))
                    .child(self.file_pane(Side::Device, cx)),
            )
            .when_some(
                self.editor
                    .as_ref()
                    .filter(|e| matches!(e.edit, Edit::Folder(_))),
                |d, editor| {
                    d.child(
                        div()
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .p(px(10.))
                            .rounded(px(CONTROL_RADIUS))
                            .bg(rgb(theme.surface))
                            .child("新建文件夹")
                            .child(self.name_controls(editor, theme, cx)),
                    )
                },
            )
    }

    fn peer_list(
        &self,
        picker: &PeerPicker,
        theme: Palette,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let devices = picker.devices.as_deref().unwrap_or_default();
        let labels = crate::device_id::labels(devices);
        let targets = devices
            .iter()
            .filter(|d| d.serial != self.serial && d.status == "device");
        div()
            .id("peer-list")
            .flex_none()
            .max_h(px(132.))
            .overflow_y_scroll()
            .px(px(10.))
            .py(px(6.))
            .bg(rgb(theme.surface))
            .border_t_1()
            .border_color(rgb(theme.line))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(match picker.devices.as_deref() {
                        None => "正在查找设备…",
                        Some(_) if targets.clone().next().is_none() => "没有其他在线设备",
                        Some(_) => "选择接收设备",
                    })
                    .child(
                        small_action(theme, "cancel-peer", "关闭").on_click(cx.listener(
                            |v, _, _, cx| {
                                v.peers = None;
                                cx.notify();
                            },
                        )),
                    ),
            )
            .children(targets.map(|p| {
                let dir = cx.global::<Desktop>().preferences.device(&p.serial);
                let source = picker.source.clone();
                div()
                    .id(SharedString::from(format!("peer-{}", p.serial)))
                    .role(Role::Button)
                    .aria_label(format!("发送到 {} · {}", p.serial, dir.label()))
                    .cursor_pointer()
                    .flex()
                    .flex_col()
                    .py(px(5.))
                    .text_size(px(12.))
                    .text_color(rgb(theme.accent))
                    .hover(move |s| s.bg(rgb(theme.tint)))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(7.))
                            .child(crate::device_id::serial_label(
                                &p.serial,
                                &labels[p.serial.as_str()],
                                theme,
                            ))
                            .child(
                                div()
                                    .truncate()
                                    .child(p.model.clone().unwrap_or_else(|| "Android".into())),
                            ),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_color(rgb(theme.muted))
                            .text_size(px(11.))
                            .child(dir.label()),
                    )
                    .on_click(cx.listener(move |v, _, _, cx| {
                        let current = v.peers.take().is_some_and(|picker| picker.source == source);
                        if current && v.remote.selected.as_ref() == Some(&source) {
                            v.copy_to(source.clone(), dir.clone(), cx);
                        } else {
                            cx.notify();
                        }
                    }))
            }))
    }

    fn confirm_history_removal(&self, id: Option<u64>, w: &mut Window, cx: &mut Context<Self>) {
        let mut history = self
            .queue
            .read(cx)
            .records
            .iter()
            .filter(|r| r.state.is_history());
        let (ids, title, detail, button) = if let Some(id) = id {
            let Some(record) = history.find(|r| r.id == id) else {
                return;
            };
            (
                HashSet::from([id]),
                "删除这条传输记录？",
                record.name.clone(),
                "删除",
            )
        } else {
            let ids: HashSet<_> = history.map(|r| r.id).collect();
            if ids.is_empty() {
                return;
            }
            let detail = format!(
                "移除本设备的 {} 条已结束记录，保留文件和待处理任务。",
                ids.len()
            );
            (ids, "清空传输记录？", detail, "清空")
        };
        let answer = feedback::confirm(title, &detail, "取消", button, w, cx);
        let queue = self.queue.clone();
        let toasts = self.toasts.clone();
        cx.spawn(async move |_, cx| {
            if answer.await {
                let count = queue.update(cx, |q, cx| q.remove_history(&ids, cx));
                cx.update(|cx| toasts.show(format!("已移除 {count} 条传输记录"), cx));
            }
        })
        .detach();
    }

    fn activity(&self, cx: &mut Context<Self>) -> Div {
        let theme = Palette::get(cx);
        let queue = self.queue.read(cx);
        let has_history = queue.records.iter().any(|r| r.state.is_history());
        let records = queue
            .records
            .iter()
            .rev()
            .map(|r| {
                let (status, detail, color) = match &r.state {
                    State::ChooseApk(_) => ("等待选择", r.target.clone(), theme.accent),
                    State::Queued(_) => ("排队中", r.target.clone(), theme.muted),
                    State::Running => ("进行中", r.target.clone(), theme.accent),
                    State::Skipped => ("已取消", r.target.clone(), theme.muted),
                    State::Finished(Ok(dst)) => ("已完成", dst.clone(), theme.ink),
                    State::Finished(Err(e)) => ("失败", format!("{} · {e}", r.target), theme.ink),
                };
                let id = r.id;
                div()
                    .flex()
                    .flex_col()
                    .gap(px(5.))
                    .px(px(16.))
                    .py(px(10.))
                    .border_b_1()
                    .border_color(rgb(theme.line))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .child(icon(Icon::File, 16., theme.muted))
                            .child(
                                div()
                                    .flex_1()
                                    .truncate()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(r.name.clone()),
                            )
                            .child(
                                div()
                                    .text_color(rgb(color))
                                    .text_size(px(12.))
                                    .child(status),
                            )
                            .when(r.state.is_history(), |row| {
                                row.child(
                                    square_button(
                                        ("remove-transfer", id as usize),
                                        "删除传输记录",
                                        28.,
                                    )
                                    .cursor_pointer()
                                    .tooltip(|_, cx| hint("删除传输记录".into(), None, cx))
                                    .hover(move |s| s.bg(rgb(theme.tint)))
                                    .child(icon(Icon::Trash, 15., theme.muted))
                                    .on_click(cx.listener(
                                        move |v, _, w, cx| {
                                            v.confirm_history_removal(Some(id), w, cx)
                                        },
                                    )),
                                )
                            }),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(rgb(theme.muted))
                            .child(detail),
                    )
                    .when(matches!(r.state, State::ChooseApk(_)), |d| {
                        d.child(
                            div().flex().gap(px(7.)).children(
                                [
                                    ("安装", Icon::Check, ApkChoice::Install),
                                    ("仅传文件", Icon::Upload, ApkChoice::Send),
                                    ("取消", Icon::Close, ApkChoice::Cancel),
                                ]
                                .into_iter()
                                .map(|(label, glyph, choice)| {
                                    button(
                                        theme,
                                        (label, id as usize),
                                        label,
                                        glyph,
                                        matches!(choice, ApkChoice::Install),
                                    )
                                    .on_click(cx.listener(
                                        move |v, _, _, cx| {
                                            v.queue.update(cx, |q, cx| q.decide(id, choice, cx))
                                        },
                                    ))
                                }),
                            ),
                        )
                    })
            })
            .collect::<Vec<_>>();
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(theme.surface))
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px(px(16.))
                    .py(px(6.))
                    .border_b_1()
                    .border_color(rgb(theme.line))
                    .child(format!("{} 条记录", records.len()))
                    .child(
                        button(theme, "clear-history", "清空记录", Icon::Trash, false)
                            .when(!has_history, |b| b.opacity(0.45))
                            .when(has_history, |b| {
                                b.on_click(
                                    cx.listener(|v, _, w, cx| {
                                        v.confirm_history_removal(None, w, cx)
                                    }),
                                )
                            }),
                    ),
            )
            .child(
                div()
                    .id("history")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .when(records.is_empty(), |d| {
                        d.child(
                            div()
                                .p(px(24.))
                                .text_color(rgb(theme.muted))
                                .child("暂无传输记录"),
                        )
                    })
                    .children(records),
            )
    }

    fn settings(&self, cx: &mut Context<Self>) -> Div {
        let theme = Palette::get(cx);
        let prefs = &cx.global::<Desktop>().preferences;
        let local = self.local.dir.clone();
        let remote = self.device_dir();
        let computer_row = settings_row(
            theme,
            "电脑",
            prefs.computer.display().to_string(),
            Icon::Computer,
        )
        .child(
            button(theme, "choose-destination", "选择目录", Icon::Folder, false)
                .on_click(cx.listener(|v, _, _, cx| v.pick_folder(true, cx))),
        )
        .child(
            small_action(theme, "use-local", "使用左栏目录")
                .when(local.is_none(), |b| b.opacity(0.48))
                .when_some(local, |b, dir| {
                    b.on_click(cx.listener(move |v, _, _, cx| v.save_directory(dir.clone(), cx)))
                }),
        );
        let device_row = settings_row(
            theme,
            "这台设备",
            prefs.device(&self.serial).label(),
            Icon::Phone,
        )
        .child(
            button(theme, "use-device", "使用右栏目录", Icon::Check, false)
                .on_click(cx.listener(move |v, _, _, cx| v.save_directory(remote.clone(), cx))),
        )
        .child(
            small_action(theme, "browse-device", "浏览目录")
                .on_click(cx.listener(|v, _, w, cx| v.select_tab(Tab::Files, w, cx))),
        );
        div()
            .size_full()
            .flex()
            .flex_col()
            .p(px(22.))
            .gap(px(16.))
            .child(div().text_size(px(21.)).font_weight(FontWeight::SEMIBOLD).child("默认接收位置"))
            .child(computer_row)
            .child(device_row)
            .child(
                div()
                    .text_size(px(12.))
                    .text_color(rgb(theme.muted))
                    .child("拖入投屏窗口或从其他设备接收的文件会保存到设备默认目录。文件管理中的收发使用两栏当前打开的目录。"),
            )
    }
}

fn settings_row(theme: Palette, label: &str, value: String, glyph: Icon) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(10.))
        .p(px(14.))
        .rounded(px(CONTROL_RADIUS))
        .border_1()
        .border_color(rgb(theme.line))
        .bg(rgb(theme.surface))
        .child(icon(glyph, 21., theme.accent))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(5.))
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(label.to_owned()),
                )
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(rgb(theme.muted))
                        .child(value),
                ),
        )
}
fn small_action(theme: Palette, id: &'static str, label: &'static str) -> Stateful<Div> {
    file_action(theme, id, label, true)
}

fn file_action(
    theme: Palette,
    id: &'static str,
    label: &'static str,
    enabled: bool,
) -> Stateful<Div> {
    div()
        .id(id)
        .debug_selector(|| id.to_owned())
        .role(Role::Button)
        .aria_label(label)
        .flex_none()
        .text_size(px(11.))
        .text_color(rgb(if enabled { theme.accent } else { theme.muted }))
        .px(px(4.))
        .py(px(3.))
        .rounded(px(CONTROL_RADIUS))
        .when(enabled, |d| {
            d.cursor_pointer().hover(move |s| s.bg(rgb(theme.tint)))
        })
        .when(!enabled, |d| d.opacity(0.65))
        .child(label)
}
fn bytes_label(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.0} KB", bytes as f64 / 1024.)
    } else {
        format!("{:.1} MB", bytes as f64 / (1024. * 1024.))
    }
}

impl Render for DeviceTools {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Palette::get(cx);
        let body = match self.tab {
            Tab::Files => self.files(cx).into_any_element(),
            Tab::Activity => self.activity(cx).into_any_element(),
            Tab::Terminal => self.terminal.as_ref().unwrap().clone().into_any_element(),
            Tab::Settings => self.settings(cx).into_any_element(),
        };
        div()
            .id("device-tools")
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .bg(rgb(theme.paper))
            .text_color(rgb(theme.ink))
            .text_size(px(13.))
            .font_family(typeface())
            .when(self.tab == Tab::Files, |d| {
                d.drag_over::<ExternalPaths>(move |s, _, _, _| {
                    s.border_2().border_color(rgb(theme.accent))
                })
                .on_drop(cx.listener(|v, files: &ExternalPaths, _, cx| {
                    v.receive(files.paths().to_vec(), v.device_dir(), cx)
                }))
            })
            .child(
                div()
                    .h(px(47.))
                    .flex_none()
                    .px(px(9.))
                    .flex()
                    .items_center()
                    .border_b_1()
                    .border_color(rgb(theme.line))
                    .bg(rgb(theme.surface))
                    .child(self.tab_button(Tab::Files, "文件管理", Icon::Folder, cx))
                    .child(self.tab_button(Tab::Terminal, "终端", Icon::Terminal, cx))
                    .child(self.tab_button(Tab::Activity, "传输记录", Icon::Transfer, cx))
                    .child(self.tab_button(Tab::Settings, "接收位置", Icon::Settings, cx))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_right()
                            .truncate()
                            .px(px(7.))
                            .text_size(px(11.))
                            .text_color(rgb(theme.muted))
                            .child(self.serial.clone()),
                    ),
            )
            .child(div().flex_1().min_h_0().child(body))
            .when(self.tab != Tab::Files, |d| d.child(self.toasts.clone()))
    }
}
