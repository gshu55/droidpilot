use super::Mirror;
use crate::{
    Desktop,
    automation::{FrameSize, Next, Player, Recorder, RunOptions, Script, Step},
    control::Playback,
    style::*,
};
use gpui::{prelude::*, *};
use gpui_base::input::{InputEvent, InputState};
use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

#[derive(Default)]
pub(crate) struct ScriptLibrary {
    pending: HashSet<PathBuf>,
}

pub(crate) enum LibraryChange {
    Saved(PathBuf),
    Deleted(PathBuf),
}

impl EventEmitter<LibraryChange> for ScriptLibrary {}

impl ScriptLibrary {
    // A second device window may have the same file open, even while a prompt is visible.
    fn begin(path: &Path, cx: &mut App) -> Option<Entity<Self>> {
        let library = cx.global::<Desktop>().script_library.clone();
        library
            .update(cx, |l, _| l.pending.insert(path.to_owned()))
            .then_some(library)
    }

    fn finish(&mut self, path: &Path, change: Option<LibraryChange>, cx: &mut Context<Self>) {
        self.pending.remove(path);
        if let Some(change) = change {
            cx.emit(change);
        }
    }
}

#[derive(Clone)]
enum Choice {
    New,
    Open(PathBuf),
}

enum PlaybackWait {
    Delay(Duration),
    Written(async_channel::Receiver<()>),
}

pub(super) struct AutomationControls {
    pub(super) panel: bool,
    pub(super) picking: bool,
    pub(super) recorder: Option<Recorder>,
    pub(super) player: Option<Player>,
    worker: Option<Task<()>>,
    playback: Option<Playback>,
    writing: bool,
    pub(super) script: Script,
    stored: Option<PathBuf>,
    dirty: bool,
    pub(super) name: Entity<InputState>,
    pub(super) rounds: Entity<InputState>,
    gap: Entity<InputState>,
    pub(super) wait: Entity<InputState>,
    pub(super) duration: Entity<InputState>,
    selected: Option<usize>,
    pub(super) steps_scroll: UniformListScrollHandle,
    speed: u32,
    library: Option<Vec<PathBuf>>,
    busy: bool,
}

fn field(value: &str, w: &mut Window, cx: &mut App) -> Entity<InputState> {
    cx.new(|cx| InputState::new(w, cx).default_value(value.to_owned()))
}

fn numeric(field: &Entity<InputState>, name: &str, cx: &App) -> Result<u32, String> {
    field
        .read(cx)
        .value()
        .trim()
        .parse()
        .map_err(|_| format!("「{name}」请输入非负整数"))
}

fn library_directory(cx: &App) -> PathBuf {
    cx.global::<Desktop>()
        .preferences_file
        .with_file_name("operations")
}

impl AutomationControls {
    pub(super) fn new(w: &mut Window, cx: &mut Context<Mirror>) -> Self {
        let library = cx.global::<Desktop>().script_library.clone();
        cx.subscribe(&library, |v, _, change, cx| {
            let ui = &mut v.automation;
            match change {
                LibraryChange::Deleted(path) => {
                    if let Some(paths) = &mut ui.library {
                        paths.retain(|p| p != path);
                    }
                    if ui.stored.as_ref() == Some(path) {
                        ui.stored = None;
                        ui.dirty = true;
                    }
                }
                LibraryChange::Saved(path) => {
                    if let Some(paths) = &mut ui.library
                        && let Err(i) = paths.binary_search(path)
                    {
                        paths.insert(i, path.clone());
                    }
                }
            }
            cx.notify();
        })
        .detach();
        let script = Script::default();
        let wait = field("0", w, cx);
        let duration = field("0", w, cx);
        for input in [&wait, &duration] {
            cx.subscribe(input, |view, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    view.apply_step_changes(cx);
                }
            })
            .detach();
        }
        Self {
            panel: false,
            picking: false,
            recorder: None,
            player: None,
            worker: None,
            playback: None,
            writing: false,
            name: field(&script.name, w, cx),
            rounds: field("1", w, cx),
            gap: field("500", w, cx),
            wait,
            duration,
            script,
            stored: None,
            dirty: false,
            selected: None,
            steps_scroll: Default::default(),
            speed: 100,
            library: None,
            busy: false,
        }
    }

    pub(super) fn add(&mut self, step: Step) {
        self.script.steps.push(step);
        self.dirty = true;
    }

    pub(super) fn active(&self) -> bool {
        self.picking || self.recorder.is_some() || self.player.is_some()
    }

    pub(super) fn status(&self) -> Option<String> {
        if let Some(recorder) = &self.recorder {
            let state = if recorder.is_paused() {
                "录制已暂停"
            } else {
                "录制中"
            };
            Some(format!("{state} · {} 步", self.script.steps.len()))
        } else if self.picking {
            Some("请点选设备画面中的位置".into())
        } else {
            self.player.as_ref().map(Player::status)
        }
    }

    fn apply_step_edits(&mut self, cx: &App) -> Result<(), String> {
        if let Some(index) = self.selected {
            let wait_ms = numeric(&self.wait, wait_label(index), cx)?;
            let step = &mut self.script.steps[index];
            if let Some(old) = step.duration_ms() {
                let duration = numeric(&self.duration, "手势时长", cx)?;
                if duration != old {
                    step.set_duration_ms(duration);
                    self.dirty = true;
                }
            }
            self.dirty |= step.wait_ms != wait_ms;
            step.wait_ms = wait_ms;
        }
        Ok(())
    }

    fn options(&self, cx: &App) -> Result<RunOptions, String> {
        let rounds = numeric(&self.rounds, "执行次数", cx)?;
        if !(1..=9999).contains(&rounds) {
            return Err("执行次数可设为 1 至 9999".into());
        }
        Ok(RunOptions {
            rounds,
            gap_ms: numeric(&self.gap, "轮间隔", cx)?,
            speed_percent: self.speed,
        })
    }
}

