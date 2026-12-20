use crate::{
    Desktop,
    feedback::Toasts,
    open_tools,
    recording::{RecordingEvent, capture_path},
    show_manager,
    stream::{Session, StreamEvent},
    style::*,
    titlebar,
    transfers::{self, Completion, Transfers},
    workspace::Tab,
};
use droidpilot_device::{AdbDevice, scrcpy};
use gpui::{prelude::*, *};
use image::ImageEncoder;
#[path = "automation_panel.rs"]
mod automation_panel;
use automation_panel::AutomationControls;
pub(crate) use automation_panel::ScriptLibrary;
use std::{
    cell::RefCell,
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

struct PaintedFrame {
    image: Arc<RenderImage>,
    bounds: Bounds<Pixels>,
}

struct ActiveRecording {
    since: Instant,
    stopping: bool,
    _clock: Task<()>,
}

pub struct Mirror {
    window: WindowHandle<Mirror>,
    serial: String,
    title: SharedString,
    focus: FocusHandle,
    rail_scroll: ScrollHandle,
    pinned: bool,
    system_pin_menu: bool,
    session: Option<Session>,
    reader: Option<Task<()>>,
    copying: Option<Task<()>>,
    picture: Option<Arc<RenderImage>>,
    frame_size: Option<(u16, u16)>,
    drawn: Rc<RefCell<Option<PaintedFrame>>>,
    contact: Option<(i32, i32)>,
    error: Option<String>,
    toasts: Toasts,
    recording: Option<ActiveRecording>,
    automation: AutomationControls,
    shaking: bool,
}

#[derive(Clone, Copy)]
enum Tool {
    Key(u32),
    Copy,
    Paste,
    Screenshot,
    Rotate,
    Shake,
    Record,
    Automation,
    Fullscreen,
    Pin,
    Devices,
    Files,
    Terminal,
}

impl Tool {
    fn shortcut(self) -> Option<&'static str> {
        let (standard, mac) = match self {
            Self::Key(4) => return Some("Esc"),
            Self::Fullscreen => return Some("F11"),
            Self::Copy => ("Ctrl+C", "⌘C"),
            Self::Paste => ("Ctrl+V", "⌘V"),
            Self::Screenshot => ("Ctrl+Shift+S", "⇧⌘S"),
            Self::Rotate => ("Ctrl+R", "⌘R"),
            Self::Record => ("Ctrl+Shift+R", "⇧⌘R"),
            _ => return None,
        };
        Some(if cfg!(target_os = "macos") {
            mac
        } else {
            standard
        })
    }
}

impl Mirror {
    pub fn new(device: AdbDevice, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        let queue = Transfers::for_device(&device.serial, cx);
        cx.subscribe(&queue, |v: &mut Self, _, event: &Completion, cx| {
            v.notice(event.message.clone(), cx)
        })
        .detach();
        window.focus(&focus, cx);
        cx.observe_window_activation(window, |view, win, cx| {
            if !win.is_window_active() {
                view.release_contact();
                cx.notify();
            }
        })
        .detach();
        cx.observe_window_visibility(window, |view, visibility, _, _| {
            if let Some(session) = &view.session {
                session.preview.set_visible(visibility.is_visible());
            }
        })
        .detach();
        cx.on_release(|view, cx| {
            view.release_contact();
            view.cancel_playback();
            if let Some(frame) = view.drawn.borrow_mut().take() {
                cx.drop_image(frame.image, None);
            }
        })
        .detach();
        let mut view = Self {
            window: window
                .window_handle()
                .downcast::<Mirror>()
                .expect("device window root"),
            title: match device.model {
                Some(model) => format!("{model} · {}", device.serial).into(),
                None => device.serial.clone().into(),
            },
            serial: device.serial,
            focus,
            rail_scroll: ScrollHandle::new(),
            pinned: false,
            system_pin_menu: crate::window_pin::uses_system_menu(window),
            session: None,
            reader: None,
            copying: None,
            picture: None,
            frame_size: None,
            drawn: Rc::new(RefCell::new(None)),
            contact: None,
            error: None,
            toasts: Toasts::new(cx),
            recording: None,
            automation: AutomationControls::new(window, cx),
            shaking: false,
        };
        if device.status == "device" {
            view.connect(window, cx);
        } else {
            view.error = Some("设备尚未连接".into());
        }
        view
    }

