use crate::style::*;
use alacritty_terminal::{
    Term,
    event::{Event, EventListener},
    grid::{Dimensions, Scroll},
    index::{Column, Line, Point as GridPoint, Side},
    selection::{Selection, SelectionType},
    term::{
        Config, TermMode,
        cell::{Cell, Flags},
    },
    vte::ansi::{Color, NamedColor, Processor},
};
use droidpilot_device::host_shell::terminal_command;
use gpui::{prelude::*, *};
use portable_pty::{ChildKiller, MasterPty, PtySize, native_pty_system};
use std::{
    cell::RefCell,
    io::{Read, Write},
    ops::Range,
    rc::Rc,
    sync::mpsc,
    thread,
};

const ROW_HEIGHT: f32 = 20.;
const FONT_SIZE: f32 = 14.;
const FG: u32 = 0xe4eaf3;

#[derive(Clone, Copy, PartialEq, Eq)]
struct GridSize {
    rows: u16,
    cols: u16,
}
impl Dimensions for GridSize {
    fn total_lines(&self) -> usize {
        self.rows.into()
    }
    fn screen_lines(&self) -> usize {
        self.rows.into()
    }
    fn columns(&self) -> usize {
        self.cols.into()
    }
}
impl GridSize {
    fn pty(self) -> PtySize {
        PtySize {
            rows: self.rows,
            cols: self.cols,
            pixel_width: 0,
            pixel_height: 0,
        }
    }
}

#[derive(Clone, Default)]
struct Replies(Rc<RefCell<Vec<String>>>);
impl EventListener for Replies {
    fn send_event(&self, event: Event) {
        if let Event::PtyWrite(data) = event {
            self.0.borrow_mut().push(data);
        }
    }
}

enum Output {
    Data(Vec<u8>),
    End(String),
}

struct Session {
    master: Box<dyn MasterPty + Send>,
    input: mpsc::Sender<Vec<u8>>,
    killer: Box<dyn ChildKiller + Send + Sync>,
    shell: String,
}
impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.killer.kill();
    }
}

impl Session {
    fn open(
        serial: Option<&str>,
        size: GridSize,
        output: async_channel::Sender<Output>,
    ) -> Result<Self, String> {
        let (shell, mut command) = terminal_command(serial);
        if serial.is_none() {
            command.env_remove("ANDROID_SERIAL");
        }
        command.env("TERM", "xterm-256color");
        let pair = native_pty_system()
            .openpty(size.pty())
            .map_err(|e| e.to_string())?;
        let mut reader = pair.master.try_clone_reader().map_err(|e| e.to_string())?;
        let mut writer = pair.master.take_writer().map_err(|e| e.to_string())?;
        let mut child = pair
            .slave
            .spawn_command(command)
            .map_err(|e| e.to_string())?;
        let killer = child.clone_killer();
        drop(pair.slave);
        let (input, writes) = mpsc::channel::<Vec<u8>>();
        let errors = output.clone();
        thread::spawn(move || {
            for bytes in writes {
                if let Err(e) = writer.write_all(&bytes).and_then(|_| writer.flush()) {
                    let _ = errors.send_blocking(Output::End(e.to_string()));
                    break;
                }
            }
        });
        // ConPTY's output pipe can outlive its child. Wait independently to release the master on exit.
        let exit = output.clone();
        thread::spawn(move || {
            let message = child
                .wait()
                .map(|s| format!("会话已结束 · {s}"))
                .unwrap_or_else(|e| e.to_string());
            let _ = exit.send_blocking(Output::End(message));
        });
        thread::spawn(move || {
            let mut buf = [0; 8192];
            while let Ok(n) = reader.read(&mut buf) {
                if n == 0
                    || output
                        .send_blocking(Output::Data(buf[..n].to_vec()))
                        .is_err()
                {
                    break;
                }
            }
        });
        let shell = std::path::Path::new(&shell)
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        Ok(Self {
            master: pair.master,
            input,
            killer,
            shell,
        })
    }
}