fn wait_label(index: usize) -> &'static str {
    if index == 0 {
        "首步等待"
    } else {
        "与上一步间隔"
    }
}

impl Mirror {
    pub(crate) fn automation_status(&self) -> Option<String> {
        self.automation.status()
    }

    pub(super) fn automation_changed(&self, cx: &mut Context<Self>) {
        cx.notify();
        if let Some(manager) = cx.global::<Desktop>().manager {
            cx.defer(move |cx| {
                let _ = manager.update(cx, |_, _, cx| cx.notify());
            });
        }
    }

    pub(super) fn toggle_automation(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.automation.busy {
            return;
        }
        if self.automation.active() {
            self.finish_automation(w, cx);
            return;
        }
        self.release_contact();
        self.automation.panel = !self.automation.panel;
        if !self.automation.panel {
            w.focus(&self.focus, cx);
        }
        cx.notify();
    }

    fn record_or_pick(&mut self, pick: bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.picture.is_none() || self.automation.active() || self.automation.busy {
            return;
        }
        if let Err(e) = self.automation.apply_step_edits(cx) {
            self.notice(e, cx);
            return;
        }
        self.release_contact();
        let ui = &mut self.automation;
        ui.selected = None;
        ui.panel = false;
        ui.picking = pick;
        if !pick {
            ui.recorder = Some(Recorder::new(Instant::now()));
        }
        w.focus(&self.focus, cx);
        self.automation_changed(cx);
    }

    fn toggle_record_pause(&mut self, cx: &mut Context<Self>) {
        self.release_contact();
        if let Some(recorder) = &mut self.automation.recorder {
            recorder.toggle_pause(Instant::now());
            self.automation_changed(cx);
        }
    }

    fn interrupt_playback_input(&mut self) {
        self.automation.playback.take();
        self.automation.worker.take();
        self.automation.writing = false;
    }

    pub(super) fn cancel_playback(&mut self) {
        self.interrupt_playback_input();
        self.automation.player.take();
    }

    pub(crate) fn finish_automation(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let recorded = self.automation.recorder.is_some();
        self.stop_automation(cx);
        if recorded && let Some(index) = self.automation.script.steps.len().checked_sub(1) {
            self.select_step(index, w, cx);
        }
    }

    fn stop_automation(&mut self, cx: &mut Context<Self>) {
        if !self.automation.active() {
            return;
        }
        self.release_contact();
        self.automation.recorder.take();
        self.automation.picking = false;
        self.cancel_playback();
        self.automation.panel = true;
        self.automation_changed(cx);
    }

    pub(super) fn disconnect_automation(&mut self, cx: &mut Context<Self>) {
        if self.automation.active() {
            self.stop_automation(cx);
            self.notice("设备连接已中断，已保留完成的步骤".into(), cx);
        }
    }

    pub(super) fn resize_playback(&mut self, dims: FrameSize, cx: &mut Context<Self>) {
        self.interrupt_playback_input();
        if let Some(player) = &mut self.automation.player {
            let now = Instant::now();
            player.resized(now);
            player.check_orientation(dims, now);
            if player.is_paused() {
                self.automation_changed(cx);
            } else {
                self.run_player(cx);
            }
        }
    }

    pub(super) fn pause_for_rotation(&mut self, cx: &mut Context<Self>) {
        self.interrupt_playback_input();
        if let Some(player) = &mut self.automation.player {
            let now = Instant::now();
            player.resized(now);
            player.pause(now);
            self.automation_changed(cx);
        }
    }