    fn connect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.disconnect_automation(cx);
        self.release_contact();
        self.reader.take();
        self.copying.take();
        self.session.take();
        self.clear_picture(window);
        self.error = None;
        let (session, frames) = cx
            .global::<Desktop>()
            .streams
            .borrow_mut()
            .open(self.serial.clone());
        let preview = session.preview.clone();
        preview.set_visible(window.is_visible());
        self.session = Some(session);
        // The manager also reads this entity. Window-specific work must use the device window.
        let target = self.window;
        self.reader = Some(cx.spawn(async move |_, cx| {
            while let Ok(event) = frames.recv().await {
                let result = match event {
                    StreamEvent::FrameReady => {
                        let preview = preview.clone();
                        cx.background_executor()
                            .spawn(async move { preview.read_latest() })
                            .await
                    }
                    StreamEvent::Stopped(err) => Err(err),
                };
                if target
                    .update(cx, |view, window, cx| {
                        match result {
                            Ok(Some(frame)) => {
                                let dims = frame.size;
                                if view.frame_size.replace(dims) != Some(dims) {
                                    view.release_contact();
                                    view.resize_playback(dims, cx);
                                }
                                if let Some(image) = frame.image {
                                    if view.picture.as_deref().map(dimensions) != Some(dims)
                                        && window.is_visible()
                                        && !window.is_fullscreen()
                                        && !window.is_maximized()
                                    {
                                        fit_window(dims, window, cx);
                                    }
                                    view.picture = Some(image);
                                }
                            }
                            Ok(None) => return,
                            Err(err) => {
                                view.disconnect_automation(cx);
                                view.contact = None;
                                view.copying.take();
                                view.session.take();
                                view.clear_picture(window);
                                view.error = Some(err);
                            }
                        }
                        cx.notify();
                    })
                    .is_err()
                {
                    return;
                }
            }
            let _ = target.update(cx, |view, window, cx| {
                if view.session.is_some() {
                    view.disconnect_automation(cx);
                    view.session.take();
                    view.contact = None;
                    view.clear_picture(window);
                    view.error = Some("投屏连接已结束".into());
                    cx.notify();
                }
            });
        }));
        cx.notify();
    }

    fn clear_picture(&mut self, window: &mut Window) {
        self.picture = None;
        self.frame_size = None;
        if let Some(frame) = self.drawn.borrow_mut().take() {
            let _ = window.drop_image(frame.image);
        }
    }

    fn send(&self, packet: Vec<u8>) {
        if let Some(session) = &self.session {
            session.send(packet);
        }
    }

    fn send_touch(&self, action: &str, point: (i32, i32), size: (u16, u16)) -> bool {
        crate::control::touch_packet(action, point, size)
            .ok()
            .zip(self.session.as_ref())
            .is_some_and(|(packet, session)| session.send(packet))
    }

    fn touch(&mut self, action: &str, point: (i32, i32), dims: (u16, u16)) -> bool {
        if !self.send_touch(action, point, dims) {
            return false;
        }
        if let Some(step) = self
            .automation
            .recorder
            .as_mut()
            .and_then(|r| r.touch(action, point, dims, Instant::now()))
        {
            self.automation.add(step);
        }
        true
    }

    fn send_key(&self, code: u32) -> bool {
        self.session
            .as_ref()
            .is_some_and(|session| session.send(crate::control::key_packet(code)))
    }

    fn pointer(&mut self, action: &str, position: Point<Pixels>, cx: &mut Context<Self>) {
        if self.automation.panel || self.automation.player.is_some() {
            return;
        }
        let Some((bounds, dims)) = self
            .drawn
            .borrow()
            .as_ref()
            .map(|frame| (frame.bounds, dimensions(&frame.image)))
        else {
            return;
        };
        if self.frame_size != Some(dims) || (action != "down" && self.contact.is_none()) {
            return;
        }
        let Some(point) = video_point(bounds, dims, position, action != "down") else {
            return;
        };
        if action == "down" {
            if self.automation.picking {
                self.automation
                    .add(crate::automation::Step::tap(point, dims));
                self.automation.picking = false;
                self.automation.panel = true;
                self.automation_changed(cx);
                return;
            }
            self.release_contact();
        }
        if self.touch(action, point, dims) {
            self.contact = (action != "up").then_some(point);
            if action == "up" && self.automation.recorder.is_some() {
                self.automation_changed(cx);
            }
        }
    }

    fn release_contact(&mut self) {
        let dims = self.drawn.borrow().as_ref().map(|f| dimensions(&f.image));
        if let (Some(last), Some(dims)) = (self.contact.take(), dims) {
            self.touch("up", last, dims);
        }
    }

    fn notice(&mut self, text: String, cx: &mut Context<Self>) {
        self.toasts.show(text, cx);
        cx.notify();
    }

    fn command(&mut self, tool: Tool, window: &mut Window, cx: &mut Context<Self>) {
        match tool {
            Tool::Automation => self.toggle_automation(window, cx),
            Tool::Files | Tool::Terminal => {
                let tab = if matches!(tool, Tool::Files) {
                    Tab::Files
                } else {
                    Tab::Terminal
                };
                if let Err(err) = open_tools(&self.serial, tab, window, cx) {
                    self.notice(err.to_string(), cx);
                }
            }
            Tool::Devices => {
                if let Err(err) = show_manager(cx) {
                    self.notice(err.to_string(), cx);
                }
            }
            Tool::Fullscreen => window.toggle_fullscreen(),
            Tool::Pin => {
                if self.system_pin_menu {
                    if window.window_controls().window_menu {
                        window.show_window_menu(window.mouse_position());
                    } else {
                        self.notice("当前桌面未提供窗口置顶菜单".into(), cx);
                    }
                } else {
                    match crate::window_pin::set(window, !self.pinned) {
                        Ok(()) => {
                            self.pinned = !self.pinned;
                            cx.notify();
                        }
                        Err(err) => self.notice(format!("无法切换窗口置顶 · {err}"), cx),
                    }
                }
            }
            Tool::Record if self.recording.is_some() => self.toggle_recording(cx),
            _ if self.picture.is_none() => {}
            Tool::Key(_) | Tool::Paste | Tool::Shake
                if self.automation.player.is_some() || self.automation.picking => {}
            Tool::Rotate => {
                self.release_contact();
                self.pause_for_rotation(cx);
                self.send(vec![scrcpy::ROTATE_DEVICE]);
            }
            Tool::Shake => self.shake(cx),
            Tool::Record => self.toggle_recording(cx),
            Tool::Key(keycode) => {
                if self.automation.recorder.is_some() {
                    self.release_contact();
                }
                if self.send_key(keycode)
                    && let (Some(recorder), Some(frame)) =
                        (&mut self.automation.recorder, &self.picture)
                    && let Some(step) = recorder.key(keycode, dimensions(frame), Instant::now())
                {
                    self.automation.add(step);
                    self.automation_changed(cx);
                }
            }
            Tool::Copy => self.copy_selection(cx),
            Tool::Paste => {
                let paste = transfers::read_paste(cx);
                let target = self.window;
                cx.spawn(async move |_, cx| {
                    let content = paste.await;
                    let _ = target.update(cx, |view, window, cx| match content {
                        transfers::Paste::Files(files) => view.receive_files(files, window, cx),
                        transfers::Paste::Text(text) if text.is_empty() => {
                            view.notice("剪贴板里没有文本或文件".into(), cx)
                        }
                        transfers::Paste::Text(text) => match scrcpy::serialize_clipboard(&text) {
                            Ok(packet) => view.send(packet),
                            Err(err) => view.notice(err, cx),
                        },
                    });
                })
                .detach();
            }
            Tool::Screenshot => self.screenshot(window, false, cx),
        }
    }

    fn receive_files(
        &mut self,
        files: Vec<crate::storage::Location>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.release_contact();
        let count = files.len();
        let directory = cx.global::<Desktop>().preferences.device(&self.serial);
        let queue = Transfers::for_device(&self.serial, cx);
        if transfers::submit_files(files, directory, &queue, cx) {
            if let Err(e) = open_tools(&self.serial, Tab::Activity, window, cx) {
                self.notice(e.to_string(), cx);
            }
        } else {
            self.notice(format!("已加入传输 · {count} 项"), cx);
        }
    }

    fn copy_selection(&mut self, cx: &mut Context<Self>) {
        if self.copying.is_some() {
            return;
        }
        let Some(session) = &self.session else { return };
        let reply = match session.request_copy() {
            Ok(reply) => reply,
            Err(e) => {
                self.notice(e, cx);
                return;
            }
        };
        let desktop = cx.global_mut::<Desktop>();
        desktop.clipboard_revision += 1;
        let revision = desktop.clipboard_revision;
        self.copying = Some(cx.spawn(async move |view, cx| {
            let timeout = cx.background_executor().timer(Duration::from_secs(3));
            let text = futures_lite::future::or(
                async { reply.recv().await.map_err(|_| "投屏连接已结束") },
                async {
                    timeout.await;
                    Err("设备没有返回文本，请选中文字后重试")
                },
            )
            .await;
            let _ = view.update(cx, |v, cx| {
                v.copying.take();
                if cx.global::<Desktop>().clipboard_revision != revision {
                    return;
                }
                match text {
                    Ok(text) if !text.is_empty() => {
                        cx.write_to_clipboard(ClipboardItem::new_string(text));
                        v.notice("已复制到电脑剪贴板".into(), cx);
                    }
                    Ok(_) => v.notice("设备剪贴板中没有文本".into(), cx),
                    Err(e) => v.notice(e.into(), cx),
                }
            });
        }));
    }

    fn shake(&mut self, cx: &mut Context<Self>) {
        if self.shaking {
            return;
        }
        let result = cx
            .global::<Desktop>()
            .streams
            .borrow_mut()
            .shake(&self.serial);
        let done = match result {
            Ok(done) => done,
            Err(e) => {
                self.notice(e, cx);
                return;
            }
        };
        self.shaking = true;
        cx.notify();
        cx.spawn(async move |view, cx| {
            let result = done
                .recv()
                .await
                .unwrap_or_else(|_| Err("传感器连接已结束".into()));
            let _ = view.update(cx, |v, cx| {
                v.shaking = false;
                v.notice(
                    match result {
                        Ok(()) => "已摇动模拟器".into(),
                        Err(e) => format!("摇一摇失败 · {e}"),
                    },
                    cx,
                );
            });
        })
        .detach();
    }

    fn toggle_recording(&mut self, cx: &mut Context<Self>) {
        if let Some(recording) = &mut self.recording {
            if !recording.stopping {
                recording.stopping = true;
                if let Some(session) = &self.session {
                    session.stop_recording();
                }
                cx.notify();
            }
            return;
        }
        let (Some(session), Some(frame)) = (&self.session, &self.picture) else {
            return;
        };
        let path = capture_path(
            &cx.global::<Desktop>().preferences.computer,
            &self.serial,
            "mp4",
        );
        let done = match session.start_recording(path, dimensions(frame)) {
            Ok(done) => done,
            Err(error) => {
                self.notice(format!("无法开始录屏 · {error}"), cx);
                return;
            }
        };
        let clock = cx.spawn(async |view, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                if view.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }
        });
        self.recording = Some(ActiveRecording {
            since: Instant::now(),
            stopping: false,
            _clock: clock,
        });
        cx.notify();
        cx.spawn(async move |view, cx| {
            let result = loop {
                match done.recv().await {
                    Ok(RecordingEvent::SlowDisk) => {
                        let _ = view.update(cx, |v, cx| {
                            if let Some(recording) = &mut v.recording {
                                recording.stopping = true;
                            }
                            v.notice("写盘速度不足，正在保存已录下的画面".into(), cx);
                        });
                    }
                    Ok(RecordingEvent::Finished(result)) => break result,
                    Err(_) => break Err("录屏写入线程已退出".into()),
                }
            };
            let _ = view.update(cx, |v, cx| {
                v.recording.take();
                if let Some(session) = &v.session {
                    session.stop_recording();
                }
                let message = match result {
                    Ok(saved) => {
                        let prefix = if saved.disk_too_slow {
                            "写盘速度不足，录屏已提前停止 · "
                        } else {
                            ""
                        };
                        if saved.paths.len() == 1 {
                            format!("{prefix}录屏已保存 · {}", saved.paths[0].display())
                        } else {
                            format!(
                                "{prefix}已保存 {} 段录屏 · {}",
                                saved.paths.len(),
                                saved.paths[0].display()
                            )
                        }
                    }
                    Err(error) => format!("录屏未完成 · {error}"),
                };
                v.notice(message, cx);
            });
        })
        .detach();
    }

    fn screenshot(&mut self, window: &Window, quick: bool, cx: &mut Context<Self>) {
        let Some(frame) = self
            .drawn
            .borrow()
            .as_ref()
            .map(|frame| frame.image.clone())
        else {
            return;
        };
        let directory = &cx.global::<Desktop>().preferences.computer;
        let default = capture_path(directory, &self.serial, "png");
        let dialog = (!quick).then(|| {
            cx.prompt_for_new_path(directory, default.file_name().and_then(|s| s.to_str()))
        });
        cx.spawn_in(window, async move |view, cx| {
            let path = if let Some(dialog) = dialog {
                match dialog.await {
                    Ok(Ok(Some(path))) => path,
                    Ok(Ok(None)) | Err(_) => return,
                    Ok(Err(error)) => {
                        let _ = view.update(cx, |v, cx| {
                            v.notice(format!("无法选择保存位置 · {error}"), cx)
                        });
                        return;
                    }
                }
            } else {
                default
            };
            let result = cx
                .background_executor()
                .spawn(async move { save_frame(&frame, &path, !quick) })
                .await;
            let _ = view.update(cx, |v, cx| {
                v.notice(
                    match result {
                        Ok(path) => format!("截图已保存 · {}", path.display()),
                        Err(error) => format!("保存截图失败 · {error}"),
                    },
                    cx,
                )
            });
        })
        .detach();
    }

    fn keyboard(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = &event.keystroke;
        if key.key == "f8" && !event.is_held {
            self.finish_automation(window, cx);
            return;
        }
        if key.key == "f11" {
            window.toggle_fullscreen();
            return;
        }
        if !window.is_window_active() || self.picture.is_none() || self.automation.panel {
            return;
        }
        if key.modifiers.control || key.modifiers.platform {
            if event.is_held || key.modifiers.alt {
                return;
            }
            match (key.key.as_str(), key.modifiers.shift) {
                ("c", false) => self.command(Tool::Copy, window, cx),
                ("v", false) => self.command(Tool::Paste, window, cx),
                ("r", false) => self.command(Tool::Rotate, window, cx),
                ("r", true) => self.command(Tool::Record, window, cx),
                ("s", shift) => self.screenshot(window, !shift, cx),
                _ => {}
            }
            return;
        }
        if key.modifiers.alt || key.modifiers.function {
            return;
        }
        if self.automation.player.is_some() || self.automation.picking {
            return;
        }
        let keycode = match key.key.as_str() {
            "escape" => 4,
            "enter" => 66,
            "backspace" => 67,
            "delete" => 112,
            "tab" => 61,
            "up" => 19,
            "down" => 20,
            "left" => 21,
            "right" => 22,
            "space" => 62,
            _ => {
                if let Some(text) = &key.key_char
                    && !text.is_empty()
                {
                    self.send(scrcpy::serialize_text(text));
                }
                return;
            }
        };
        self.command(Tool::Key(keycode), window, cx);
    }

    fn rail_button(
        &self,
        label: &'static str,
        symbol: Icon,
        tool: Tool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let theme = Palette::get(cx);
        let shortcut = if matches!(tool, Tool::Automation) && self.automation.active() {
            Some("F8")
        } else {
            tool.shortcut()
        };
        let available = self.picture.is_some()
            || matches!(
                tool,
                Tool::Devices
                    | Tool::Fullscreen
                    | Tool::Pin
                    | Tool::Files
                    | Tool::Terminal
                    | Tool::Automation
            );
        let enabled = available
            && !((self.automation.player.is_some() || self.automation.picking)
                && matches!(tool, Tool::Key(_) | Tool::Paste | Tool::Shake))
            && !(matches!(tool, Tool::Shake) && self.shaking)
            && !(matches!(tool, Tool::Record)
                && self.recording.as_ref().is_some_and(|r| r.stopping));
        let selected = (matches!(tool, Tool::Automation)
            && (self.automation.panel || self.automation.active()))
            || (matches!(tool, Tool::Pin) && self.pinned);
        let fg = if !enabled {
            mix(theme.ink, theme.surface, 0.55)
        } else if matches!(tool, Tool::Files | Tool::Terminal)
            || selected
            || (matches!(tool, Tool::Record) && self.recording.is_some())
        {
            theme.accent
        } else {
            theme.ink
        };
        square_button(label, label, TOOL_SIZE)
            .rounded_full()
            .when_some(shortcut, |b, keys| b.aria_keyshortcuts(keys))
            .tooltip(move |_, cx| hint(label.into(), shortcut, cx))
            .when(selected, |d| d.bg(rgb(theme.tint)).shadow_sm())
            .when(matches!(tool, Tool::Pin) && !self.system_pin_menu, |b| {
                b.aria_toggled(self.pinned.into())
            })
            .when(enabled, |b| {
                b.cursor_pointer()
                    .hover(move |s| s.bg(rgb(theme.tint)))
                    .active(move |s| s.bg(rgb(mix(theme.tint, theme.ink, 0.10))))
                    .map(|b| {
                        if matches!(tool, Tool::Pin) && self.system_pin_menu {
                            // Wayland's window menu uses the serial of the current mouse press.
                            b.on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |v, _, w, cx| v.command(tool, w, cx)),
                            )
                        } else {
                            b.on_click(cx.listener(move |v, _, w, cx| v.command(tool, w, cx)))
                        }
                    })
            })
            .child(icon(symbol, 20., fg))
    }
}