pub struct Terminal {
    pub focus: FocusHandle,
    serial: Option<String>,
    session: Option<Session>,
    status: String,
    ended: bool,
    grid: Term<Replies>,
    parser: Processor,
    replies: Replies,
    dims: GridSize,
    cell_width: f32,
    scroll_pixels: f32,
    screen_origin: Rc<std::cell::Cell<Point<Pixels>>>,
    selecting: bool,
    marked: String,
    reader: Option<Task<()>>,
}

impl Terminal {
    pub fn new(serial: Option<String>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let dims = GridSize { rows: 22, cols: 80 };
        let replies = Replies::default();
        let mut term = Self {
            focus: cx.focus_handle(),
            serial,
            session: None,
            status: String::new(),
            ended: false,
            grid: Term::new(Config::default(), &dims, replies.clone()),
            parser: Processor::new(),
            replies,
            dims,
            cell_width: 8.,
            scroll_pixels: 0.,
            screen_origin: Default::default(),
            selecting: false,
            marked: String::new(),
            reader: None,
        };
        window.focus(&term.focus, cx);
        term.start(cx);
        term
    }

    fn start(&mut self, cx: &mut Context<Self>) {
        self.session.take();
        self.status = "正在启动…".into();
        self.ended = false;
        self.parser = Processor::new();
        self.grid = Term::new(Config::default(), &self.dims, self.replies.clone());
        self.scroll_pixels = 0.;
        self.marked.clear();
        let (tx, rx) = async_channel::bounded(64);
        let (serial, size) = (self.serial.clone(), self.dims);
        self.reader = Some(cx.spawn(async move |view, cx| {
            let session = cx
                .background_executor()
                .spawn(async move { Session::open(serial.as_deref(), size, tx) })
                .await;
            if !view
                .update(cx, |t, cx| {
                    match session {
                        Ok(s) => {
                            let _ = s.master.resize(t.dims.pty());
                            t.status = s.shell.clone();
                            t.session = Some(s);
                        }
                        Err(e) => {
                            t.status = format!("终端启动失败 · {e}");
                            t.ended = true;
                        }
                    }
                    cx.notify();
                    !t.ended
                })
                .unwrap_or(false)
            {
                return;
            }
            while let Ok(first) = rx.recv().await {
                if view
                    .update(cx, |t, cx| {
                        for item in std::iter::once(first)
                            .chain(std::iter::from_fn(|| rx.try_recv().ok()).take(15))
                        {
                            match item {
                                Output::Data(bytes) => t.parser.advance(&mut t.grid, &bytes),
                                Output::End(msg) => {
                                    t.status = msg;
                                    t.ended = true;
                                    t.session.take();
                                }
                            }
                        }
                        for reply in t.replies.0.take() {
                            t.write(reply.as_bytes());
                        }
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
            }
        }));
        cx.notify();
    }

    fn resize(&mut self, bounds: Bounds<Pixels>, cx: &mut Context<Self>) {
        let size = GridSize {
            rows: (f32::from(bounds.size.height) / ROW_HEIGHT)
                .floor()
                .clamp(2., 300.) as u16,
            cols: (f32::from(bounds.size.width) / self.cell_width)
                .floor()
                .clamp(2., 600.) as u16,
        };
        if size == self.dims {
            return;
        }
        self.dims = size;
        self.grid.resize(size);
        if let Some(s) = &self.session
            && let Err(e) = s.master.resize(size.pty())
        {
            self.status = e.to_string();
        }
        cx.notify();
    }

    fn write(&self, bytes: &[u8]) {
        if let Some(s) = &self.session {
            let _ = s.input.send(bytes.to_vec());
        }
    }

    fn input(&mut self, data: &str, cx: &mut Context<Self>) {
        self.grid.selection = None;
        self.grid.scroll_display(Scroll::Bottom);
        self.write(data.as_bytes());
        cx.notify();
    }

    fn paste_text(&mut self, text: String, cx: &mut Context<Self>) {
        let text = text.replace("\r\n", "\n");
        if self.grid.mode().contains(TermMode::BRACKETED_PASTE) {
            self.input(
                &format!("\x1b[200~{}\x1b[201~", text.replace('\x1b', "")),
                cx,
            );
        } else {
            self.input(&text.replace('\n', "\r"), cx);
        }
    }

    fn key(&mut self, event: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let key = &event.keystroke;
        let m = key.modifiers;
        if !self.marked.is_empty() {
            return;
        }
        if !m.alt
            && key.key.eq_ignore_ascii_case("c")
            && ((cfg!(target_os = "macos") && m.platform)
                || (m.control && (m.shift || (!cfg!(target_os = "macos") && self.has_selection()))))
        {
            if let Some(text) = self
                .grid
                .selection_to_string()
                .filter(|text| !text.is_empty())
            {
                crate::write_clipboard(ClipboardItem::new_string(text), cx);
            }
        } else if !m.alt
            && (if cfg!(target_os = "macos") {
                m.platform
            } else {
                m.control
            })
            && key.key.eq_ignore_ascii_case("v")
        {
            self.paste(cx);
        } else if m.shift && matches!(key.key.as_str(), "pageup" | "pagedown") {
            self.grid.scroll_display(if key.key == "pageup" {
                Scroll::PageUp
            } else {
                Scroll::PageDown
            });
            cx.notify();
        } else if m.control
            && !m.alt
            && key.key.len() == 1
            && key.key.as_bytes()[0].is_ascii_alphabetic()
        {
            self.write(&[key.key.as_bytes()[0].to_ascii_uppercase() & 31]);
        } else {
            let application = self.grid.mode().contains(TermMode::APP_CURSOR);
            let data = match key.key.as_str() {
                "enter" => "\r",
                "escape" => "\x1b",
                "backspace" => "\x7f",
                "delete" => "\x1b[3~",
                "tab" if m.shift => "\x1b[Z",
                "tab" => "\t",
                "up" if application => "\x1bOA",
                "down" if application => "\x1bOB",
                "right" if application => "\x1bOC",
                "left" if application => "\x1bOD",
                "up" => "\x1b[A",
                "down" => "\x1b[B",
                "right" => "\x1b[C",
                "left" => "\x1b[D",
                "home" => "\x1b[H",
                "end" => "\x1b[F",
                "pageup" => "\x1b[5~",
                "pagedown" => "\x1b[6~",
                _ => return, // Printable input and IME commits arrive through EntityInputHandler.
            };
            self.input(data, cx);
        }
        cx.stop_propagation();
        w.prevent_default();
    }

    fn paste(&mut self, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            self.paste_text(text, cx);
        }
    }

    fn has_selection(&self) -> bool {
        self.grid.selection.as_ref().is_some_and(|s| !s.is_empty())
    }

    fn selection_point(&self, position: Point<Pixels>) -> (GridPoint, Side) {
        let relative = position - self.screen_origin.get();
        let x =
            (f32::from(relative.x) / self.cell_width).clamp(0., f32::from(self.dims.cols) - 0.001);
        let y = (f32::from(relative.y) / ROW_HEIGHT)
            .floor()
            .clamp(0., f32::from(self.dims.rows - 1));
        (
            GridPoint::new(
                Line(y as i32 - self.grid.grid().display_offset() as i32),
                Column(x as usize),
            ),
            if x.fract() < 0.5 {
                Side::Left
            } else {
                Side::Right
            },
        )
    }

    fn extend_selection(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        if self.selecting {
            let (point, side) = self.selection_point(position);
            if let Some(selection) = &mut self.grid.selection {
                selection.update(point, side);
                cx.notify();
            }
        }
    }

    fn line(&self, row: usize, theme: Palette) -> (String, Vec<(Range<usize>, HighlightStyle)>) {
        let line = Line(row as i32 - self.grid.grid().display_offset() as i32);
        let cells = &self.grid.grid()[line];
        let selection = self
            .grid
            .selection
            .as_ref()
            .and_then(|s| s.to_range(&self.grid));
        let mut text = String::new();
        let mut runs: Vec<(Range<usize>, HighlightStyle)> = Vec::new();
        for col in 0..self.dims.columns() {
            let cell = &cells[Column(col)];
            if cell.flags.contains(Flags::WIDE_CHAR_SPACER) {
                continue;
            }
            let start = text.len();
            text.push(if cell.flags.contains(Flags::HIDDEN) {
                ' '
            } else {
                cell.c
            });
            if let Some(extra) = cell.zerowidth() {
                text.extend(extra);
            }
            let mut style = cell_style(cell, theme);
            if selection.is_some_and(|s| s.contains(GridPoint::new(line, Column(col)))) {
                style.background_color = Some(rgb(theme.primary).into());
                style.color = Some(rgb(theme.on_primary).into());
            }
            if style != HighlightStyle::default() {
                if let Some((range, previous)) = runs.last_mut()
                    && *previous == style
                    && range.end == start
                {
                    range.end = text.len();
                } else {
                    runs.push((start..text.len(), style));
                }
            }
        }
        (text, runs)
    }

    fn copy_screen(&self, cx: &mut App) {
        if let Some(text) = self
            .grid
            .selection_to_string()
            .filter(|text| !text.is_empty())
        {
            crate::write_clipboard(ClipboardItem::new_string(text), cx);
            return;
        }
        let text = (0..self.dims.screen_lines())
            .map(|r| self.line(r, Palette::get(cx)).0.trim_end().to_owned())
            .collect::<Vec<_>>()
            .join("\n");
        crate::write_clipboard(ClipboardItem::new_string(text.trim_end().to_owned()), cx);
    }

    fn cursor(&self) -> (f32, f32) {
        let p = self.grid.grid().cursor.point;
        (
            p.column.0 as f32 * self.cell_width,
            (p.line.0 + self.grid.grid().display_offset() as i32) as f32 * ROW_HEIGHT,
        )
    }
}

fn cell_style(c: &Cell, theme: Palette) -> HighlightStyle {
    let (mut fg, mut bg) = (color(c.fg, theme), color(c.bg, theme));
    if c.flags.contains(Flags::INVERSE) {
        std::mem::swap(&mut fg, &mut bg);
    }
    let dim = c.flags.contains(Flags::DIM);
    if dim {
        fg = mix(fg, bg, 0.35);
    }
    // Resolve against the cell's actual background, including reverse video. ANSI backgrounds
    // retain their colors; only unreadable foregrounds are adjusted, for all ANSI color formats.
    if fg != theme.ink || bg != theme.paper {
        fg = readable_foreground(fg, bg, if dim { 3. } else { 4.5 });
    }
    HighlightStyle {
        color: (fg != theme.ink).then(|| rgb(fg).into()),
        background_color: (bg != theme.paper).then(|| rgb(bg).into()),
        font_weight: c.flags.contains(Flags::BOLD).then_some(FontWeight::BOLD),
        ..Default::default()
    }
}

fn readable_foreground(mut fg: u32, bg: u32, minimum: f32) -> u32 {
    if contrast(fg, bg) >= minimum {
        return fg;
    }
    let target = if contrast(0, bg) > contrast(WHITE, bg) {
        0
    } else {
        WHITE
    };
    while contrast(fg, bg) < minimum {
        let next = mix(fg, target, 0.12);
        // Integer channels can stop changing before reaching the required contrast.
        if next == fg {
            return target;
        }
        fg = next;
    }
    fg
}

fn color(c: Color, theme: Palette) -> u32 {
    const BASIC: [u32; 16] = [
        0x333942, 0xef8791, 0x91c99c, 0xe7c87b, 0x84afff, 0xc5a2e9, 0x81c8d0, FG, 0x758295,
        0xffa0a9, 0xa9e4b4, 0xf3df9d, 0xa3c5ff, 0xdfbef6, 0x9de7ee, 0xffffff,
    ];
    match c {
        Color::Spec(s) => u32::from_be_bytes([0, s.r, s.g, s.b]),
        Color::Named(NamedColor::Background) => theme.paper,
        Color::Named(NamedColor::Foreground) => theme.ink,
        Color::Named(n) => BASIC.get(n as usize).copied().unwrap_or(theme.ink),
        Color::Indexed(i @ 0..16) => BASIC[i as usize],
        Color::Indexed(i @ 16..232) => {
            let n = i - 16;
            let v = |k: u8| if k == 0 { 0 } else { 55 + k * 40 };
            u32::from_be_bytes([0, v(n / 36), v(n / 6 % 6), v(n % 6)])
        }
        Color::Indexed(i) => u32::from(i - 232) * 0x0a0a0a + 0x080808,
    }
}

impl Render for Terminal {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Palette::get(cx);
        let family = if cfg!(windows) {
            "Consolas"
        } else if cfg!(target_os = "macos") {
            "Menlo"
        } else {
            "monospace"
        };
        let id = w.text_system().resolve_font(&font(family));
        self.cell_width = w
            .text_system()
            .ch_advance(id, px(FONT_SIZE))
            .map(f32::from)
            .unwrap_or(8.);
        let (x, y) = self.cursor();
        let focused = self.focus.is_focused(w);
        let focus = self.focus.clone();
        let entity = cx.entity();
        let view = cx.weak_entity();
        let screen_origin = self.screen_origin.clone();
        let marker = canvas(
            |_, _, _| (),
            move |bounds, _, w, cx| {
                screen_origin.set(bounds.origin);
                w.handle_input(&focus, ElementInputHandler::new(bounds, entity.clone()), cx);
                let size_changed = entity.read(cx).dims;
                let cell = entity.read(cx).cell_width;
                if (f32::from(bounds.size.width) / cell)
                    .floor()
                    .clamp(2., 600.) as u16
                    != size_changed.cols
                    || (f32::from(bounds.size.height) / ROW_HEIGHT)
                        .floor()
                        .clamp(2., 300.) as u16
                        != size_changed.rows
                {
                    let view = view.clone();
                    w.defer(cx, move |_, cx| {
                        let _ = view.update(cx, |t, cx| t.resize(bounds, cx));
                    });
                }
            },
        )
        .absolute()
        .inset_0();
        div()
            .flex()
            .flex_col()
            .size_full()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(9.))
                    .px(px(16.))
                    .h(px(50.))
                    .child(icon(Icon::Terminal, 17., theme.accent))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(px(13.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(self.status.clone()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .truncate()
                            .text_size(px(12.))
                            .text_color(rgb(theme.muted))
                            .child(format!(
                                "内置 ADB · {}",
                                self.serial.as_deref().unwrap_or("本机")
                            )),
                    )
                    .child(
                        button(
                            theme,
                            "copy-screen",
                            if self.has_selection() {
                                "复制选区"
                            } else {
                                "复制屏幕"
                            },
                            Icon::Copy,
                            false,
                        )
                        .on_click(cx.listener(|t, _, _, cx| t.copy_screen(cx))),
                    )
                    .child(
                        button(theme, "paste-terminal", "粘贴", Icon::Paste, false).on_click(
                            cx.listener(|t, _, w, cx| {
                                w.focus(&t.focus, cx);
                                t.paste(cx);
                            }),
                        ),
                    )
                    .when(self.ended, |bar| {
                        bar.child(
                            button(theme, "restart", "重新打开", Icon::Refresh, true).on_click(
                                cx.listener(|t, _, w, cx| {
                                    t.start(cx);
                                    w.focus(&t.focus, cx);
                                }),
                            ),
                        )
                    }),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .bg(rgb(theme.paper))
                    .rounded_b(px(PANEL_RADIUS - 1.))
                    .p(px(12.))
                    .child(
                        div()
                            .id("pty-screen")
                            .relative()
                            .size_full()
                            .overflow_hidden()
                            .font_family(family)
                            .text_size(px(FONT_SIZE))
                            .text_color(rgb(theme.ink))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|t, e: &MouseDownEvent, w, cx| {
                                    w.focus(&t.focus, cx);
                                    let (point, side) = t.selection_point(e.position);
                                    let ty = match e.click_count {
                                        2 => SelectionType::Semantic,
                                        3 => SelectionType::Lines,
                                        _ => SelectionType::Simple,
                                    };
                                    t.grid.selection = Some(Selection::new(ty, point, side));
                                    t.selecting = true;
                                    cx.notify();
                                }),
                            )
                            .on_mouse_move(cx.listener(|t, e: &MouseMoveEvent, _, cx| {
                                if e.pressed_button == Some(MouseButton::Left) {
                                    t.extend_selection(e.position, cx);
                                } else {
                                    t.selecting = false;
                                }
                            }))
                            .on_mouse_up(
                                MouseButton::Left,
                                cx.listener(|t, e: &MouseUpEvent, _, cx| {
                                    t.extend_selection(e.position, cx);
                                    t.selecting = false;
                                }),
                            )
                            .on_mouse_up_out(
                                MouseButton::Left,
                                cx.listener(|t, e: &MouseUpEvent, _, cx| {
                                    t.extend_selection(e.position, cx);
                                    t.selecting = false;
                                }),
                            )
                            .on_scroll(cx.listener(|t, e: &ScrollEvent, _, cx| {
                                t.scroll_pixels += f32::from(e.delta.pixel_delta(px(ROW_HEIGHT)).y);
                                let lines = (t.scroll_pixels / ROW_HEIGHT).trunc() as i32;
                                if lines != 0 {
                                    t.scroll_pixels %= ROW_HEIGHT;
                                    let previous = t.grid.grid().display_offset();
                                    t.grid.scroll_display(Scroll::Delta(lines));
                                    if t.grid.grid().display_offset() != previous {
                                        cx.notify();
                                    }
                                }
                            }))
                            .children((0..self.dims.screen_lines()).map(|r| {
                                let (text, highlights) = self.line(r, theme);
                                div()
                                    .h(px(ROW_HEIGHT))
                                    .line_height(px(ROW_HEIGHT))
                                    .whitespace_nowrap()
                                    .child(StyledText::new(text).with_highlights(highlights))
                            }))
                            .when(
                                focused
                                    && !self.ended
                                    && self.grid.mode().contains(TermMode::SHOW_CURSOR),
                                |d| {
                                    d.child(
                                        div()
                                            .absolute()
                                            .left(px(x))
                                            .top(px(y + ROW_HEIGHT - 3.))
                                            .w(px(self.cell_width))
                                            .h(px(2.))
                                            .bg(rgb(theme.accent)),
                                    )
                                },
                            )
                            .when(!self.marked.is_empty(), |d| {
                                d.child(
                                    div()
                                        .absolute()
                                        .left(px(x))
                                        .top(px(y))
                                        .bg(rgb(theme.tint))
                                        .child(self.marked.clone()),
                                )
                            })
                            .child(marker),
                    ),
            )
    }
}