    fn execute(&mut self, single: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.automation.active() || self.automation.busy || self.picture.is_none() {
            return;
        }
        if let Err(e) = self.automation.apply_step_edits(cx) {
            self.notice(e, cx);
            return;
        }
        let ui = &self.automation;
        let (steps, options) = if single {
            let Some(index) = ui.selected else { return };
            let mut step = ui.script.steps[index].clone();
            step.wait_ms = 0;
            (
                vec![step],
                RunOptions {
                    speed_percent: ui.speed,
                    ..Default::default()
                },
            )
        } else {
            let options = match ui.options(cx) {
                Ok(o) => o,
                Err(e) => {
                    self.notice(e, cx);
                    return;
                }
            };
            (ui.script.steps.clone(), options)
        };
        let Some(player) = Player::new(steps, options, Instant::now()) else {
            return;
        };
        self.release_contact();
        self.automation.player = Some(player);
        self.automation.panel = false;
        window.focus(&self.focus, cx);
        self.run_player(cx);
        self.automation_changed(cx);
    }

    fn run_player(&mut self, cx: &mut Context<Self>) {
        if self.automation.playback.is_none() {
            let Some(session) = &self.session else {
                self.disconnect_automation(cx);
                return;
            };
            self.automation.playback = Some(session.playback());
        }
        self.automation.worker = Some(cx.spawn(async |view, cx| {
            while let Ok(Some(wait)) = view.update(cx, |v, cx| v.advance_player(cx)) {
                match wait {
                    PlaybackWait::Delay(delay) => cx.background_executor().timer(delay).await,
                    PlaybackWait::Written(receipt) => {
                        if receipt.recv().await.is_err() {
                            let _ = view.update(cx, |v, cx| v.disconnect_automation(cx));
                            break;
                        }
                    }
                }
            }
        }));
    }

    fn advance_player(&mut self, cx: &mut Context<Self>) -> Option<PlaybackWait> {
        self.automation.writing = false;
        let frame = self.frame_size?;
        let player = self.automation.player.as_mut()?;
        let index = (player.step, player.round);
        let event = player.next(frame, Instant::now());
        if index != (player.step, player.round) {
            self.automation_changed(cx);
        }
        match event {
            Next::Wait(delay) => Some(PlaybackWait::Delay(delay)),
            Next::Paused => {
                self.automation_changed(cx);
                None
            }
            Next::Done => {
                self.stop_automation(cx);
                self.notice("执行完成".into(), cx);
                None
            }
            Next::Input(input) => {
                // Wait for the socket write before scheduling another sample or reporting completion.
                let receipt = self.automation.playback.as_ref()?.send(input, frame);
                self.automation.writing = receipt.is_some();
                if !self.automation.writing {
                    self.disconnect_automation(cx);
                }
                receipt.map(PlaybackWait::Written)
            }
        }
    }

    fn pause_or_resume(&mut self, cx: &mut Context<Self>) {
        let Some(frame) = self.frame_size else {
            return;
        };
        let Some(player) = &mut self.automation.player else {
            return;
        };
        if player.is_paused() {
            match player.resume(frame, Instant::now()) {
                Ok(()) if !self.automation.writing => self.run_player(cx),
                Ok(()) => {}
                Err(e) => self.notice(e, cx),
            }
        } else {
            player.pause(Instant::now());
            if player.is_paused() && !self.automation.writing {
                self.automation.worker.take();
            }
        }
        self.automation_changed(cx);
    }

    fn apply_step_changes(&mut self, cx: &mut Context<Self>) {
        let Some(index) = self.automation.selected else {
            return;
        };
        match self.automation.apply_step_edits(cx) {
            Ok(()) => self.notice(format!("已应用第 {} 步的时间", index + 1), cx),
            Err(e) => self.notice(e, cx),
        }
    }

    fn select_step(&mut self, index: usize, w: &mut Window, cx: &mut Context<Self>) {
        let ui = &mut self.automation;
        if let Err(e) = ui.apply_step_edits(cx) {
            self.notice(e, cx);
            return;
        }
        ui.selected = Some(index);
        ui.steps_scroll
            .scroll_to_item(index, ScrollStrategy::Nearest);
        let step = &ui.script.steps[index];
        ui.wait
            .update(cx, |f, cx| f.set_value(step.wait_ms.to_string(), w, cx));
        if let Some(ms) = step.duration_ms() {
            ui.duration
                .update(cx, |f, cx| f.set_value(ms.to_string(), w, cx));
        }
        cx.notify();
    }