impl Render for Mirror {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Palette::get(cx);
        let picture = self.picture.clone();
        let drawn = self.drawn.clone();
        let view = cx.weak_entity();
        let stage = div()
            .id("screen")
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_hidden()
            .bg(rgb(0x080808))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|v, e: &MouseDownEvent, w, cx| {
                    w.focus(&v.focus, cx);
                    v.pointer("down", e.position, cx);
                }),
            )
            .on_mouse_move(
                cx.listener(|v, e: &MouseMoveEvent, _, cx| v.pointer("move", e.position, cx)),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|v, e: &MouseUpEvent, _, cx| v.pointer("up", e.position, cx)),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|v, e: &MouseUpEvent, _, cx| v.pointer("up", e.position, cx)),
            )
            .when_some(picture, |stage, frame| {
                stage.child(
                    canvas(
                        |_, _, _| (),
                        move |bounds, _, window, cx| {
                            let rect = fitted(bounds, dimensions(&frame));
                            if rect.size.width <= px(0.) || rect.size.height <= px(0.) {
                                return;
                            }
                            if let Err(error) = window.paint_image(
                                bounds,
                                rect,
                                Corners::default(),
                                frame.clone(),
                                0,
                                false,
                            ) {
                                window.defer(cx, move |window, cx| {
                                    let _ = view.update(cx, |v, cx| {
                                        v.disconnect_automation(cx);
                                        v.reader.take();
                                        v.session.take();
                                        v.clear_picture(window);
                                        v.error = Some(format!("绘制设备画面失败 · {error}"));
                                        cx.notify();
                                    });
                                });
                                return;
                            }
                            // A submitted scene still references its last atlas tile until the next paint.
                            let previous = drawn.borrow_mut().replace(PaintedFrame {
                                image: frame.clone(),
                                bounds: rect,
                            });
                            if let Some(old) = previous
                                && old.image.id != frame.id
                            {
                                let _ = window.drop_image(old.image);
                            }
                        },
                    )
                    .size_full(),
                )
            })
            .when(self.picture.is_none(), |stage| {
                stage.child(
                    div()
                        .size_full()
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .text_center()
                        .p(px(20.))
                        .gap(px(12.))
                        .text_color(rgb(RAIL_TEXT))
                        .child(icon(Icon::Phone, 30., theme.accent))
                        .child(if self.error.is_some() {
                            "投屏已中断"
                        } else {
                            "正在连接设备…"
                        })
                        .when_some(self.error.clone(), |d, err| {
                            d.child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(rgb(0xbfbfbf))
                                    .child(err),
                            )
                            .child(
                                button(theme, "retry", "重新投屏", Icon::Refresh, true)
                                    .on_click(cx.listener(|v, _, w, cx| v.connect(w, cx))),
                            )
                        }),
                )
            });
        let stage = div()
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .child(stage.size_full())
            .when_some(self.recording.as_ref(), |stage, recording| {
                let seconds = recording.since.elapsed().as_secs();
                let label = if recording.stopping {
                    "正在保存".into()
                } else {
                    format!("录屏 {:02}:{:02}  停止", seconds / 60, seconds % 60)
                };
                stage.child(
                    div()
                        .id("stop-recording-overlay")
                        .absolute()
                        .top(px(8.))
                        .left(px(8.))
                        .occlude()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .py(px(4.))
                        .px(px(7.))
                        .rounded_full()
                        .bg(alpha(RAIL, 0.91))
                        .text_color(rgb(WHITE))
                        .text_size(px(11.))
                        .child(dot(0xf46262))
                        .child(label)
                        .when(!recording.stopping, |b| {
                            b.cursor_pointer()
                                .on_click(cx.listener(|v, _, _, cx| v.toggle_recording(cx)))
                        }),
                )
            });
        let stage = div()
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .when(self.automation.active(), |s| {
                s.child(self.automation_overlay(cx))
            })
            .child(stage.flex_1().min_h_0().h_auto())
            .when(self.automation.panel, |s| {
                s.child(self.automation_panel(cx))
            });
        let rule = || {
            div()
                .h(px(1.))
                .w(px(24.))
                .my(px(3.))
                .flex_none()
                .bg(theme.divider())
        };
        let rail = div()
            .id("tool-rail")
            .w(px(RAIL_WIDTH))
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            .items_center()
            .overflow_y_scroll()
            .track_scroll(&self.rail_scroll)
            .gap(px(1.))
            .py(px(6.))
            .bg(theme.frost())
            .child(self.rail_button("返回", Icon::Back, Tool::Key(4), cx))
            .child(self.rail_button("主页", Icon::Home, Tool::Key(3), cx))
            .child(self.rail_button("最近任务", Icon::Recent, Tool::Key(187), cx))
            .child(rule())
            .child(self.rail_button("旋转", Icon::Rotate, Tool::Rotate, cx))
            .child(self.rail_button(
                if self.shaking {
                    "摇动中"
                } else {
                    "摇一摇"
                },
                Icon::Shake,
                Tool::Shake,
                cx,
            ))
            .child(self.rail_button("截屏", Icon::Camera, Tool::Screenshot, cx))
            .child(if self.recording.is_some() {
                self.rail_button("停止录屏", Icon::Stop, Tool::Record, cx)
            } else {
                self.rail_button("录屏", Icon::Record, Tool::Record, cx)
            })
            .child(rule())
            .child(self.rail_button("增大音量", Icon::VolumeUp, Tool::Key(24), cx))
            .child(self.rail_button("减小音量", Icon::VolumeDown, Tool::Key(25), cx))
            .child(self.rail_button("静音", Icon::Mute, Tool::Key(164), cx))
            .child(rule())
            .child(self.rail_button(
                if self.automation.recorder.is_some() {
                    "结束操作录制"
                } else if self.automation.player.is_some() {
                    "停止自动执行"
                } else if self.automation.picking {
                    "取消选点"
                } else {
                    "自动点击器"
                },
                Icon::Automation,
                Tool::Automation,
                cx,
            ))
            .child(self.rail_button("文件管理", Icon::Folder, Tool::Files, cx))
            .child(self.rail_button("终端", Icon::Terminal, Tool::Terminal, cx))
            .child(self.rail_button("复制到电脑", Icon::Copy, Tool::Copy, cx))
            .child(self.rail_button("粘贴到设备", Icon::Paste, Tool::Paste, cx))
            .child(self.rail_button("全屏", Icon::Expand, Tool::Fullscreen, cx))
            .child(self.rail_button(
                if self.system_pin_menu {
                    "窗口菜单 · 置顶"
                } else if self.pinned {
                    "取消置顶"
                } else {
                    "窗口置顶"
                },
                Icon::Pin,
                Tool::Pin,
                cx,
            ))
            .child(div().flex_1())
            .child(rule())
            .child(self.rail_button("设备管理", Icon::Devices, Tool::Devices, cx));
        let rail = div()
            .relative()
            .w(px(RAIL_WIDTH))
            .h_full()
            .flex_none()
            .bg(rgb(theme.paper))
            .child(rail)
            .child(tool_scrollbar(&self.rail_scroll, theme));
        let inset = titlebar::mirror_inset(w);
        div()
            .id("mirror-drop")
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(theme.paper))
            .drag_over::<ExternalPaths>(move |s, _, _, _| {
                s.border_2().border_color(rgb(theme.accent))
            })
            .on_drop(cx.listener(|v, paths: &ExternalPaths, window, cx| {
                v.receive_files(
                    paths
                        .paths()
                        .iter()
                        .cloned()
                        .map(crate::storage::Location::Computer)
                        .collect(),
                    window,
                    cx,
                );
            }))
            .font_family(typeface())
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::keyboard))
            .when(titlebar::mirror_height(w) > px(0.), |root| {
                let title = self.title.clone();
                root.child(
                    titlebar::bar(titlebar::MIRROR_HEIGHT, 10., w, cx)
                        .bg(theme.frost())
                        .text_color(rgb(theme.ink))
                        .child(icon(Icon::Phone, 16., theme.muted))
                        .child(
                            div()
                                .id("mirror-title")
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .px(px(7.))
                                .text_size(px(12.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(title.clone())
                                .tooltip(move |_, cx| hint(title.clone(), None, cx)),
                        )
                        .children(titlebar::controls(w, theme)),
                )
            })
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .pl(inset.width)
                    .pb(inset.height)
                    .child(stage)
                    .child(rail),
            )
            // Leave the tool rail and automation actions accessible even during a notice.
            .child(self.toasts.overlay().pr(px(RAIL_WIDTH)).pb(px(40.)))
            .children(titlebar::resize_edges(w))
    }
}