impl EntityInputHandler for Terminal {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        adjusted: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let units: Vec<_> = self.marked.encode_utf16().collect();
        let range = range.start.min(units.len())..range.end.min(units.len());
        *adjusted = Some(range.clone());
        Some(String::from_utf16_lossy(&units[range]))
    }
    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let pos = self.marked.encode_utf16().count();
        Some(UTF16Selection {
            range: pos..pos,
            reversed: false,
        })
    }
    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        (!self.marked.is_empty()).then(|| 0..self.marked.encode_utf16().count())
    }
    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.marked.clear();
        cx.notify();
    }
    fn replace_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.marked.clear();
        self.input(text, cx);
    }
    fn replace_and_mark_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        _: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.marked = text.into();
        cx.notify();
    }
    fn bounds_for_range(
        &mut self,
        _: Range<usize>,
        b: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let (x, y) = self.cursor();
        Some(Bounds::new(
            b.origin + point(px(x), px(y)),
            size(px(self.cell_width), px(ROW_HEIGHT)),
        ))
    }
    fn character_index_for_point(
        &mut self,
        _: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::{Config, GridSize, Output, Processor, Replies, Session, Term};
    use crate::style::{Mode, Palette, contrast};
    use gpui::WindowAppearance;
    use std::thread;
    use std::time::{Duration, Instant};

    fn sample_colors(sgr: &str, theme: Palette) -> (u32, u32) {
        let mut grid = Term::new(
            Config::default(),
            &GridSize { rows: 2, cols: 80 },
            Replies::default(),
        );
        let mut parser: Processor = Processor::new();
        parser.advance(&mut grid, format!("\x1b[{sgr}mX").as_bytes());
        let style = super::cell_style(&grid.grid()[super::Line(0)][super::Column(0)], theme);
        let unpack = |c: Option<gpui::Hsla>, fallback| {
            c.map(|c| {
                let c = c.to_rgb();
                ((c.r * 255.).round() as u32) << 16
                    | ((c.g * 255.).round() as u32) << 8
                    | (c.b * 255.).round() as u32
            })
            .unwrap_or(fallback)
        };
        (
            unpack(style.color, theme.ink),
            unpack(style.background_color, theme.paper),
        )
    }

    #[test]
    fn terminal_colors_keep_input_and_predictions_readable() {
        for mode in [Mode::Light, Mode::Dark] {
            let theme = Palette::new(mode, None, WindowAppearance::Light);
            for sgr in [
                "0",
                "93",
                "37;40",
                "30;47",
                "38;5;226",
                "38;2;255;255;0",
                "38;5;238",
                "7;93",
                "38;2;3;3;3;48;2;117;117;117",
            ] {
                let (fg, bg) = sample_colors(sgr, theme);
                assert!(
                    contrast(fg, bg) >= 4.49,
                    "{mode:?}, SGR {sgr}: #{fg:06x} on #{bg:06x}"
                );
            }
            let (normal, bg) = sample_colors("36", theme);
            let (dim, dim_bg) = sample_colors("2;36", theme);
            assert_eq!(bg, dim_bg);
            assert!(contrast(dim, bg) >= 2.99);
            assert!(
                contrast(dim, bg) < contrast(normal, bg),
                "SGR 2 must remain visibly dimmer"
            );
        }
    }

    #[test]
    fn terminal_backgrounds_and_readable_explicit_colors_keep_their_values() {
        let light = Palette::new(Mode::Light, None, WindowAppearance::Light);
        let dark = Palette::new(Mode::Dark, None, WindowAppearance::Dark);
        for sgr in ["37;40", "30;47", "30;48;5;226", "30;48;2;123;180;220"] {
            assert_eq!(
                sample_colors(sgr, light).1,
                sample_colors(sgr, dark).1,
                "SGR {sgr}"
            );
        }
        assert_eq!(sample_colors("38;2;128;0;0", light).0, 0x800000);
        assert_eq!(sample_colors("38;2;128;255;255", dark).0, 0x80ffff);
        assert_eq!(sample_colors("31m\x1b[0", light), (light.ink, light.paper));
        assert_eq!(sample_colors("31m\x1b[0", dark), (dark.ink, dark.paper));
    }

    #[cfg(feature = "window-tests")]
    #[gpui::test]
    fn terminal_scroll_accumulates_touchpad_motion_per_session(cx: &mut gpui::TestAppContext) {
        use super::Terminal;
        use gpui::{ScrollDelta, ScrollEvent, VisualTestContext, point, px};
        let tmp = tempfile::tempdir().unwrap();
        cx.update(|app| {
            crate::initialize_at(app, Default::default(), tmp.path().join("prefs.json"))
        });
        let (terminal, ui) = cx.add_window_view(|w, cx| {
            let mut terminal = Terminal::new(None, w, cx);
            // Drive the actual view with deterministic terminal data instead of a host shell.
            terminal.reader.take();
            terminal
        });
        ui.update(|w, app| w.draw(app).clear(app));
        let origin = terminal.update(ui, |t, _| {
            t.parser
                .advance(&mut t.grid, "test row\r\n".repeat(180).as_bytes());
            t.screen_origin.get() + point(px(12.), px(12.))
        });
        let scroll = |ui: &mut VisualTestContext, delta| {
            ui.simulate_event(ScrollEvent {
                position: origin,
                delta,
                ..Default::default()
            })
        };
        let pixels = |y| ScrollDelta::Pixels(point(px(0.), px(y)));
        let offset =
            |ui: &VisualTestContext| terminal.read_with(ui, |t, _| t.grid.grid().display_offset());
        for _ in 0..9 {
            scroll(ui, pixels(2.));
        }
        assert_eq!(offset(ui), 0);
        scroll(ui, pixels(2.));
        assert_eq!(offset(ui), 1);
        scroll(ui, ScrollDelta::Lines(point(0., 3.)));
        assert_eq!(offset(ui), 4);
        for _ in 0..10 {
            scroll(ui, pixels(-2.));
        }
        assert_eq!(offset(ui), 3);
        scroll(ui, pixels(8.));
        scroll(ui, pixels(-8.));
        assert_eq!(offset(ui), 3);
        scroll(ui, pixels(14.));
        terminal.update(ui, |t, cx| {
            t.start(cx);
            assert_eq!(t.scroll_pixels, 0.);
            t.reader.take();
        });
    }

    #[test]
    #[ignore = "child probe invoked by embedded_terminal_has_no_visible_console"]
    fn console_probe() {
        #[cfg(windows)]
        unsafe {
            use windows_sys::Win32::{
                System::Console::{ATTACH_PARENT_PROCESS, AttachConsole, GetConsoleWindow},
                UI::WindowsAndMessaging::IsWindowVisible,
            };
            if GetConsoleWindow().is_null() {
                assert_ne!(AttachConsole(ATTACH_PARENT_PROCESS), 0);
            }
            assert_eq!(IsWindowVisible(GetConsoleWindow()), 0);
        }
        #[cfg(unix)]
        assert!(std::io::IsTerminal::is_terminal(&std::io::stdout()));
        std::fs::write(std::env::var_os("DROIDPILOT_PTY_PROBE").unwrap(), b"ok").unwrap();
    }

    #[test]
    #[ignore = "starts the real host shell inside the application's pseudoterminal"]
    fn embedded_terminal_has_no_visible_console() {
        let (tx, rx) = async_channel::bounded(64);
        let dims = GridSize {
            rows: 24,
            cols: 110,
        };
        let session = Session::open(None, dims, tx).unwrap();
        let replies = Replies::default();
        let mut grid = Term::new(Config::default(), &dims, replies.clone());
        let mut parser: Processor = Processor::new();
        let exe = std::env::current_exe().unwrap().display().to_string();
        let temp = tempfile::tempdir().unwrap();
        let marker = temp.path().join("result");
        let path = marker.display().to_string();
        let program = if cfg!(windows) && session.shell.eq_ignore_ascii_case("cmd") {
            format!("set \"DROIDPILOT_PTY_PROBE={path}\" && \"{exe}\"")
        } else if cfg!(windows) {
            format!(
                "$env:DROIDPILOT_PTY_PROBE='{}'; & '{}'",
                path.replace('\'', "''"),
                exe.replace('\'', "''")
            )
        } else {
            format!(
                "DROIDPILOT_PTY_PROBE='{}' '{}'",
                path.replace('\'', "'\\''"),
                exe.replace('\'', "'\\''")
            )
        };
        let command =
            format!("{program} --exact terminal::tests::console_probe --ignored --nocapture\r");
        let mut command = Some(command.into_bytes());
        let started = Instant::now();
        let mut output = Vec::new();
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            if std::fs::read(&marker).is_ok_and(|data| data == b"ok") {
                break;
            }
            if started.elapsed() >= Duration::from_secs(2)
                && let Some(bytes) = command.take()
            {
                session.input.send(bytes).unwrap();
            }
            match rx.try_recv() {
                Ok(Output::Data(bytes)) => {
                    parser.advance(&mut grid, &bytes);
                    for reply in replies.0.take() {
                        session.input.send(reply.into_bytes()).unwrap();
                    }
                    output.extend(bytes);
                }
                Ok(Output::End(message)) => panic!("{message}"),
                Err(async_channel::TryRecvError::Empty) if Instant::now() < deadline => {
                    thread::sleep(Duration::from_millis(25))
                }
                _ => panic!("PTY probe failed: {}", String::from_utf8_lossy(&output)),
            }
        }
    }
}