    fn open_library(&mut self, cx: &mut Context<Self>) {
        if let Err(e) = self.automation.apply_step_edits(cx) {
            self.notice(e, cx);
            return;
        }
        let dir = library_directory(cx);
        let read = || -> std::io::Result<Vec<PathBuf>> {
            if !dir.try_exists()? {
                return Ok(Vec::new());
            }
            let mut paths = Vec::new();
            for entry in fs::read_dir(dir)? {
                let entry = entry?;
                let path = entry.path();
                if path.extension().is_some_and(|x| x == "json") && entry.file_type()?.is_file() {
                    paths.push(path);
                }
            }
            paths.sort();
            Ok(paths)
        };
        match read() {
            Ok(list) => {
                self.automation.library = Some(list);
            }
            Err(e) => self.notice(format!("无法打开方案库 · {e}"), cx),
        }
        cx.notify();
    }

    fn save_script(&mut self, cx: &mut Context<Self>) {
        let dir = library_directory(cx);
        let ui = &mut self.automation;
        if ui.busy {
            return;
        }
        let name = ui.name.read(cx).value().trim().to_owned();
        if let Err(e) = ui
            .apply_step_edits(cx)
            .and_then(|_| crate::storage::validate_name(&name, true))
        {
            self.notice(e, cx);
            return;
        }
        let path = dir.join(format!("{name}.json"));
        let replace = ui.stored.as_ref() == Some(&path);
        let options = match ui.options(cx) {
            Ok(o) => o,
            Err(e) => {
                self.notice(e, cx);
                return;
            }
        };
        let mut script = ui.script.clone();
        script.name = name.clone();
        script.playback = options;
        let Some(library) = ScriptLibrary::begin(&path, cx) else {
            self.notice("此方案正在其他窗口中处理".into(), cx);
            return;
        };
        let to = path.clone();
        let saved = cx
            .background_executor()
            .spawn(async move { script.save(&to, replace) });
        ui.busy = true;
        cx.notify();
        cx.spawn(async move |view, cx| {
            let result = saved.await;
            library.update(cx, |l, cx| {
                l.finish(
                    &path,
                    result.is_ok().then(|| LibraryChange::Saved(path.clone())),
                    cx,
                )
            });
            let _ = view.update(cx, |v, cx| {
                let ui = &mut v.automation;
                ui.busy = false;
                let message = match result {
                    Ok(()) => {
                        ui.script.name = name;
                        ui.script.playback = options;
                        ui.stored = Some(path);
                        ui.dirty = false;
                        "已保存到方案库".into()
                    }
                    Err(_) if !replace && path.exists() => "已有同名方案，请换个名称保存".into(),
                    Err(e) => format!("保存失败 · {e}"),
                };
                v.notice(message, cx);
            });
        })
        .detach();
    }

    fn choose_script(&mut self, choice: Choice, w: &mut Window, cx: &mut Context<Self>) {
        if self.automation.busy {
            return;
        }
        let ui = &mut self.automation;
        if ui.dirty
            || (!ui.script.steps.is_empty()
                && (ui.name.read(cx).value().as_ref() != ui.script.name
                    || ui.options(cx).ok() != Some(ui.script.playback)))
        {
            let answer = crate::feedback::confirm(
                "放弃当前方案的改动？",
                "尚未保存的改动将会丢失。",
                "保留编辑",
                "放弃改动",
                w,
                cx,
            );
            let target = self.window;
            cx.spawn(async move |_, cx| {
                let discard = answer.await;
                let _ = target.update(cx, |v, w, cx| {
                    if discard {
                        v.switch_script(choice, w, cx);
                    } else {
                        v.automation.library = None;
                        cx.notify();
                    }
                });
            })
            .detach();
            return;
        }
        self.switch_script(choice, w, cx);
    }

    fn switch_script(&mut self, choice: Choice, w: &mut Window, cx: &mut Context<Self>) {
        match choice {
            Choice::New => self.install_script(Script::default(), None, w, cx),
            Choice::Open(path) => {
                let Some(library) = ScriptLibrary::begin(&path, cx) else {
                    self.notice("此方案正在其他窗口中处理".into(), cx);
                    return;
                };
                let from = path.clone();
                let loaded = cx
                    .background_executor()
                    .spawn(async move { Script::load(&from) });
                self.automation.busy = true;
                cx.notify();
                let target = self.window;
                cx.spawn(async move |_, cx| {
                    let result = loaded.await;
                    library.update(cx, |l, cx| l.finish(&path, None, cx));
                    let _ = target.update(cx, |v, w, cx| {
                        v.automation.busy = false;
                        match result {
                            Ok(script) => v.install_script(script, Some(path), w, cx),
                            Err(e) => v.notice(format!("无法读取操作方案 · {e}"), cx),
                        }
                    });
                })
                .detach();
            }
        }
    }