fn dimensions(image: &RenderImage) -> (u16, u16) {
    let size = image.size(0);
    (size.width.0 as u16, size.height.0 as u16)
}

fn fitted(area: Bounds<Pixels>, (width, height): (u16, u16)) -> Bounds<Pixels> {
    let scale = (f32::from(area.size.width) / f32::from(width))
        .min(f32::from(area.size.height) / f32::from(height));
    let size = size(px(f32::from(width) * scale), px(f32::from(height) * scale));
    Bounds::new(
        point(
            area.left() + (area.size.width - size.width) * 0.5,
            area.top() + (area.size.height - size.height) * 0.5,
        ),
        size,
    )
}

fn video_point(
    area: Bounds<Pixels>,
    (w, h): (u16, u16),
    p: Point<Pixels>,
    clamp: bool,
) -> Option<(i32, i32)> {
    if area.size.width <= px(0.) || area.size.height <= px(0.) {
        return None;
    }
    if !clamp
        && (p.x < area.left() || p.y < area.top() || p.x >= area.right() || p.y >= area.bottom())
    {
        return None;
    }
    let x = ((p.x - area.left()) / area.size.width * f32::from(w)).floor() as i32;
    let y = ((p.y - area.top()) / area.size.height * f32::from(h)).floor() as i32;
    Some((x.clamp(0, i32::from(w) - 1), y.clamp(0, i32::from(h) - 1)))
}