    fn delete_script(&self, path: PathBuf, w: &mut Window, cx: &mut Context<Self>) {
        let Some(library) = ScriptLibrary::begin(&path, cx) else {
            self.toasts.show("此方案正在其他窗口中处理", cx);
            return;
        };
        let name = path.file_stem().unwrap_or_default().to_string_lossy();
        let answer = crate::feedback::confirm(
            "从方案库删除方案？",
            &format!("「{name}」将从所有设备的方案库移除。已打开的编辑内容会保留。"),
            "取消",
            "删除",
            w,
            cx,
        );
        let toasts = self.toasts.clone();
        cx.spawn(async move |_, cx| {
            if !answer.await {
                library.update(cx, |l, cx| l.finish(&path, None, cx));
                return;
            }
            let target = path.clone();
            let result = cx
                .background_executor()
                .spawn(async move { fs::remove_file(target) })
                .await;
            let removed = result.is_ok()
                || result
                    .as_ref()
                    .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound);
            library.update(cx, |l, cx| {
                l.finish(
                    &path,
                    removed.then(|| LibraryChange::Deleted(path.clone())),
                    cx,
                )
            });
            let message = match result {
                Ok(()) => "已删除方案".into(),
                Err(_) if removed => "方案已从库中移除".into(),
                Err(e) => format!("删除方案失败 · {e}"),
            };
            cx.update(|cx| toasts.show(message, cx));
        })
        .detach();
    }

    fn install_script(
        &mut self,
        script: Script,
        path: Option<PathBuf>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ui = &mut self.automation;
        ui.name
            .update(cx, |f, cx| f.set_value(script.name.clone(), w, cx));
        ui.rounds.update(cx, |f, cx| {
            f.set_value(script.playback.rounds.to_string(), w, cx)
        });
        ui.gap.update(cx, |f, cx| {
            f.set_value(script.playback.gap_ms.to_string(), w, cx)
        });
        ui.speed = script.playback.speed_percent;
        ui.script = script;
        ui.stored = path;
        ui.selected = None;
        ui.dirty = false;
        ui.library = None;
        cx.notify();
    }
}

#[cfg(all(test, feature = "window-tests"))]
mod tests {
    use super::{Mirror, Script, ScriptLibrary, Step};
    use gpui::{Context, TestAppContext, VisualTestContext, Window};

    #[gpui::test]
    fn deleting_a_shared_script_preserves_open_editors(cx: &mut TestAppContext) {
        let temp = tempfile::tempdir().unwrap();
        cx.update(|app| {
            crate::initialize_at(app, Default::default(), temp.path().join("prefs.json"))
        });
        let mut script = Script::default();
        script.name = "滑动".into();
        script.steps.push(Step::tap((4, 3), (40, 30)));
        let path = temp.path().join("operations/滑动.json");
        script.save(&path, false).unwrap();
        let new_editor = |id: &str, w: &mut Window, cx: &mut Context<Mirror>| {
            let device = droidpilot_device::AdbDevice {
                serial: id.into(),
                model: None,
                status: "offline".into(),
                usb: false,
            };
            let mut v = Mirror::new(device, w, cx);
            v.install_script(script.clone(), Some(path.clone()), w, cx);
            v.automation.panel = true;
            v.open_library(cx);
            v
        };
        let first = cx
            .add_window_view(|w, cx| new_editor("library-test-A", w, cx))
            .0;
        let (second, ui) = cx.add_window_view(|w, cx| new_editor("library-test-B", w, cx));
        let remove = |ui: &mut VisualTestContext| {
            ui.update(|w, app| second.update(app, |v, cx| v.delete_script(path.clone(), w, cx)));
            ui.run_until_parked();
        };
        remove(ui);
        assert!(ui.update(|_, app| ScriptLibrary::begin(&path, app).is_none()));
        ui.simulate_keystrokes("escape");
        assert!(path.exists());
        first.read_with(ui, |v, _| {
            assert_eq!(v.automation.stored.as_ref(), Some(&path))
        });
        remove(ui);
        ui.simulate_keystrokes("tab enter");
        assert!(!path.exists());
        for editor in [&first, &second] {
            editor.read_with(ui, |v, _| {
                assert!(v.automation.library.as_ref().unwrap().is_empty());
                assert!(v.automation.stored.is_none() && v.automation.dirty);
                assert_eq!(v.automation.script.steps, script.steps);
            });
        }
        second.update(ui, |v, cx| v.save_script(cx));
        ui.run_until_parked();
        assert_eq!(Script::load(&path).unwrap().steps, script.steps);
        first.read_with(ui, |v, _| {
            assert_eq!(v.automation.library.as_ref().unwrap(), &[path]);
            assert!(v.automation.stored.is_none());
        });
    }
}

fn chip(p: Palette, id: &'static str, label: &'static str, primary: bool) -> Stateful<Div> {
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(label)
        .h(px(29.))
        .px(px(9.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .border_1()
        .rounded(px(CONTROL_RADIUS))
        .border_color(rgb(if primary { p.primary } else { p.line }))
        .bg(rgb(if primary { p.primary } else { p.surface }))
        .text_color(rgb(if primary { p.on_primary } else { p.ink }))
        .text_size(px(12.))
        .cursor_pointer()
        .hover(move |s| s.bg(rgb(if primary { p.accent } else { p.tint })))
        .child(label)
}

fn input_box(p: Palette, state: &Entity<InputState>) -> Div {
    div()
        .min_w_0()
        .h(px(29.))
        .px(px(6.))
        .flex()
        .items_center()
        .rounded(px(CONTROL_RADIUS))
        .border_1()
        .border_color(rgb(p.line))
        .bg(rgb(p.surface))
        .child(gpui_base::Input::new(state))
}

fn row() -> Div {
    div().flex().flex_wrap().items_center().gap(px(5.))
}

fn timing_field(p: Palette, label: &'static str, state: &Entity<InputState>) -> Div {
    div()
        .flex_1()
        .min_w(px(100.))
        .flex()
        .flex_col()
        .gap(px(2.))
        .child(
            div()
                .text_color(rgb(p.muted))
                .child(format!("{label} (ms)")),
        )
        .child(input_box(p, state).id(label).aria_label(label))
}

impl Mirror {
    pub(super) fn automation_overlay(&self, cx: &mut Context<Self>) -> Div {
        let p = Palette::get(cx);
        let label = self.automation.status().unwrap_or_default();
        let player = self.automation.player.as_ref();
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(4.))
            .px(px(6.))
            .py(px(3.))
            .bg(rgb(p.surface))
            .border_b_1()
            .border_color(rgb(p.line))
            .text_size(px(11.))
            .text_color(rgb(p.accent))
            .child(div().flex_1().min_w_0().truncate().child(label))
            .when_some(self.automation.recorder.as_ref(), |bar, recorder| {
                let label = if recorder.is_paused() {
                    "继续录制"
                } else {
                    "暂停录制"
                };
                bar.child(
                    chip(p, "automation-record-pause", label, false)
                        .on_click(cx.listener(|v, _, _, cx| v.toggle_record_pause(cx))),
                )
            })
            .when_some(player, |bar, player| {
                let (icon_kind, label) = if player.is_paused() {
                    (Icon::Play, "继续执行")
                } else {
                    (Icon::Pause, "暂停执行")
                };
                bar.child(
                    square_button("automation-pause", label, 27.)
                        .cursor_pointer()
                        .hover(move |s| s.bg(rgb(p.tint)))
                        .child(icon(icon_kind, 15., p.ink))
                        .on_click(cx.listener(|v, _, _, cx| v.pause_or_resume(cx))),
                )
            })
            .child(
                chip(
                    p,
                    "automation-stop",
                    if self.automation.recorder.is_some() {
                        "结束录制"
                    } else if self.automation.picking {
                        "取消"
                    } else {
                        "停止"
                    },
                    false,
                )
                .aria_keyshortcuts("F8")
                .on_click(cx.listener(|v, _, w, cx| v.finish_automation(w, cx))),
            )
    }

    pub(super) fn automation_panel(&self, cx: &mut Context<Self>) -> Div {
        let p = Palette::get(cx);
        let ui = &self.automation;
        let editing = ui.library.is_none() && !ui.busy;
        let panel = div()
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .flex_col()
            .min_h_0()
            .bg(rgb(p.paper))
            .text_color(rgb(p.ink))
            .text_size(px(12.))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(7.))
                    .px(px(9.))
                    .py(px(5.))
                    .bg(rgb(p.surface))
                    .border_b_1()
                    .border_color(rgb(p.line))
                    .child(icon(Icon::Automation, 18., p.accent))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(div().font_weight(FontWeight::SEMIBOLD).child("自动点击器"))
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(10.))
                                    .text_color(rgb(p.muted))
                                    .child(self.serial.clone()),
                            ),
                    )
                    .child(
                        square_button("automation-close", "收起自动点击器", 28.)
                            .cursor_pointer()
                            .hover(move |s| s.bg(rgb(p.tint)))
                            .child(icon(Icon::Close, 15., p.ink))
                            .on_click(cx.listener(|v, _, w, cx| v.toggle_automation(w, cx))),
                    ),
            );
        if ui.busy {
            return panel
                .child(div().p(px(12.)).child("正在读写方案…"))
                .child(self.toasts.clone());
        }
        let mut body = div()
            .id("automation-body")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .p(px(9.))
            .child(div().flex().flex_col().gap(px(8.)).when(editing, |d| {
                let can_run = self.picture.is_some();
                d.child(
                    row()
                        .child(div().flex_1().min_w(px(84.)).child(input_box(p, &ui.name)))
                        .child(
                            chip(p, "automation-library", "方案库", false)
                                .on_click(cx.listener(|v, _, _, cx| v.open_library(cx))),
                        ),
                )
                .child(
                    row()
                        .child(
                            chip(
                                p,
                                "automation-record",
                                if ui.script.steps.is_empty() {
                                    "录制操作"
                                } else {
                                    "追加录制"
                                },
                                true,
                            )
                            .when(!can_run, |b| b.opacity(0.45))
                            .when(can_run, |b| {
                                b.on_click(
                                    cx.listener(|v, _, w, cx| v.record_or_pick(false, w, cx)),
                                )
                            }),
                        )
                        .child(
                            chip(p, "automation-pick", "选取点击位置", false)
                                .when(!can_run, |b| b.opacity(0.45))
                                .when(can_run, |b| {
                                    b.on_click(
                                        cx.listener(|v, _, w, cx| v.record_or_pick(true, w, cx)),
                                    )
                                }),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .text_color(rgb(p.muted))
                        .child(format!("操作步骤 · {}", ui.script.steps.len()))
                        .when(!ui.script.steps.is_empty(), |d| {
                            d.child(div().text_size(px(11.)).child("步前等待"))
                        }),
                )
                .when(ui.script.steps.is_empty(), |d| {
                    d.child(
                        div()
                            .text_color(rgb(p.muted))
                            .child("点击「录制操作」，在投屏画面上点一下、长按或按住拖动。"),
                    )
                })
                .when(!ui.script.steps.is_empty(), |d| {
                    d.child(self.step_list(p, cx))
                        .when(ui.selected.is_none(), |d| {
                            d.child(
                                div()
                                    .text_color(rgb(p.muted))
                                    .child("点选一步可调整间隔和手势时长。"),
                            )
                        })
                })
                .when_some(ui.selected, |d, i| {
                    d.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(6.))
                            .p(px(7.))
                            .rounded(px(CONTROL_RADIUS))
                            .border_1()
                            .border_color(rgb(p.line))
                            .bg(rgb(p.surface))
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(format!("编辑第 {} 步", i + 1)),
                            )
                            .child(
                                row()
                                    .gap(px(12.))
                                    .child(timing_field(p, wait_label(i), &ui.wait))
                                    .when(ui.script.steps[i].duration_ms().is_some(), |r| {
                                        r.child(timing_field(p, "手势时长", &ui.duration))
                                    }),
                            )
                            .child(
                                row()
                                    .child(chip(p, "automation-apply", "应用", false).on_click(
                                        cx.listener(|v, _, _, cx| v.apply_step_changes(cx)),
                                    ))
                                    .child(
                                        chip(p, "automation-single", "试跑本步", false)
                                            .when(!can_run, |b| b.opacity(0.45))
                                            .when(can_run, |b| {
                                                b.on_click(
                                                    cx.listener(|v, _, w, cx| {
                                                        v.execute(true, w, cx)
                                                    }),
                                                )
                                            }),
                                    )
                                    .child(chip(p, "automation-remove", "删除", false).on_click(
                                        cx.listener(move |v, _, _, cx| {
                                            v.automation.script.steps.remove(i);
                                            v.automation.selected = None;
                                            v.automation.dirty = true;
                                            cx.notify();
                                        }),
                                    )),
                            ),
                    )
                })
                .child(
                    row()
                        .child("执行次数")
                        .child(input_box(p, &ui.rounds).w(px(52.)))
                        .child("轮间隔 ms")
                        .child(input_box(p, &ui.gap).w(px(68.))),
                )
                .child(row().child("速度").children(
                    [(50, "0.5×"), (100, "1×"), (150, "1.5×"), (200, "2×")].map(
                        |(speed, label)| {
                            chip(p, label, label, speed == ui.speed).on_click(cx.listener(
                                move |v, _, _, cx| {
                                    v.automation.speed = speed;
                                    cx.notify();
                                },
                            ))
                        },
                    ),
                ))
            }));
        if let Some(paths) = &ui.library {
            body = body.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(
                        row()
                            .child(
                                chip(p, "automation-library-back", "返回编辑", false).on_click(
                                    cx.listener(|v, _, _, cx| {
                                        v.automation.library = None;
                                        cx.notify();
                                    }),
                                ),
                            )
                            .child(chip(p, "automation-new", "新建方案", true).on_click(
                                cx.listener(|v, _, w, cx| v.choose_script(Choice::New, w, cx)),
                            )),
                    )
                    .when(paths.is_empty(), |d| {
                        d.child(div().text_color(rgb(p.muted)).child("尚无已保存的方案"))
                    })
                    .children(paths.iter().enumerate().map(|(i, path)| {
                        let name = path
                            .file_stem()
                            .and_then(|s| s.to_str())
                            .unwrap_or("操作方案")
                            .to_owned();
                        let remove = path.clone();
                        let path = path.clone();
                        row()
                            .child(
                                div()
                                    .id(("automation-file", i))
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .rounded(px(CONTROL_RADIUS))
                                    .bg(rgb(p.surface))
                                    .p(px(7.))
                                    .cursor_pointer()
                                    .hover(move |s| s.bg(rgb(p.tint)))
                                    .child(name)
                                    .on_click(cx.listener(move |v, _, w, cx| {
                                        v.choose_script(Choice::Open(path.clone()), w, cx)
                                    })),
                            )
                            .child(
                                square_button(("delete-script", i), "删除方案", 28.)
                                    .cursor_pointer()
                                    .tooltip(|_, cx| hint("删除方案".into(), None, cx))
                                    .hover(move |s| s.bg(rgb(p.tint)))
                                    .child(icon(Icon::Trash, 15., p.muted))
                                    .on_click(cx.listener(move |v, _, w, cx| {
                                        v.delete_script(remove.clone(), w, cx)
                                    })),
                            )
                    })),
            );
        }
        let content = div()
            .relative()
            .min_h_0()
            .flex_1()
            .flex()
            .flex_col()
            .child(body)
            .child(self.toasts.clone());
        panel.child(content).when(editing, |d| {
            let has_steps = !ui.script.steps.is_empty();
            d.child(
                row()
                    .flex_none()
                    .px(px(9.))
                    .py(px(5.))
                    .bg(rgb(p.surface))
                    .border_t_1()
                    .border_color(rgb(p.line))
                    .child(
                        chip(p, "automation-run", "执行", true)
                            .when(!has_steps || self.picture.is_none(), |b| b.opacity(0.45))
                            .when(has_steps && self.picture.is_some(), |b| {
                                b.on_click(cx.listener(|v, _, w, cx| v.execute(false, w, cx)))
                            }),
                    )
                    .child(
                        chip(p, "automation-save", "保存方案", false)
                            .when(!has_steps, |b| b.opacity(0.45))
                            .when(has_steps, |b| {
                                b.on_click(cx.listener(|v, _, _, cx| v.save_script(cx)))
                            }),
                    ),
            )
        })
    }

    fn step_list(&self, p: Palette, cx: &mut Context<Self>) -> Div {
        let ui = &self.automation;
        div().w_full().max_h(px(144.)).child(
            gpui::uniform_list(
                "automation-steps",
                ui.script.steps.len(),
                cx.processor(move |v, range: std::ops::Range<usize>, _, cx| {
                    range
                        .map(|i| {
                            let step = &v.automation.script.steps[i];
                            let selected = v.automation.selected == Some(i);
                            let label = step.label();
                            div()
                                .id(("automation-step", i))
                                .role(Role::Button)
                                .aria_label(format!(
                                    "第 {} 步，{label}，{} {} 毫秒",
                                    i + 1,
                                    wait_label(i),
                                    step.wait_ms
                                ))
                                .w_full()
                                .h(px(28.))
                                .px(px(6.))
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .rounded(px(CONTROL_RADIUS))
                                .bg(rgb(if selected { p.tint } else { p.surface }))
                                .cursor_pointer()
                                .hover(move |s| s.bg(rgb(p.tint)))
                                .child(
                                    div()
                                        .w(px(18.))
                                        .flex_none()
                                        .text_color(rgb(p.muted))
                                        .child((i + 1).to_string()),
                                )
                                .child(div().flex_1().min_w_0().truncate().child(label))
                                .child(
                                    div()
                                        .text_size(px(10.))
                                        .text_color(rgb(p.muted))
                                        .child(format!("{} ms", step.wait_ms)),
                                )
                                .on_click(cx.listener(move |v, _, w, cx| v.select_step(i, w, cx)))
                        })
                        .collect()
                }),
            )
            .track_scroll(&ui.steps_scroll)
            .h(px((ui.script.steps.len().min(5) * 28) as f32))
            .w_full(),
        )
    }
}