fn fit_window((w, h): (u16, u16), window: &mut Window, cx: &App) {
    let available = if let Some(display) = window.display(cx).or_else(|| cx.primary_display()) {
        let area = display.visible_bounds();
        let origin = window.bounds().origin;
        size(
            (area.right() - origin.x - px(12.)).min(area.size.width * 0.80),
            (area.bottom() - origin.y - px(40.)).min(area.size.height * 0.80),
        )
    } else {
        // A display can be unavailable while a native window is first appearing.
        let viewport = window.viewport_size();
        let extent = viewport.width.max(viewport.height);
        size(extent, extent)
    };
    let inset = titlebar::mirror_inset(window);
    let width = (f32::from(available.width - inset.width) - RAIL_WIDTH).max(1.);
    let title = titlebar::mirror_height(window);
    let height = f32::from(available.height - title - inset.height).max(1.);
    let scale = (width / f32::from(w)).min(height / f32::from(h)).min(1.);
    window.resize(size(
        px((f32::from(w) * scale).round() + RAIL_WIDTH) + inset.width,
        px((f32::from(h) * scale).round()) + title + inset.height,
    ));
}

fn save_frame(frame: &RenderImage, path: &Path, replace: bool) -> Result<PathBuf, String> {
    // A save dialog can only confirm replacement for the exact name it returned.
    let replace = replace && path.extension().is_some();
    let mut path = path.to_owned();
    if let Some(extension) = path.extension() {
        if !extension.eq_ignore_ascii_case("png") {
            return Err("请使用 .png 扩展名保存截图".into());
        }
    } else {
        path.set_extension("png");
    }
    let (w, h) = dimensions(frame);
    let mut rgba = frame.as_bytes(0).ok_or("没有可保存的画面")?.to_vec();
    for p in rgba.as_chunks_mut::<4>().0 {
        p.swap(0, 2);
    }
    let directory = path.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(directory).map_err(|e| e.to_string())?;
    let mut file = tempfile::NamedTempFile::new_in(directory).map_err(|e| e.to_string())?;
    image::codecs::png::PngEncoder::new(file.as_file_mut())
        .write_image(
            &rgba,
            u32::from(w),
            u32::from(h),
            image::ExtendedColorType::Rgba8,
        )
        .map_err(|e| e.to_string())?;
    if replace {
        file.persist(&path)
    } else {
        file.persist_noclobber(&path)
    }
    .map_err(|e| e.to_string())?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::{fitted, save_frame, video_point};
    use gpui::{Bounds, RenderImage, point, px, size};
    #[test]
    fn letterbox_and_drag_coordinates_follow_the_visible_picture() {
        let outer = Bounds::new(point(px(10.), px(20.)), size(px(300.), px(300.)));
        let image = fitted(outer, (200, 100));
        assert_eq!(image.origin, point(px(10.), px(95.)));
        assert_eq!(
            video_point(image, (200, 100), point(px(160.), px(170.)), false),
            Some((100, 50))
        );
        assert_eq!(
            video_point(image, (200, 100), point(px(11.), px(94.)), false),
            None
        );
        assert_eq!(
            video_point(image, (200, 100), point(px(400.), px(300.)), true),
            Some((199, 99))
        );
        let rotated = fitted(outer, (100, 200));
        assert_eq!(rotated.origin, point(px(85.), px(20.)));
    }

    #[test]
    fn screenshot_preserves_device_colors_and_dimensions() {
        let dir = tempfile::tempdir().unwrap();
        let frame = RenderImage::new([image::Frame::new(image::RgbaImage::from_pixel(
            2,
            1,
            image::Rgba([0, 0, 255, 255]),
        ))]);
        let path = save_frame(&frame, &dir.path().join("capture"), false).unwrap();
        assert!(save_frame(&frame, &path, false).is_err());
        assert!(save_frame(&frame, &dir.path().join("capture"), true).is_err());
        let image = image::open(path).unwrap().to_rgba8();
        assert_eq!(image.dimensions(), (2, 1));
        assert_eq!(image.get_pixel(0, 0).0, [255, 0, 0, 255]);
    }
}

#[cfg(all(test, feature = "window-tests", target_os = "windows"))]
#[path = "window_tests.rs"]
pub(crate) mod window_tests;
