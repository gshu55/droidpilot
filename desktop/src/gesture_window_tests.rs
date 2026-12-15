use super::*;
use crate::mirror::AutomationControls;
use crate::style::RAIL_WIDTH;
use crate::titlebar::MIRROR_HEIGHT;
use gpui_base::input::InputState;

const PROBE: &str = "com.droidpilot.gestureprobe";

fn events(serial: &str) -> gpui::Result<Vec<[i64; 4]>> {
    let text = device_output(serial, &["shell", "run-as", PROBE, "cat", "files/events"])?;
    text.lines()
        .map(|line| {
            let row = line
                .split_whitespace()
                .map(str::parse)
                .collect::<Result<Vec<_>, _>>()?;
            Ok(row
                .try_into()
                .map_err(|_| io::Error::other("invalid Android touch trace"))?)
        })
        .collect()
}

fn screen_point(
    handle: WindowHandle<Mirror>,
    x: f32,
    y: f32,
    cx: &AsyncApp,
) -> gpui::Result<Point<Pixels>> {
    handle.read_with(cx, |v, _| {
        let frame = v.drawn.borrow();
        let area = frame.as_ref().unwrap().bounds;
        point(
            area.left() + area.size.width * x,
            area.top() + area.size.height * y,
        )
    })
}

fn finger(
    handle: WindowHandle<Mirror>,
    action: &str,
    x: f32,
    y: f32,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    let position = screen_point(handle, x, y, cx)?;
    cx.update_window(handle.into(), |_, w, cx| {
        let event = match action {
            "down" => PlatformInput::MouseDown(MouseDownEvent {
                button: MouseButton::Left,
                position,
                click_count: 1,
                first_mouse: false,
                modifiers: Default::default(),
            }),
            "up" => PlatformInput::MouseUp(MouseUpEvent {
                button: MouseButton::Left,
                position,
                click_count: 1,
                modifiers: Default::default(),
            }),
            _ => PlatformInput::MouseMove(gpui::MouseMoveEvent {
                position,
                pressed_button: Some(MouseButton::Left),
                modifiers: Default::default(),
            }),
        };
        w.dispatch_event(event, cx);
    })
}

fn run_button(handle: WindowHandle<Mirror>, cx: &mut AsyncApp) -> gpui::Result<()> {
    let position = handle.update(cx, |_, w, _| {
        point(px(32.), w.viewport_size().height - px(18.))
    })?;
    click_at(handle, position, cx)
}

fn click_step(handle: WindowHandle<Mirror>, index: usize, cx: &mut AsyncApp) -> gpui::Result<()> {
    cx.update_window(handle.into(), |_, w, cx| w.draw(cx).clear(cx))?;
    let position = handle.read_with(cx, |v, _| {
        let list = v.automation.steps_scroll.0.borrow();
        let bounds = list.base_handle.bounds();
        let height =
            list.last_item_size.unwrap().contents.height / v.automation.script.steps.len() as f32;
        point(
            bounds.center().x,
            bounds.top() + list.base_handle.offset().y + height * (index as f32 + 0.5),
        )
    })?;
    click_at(handle, position, cx)
}

fn edit_field(
    handle: WindowHandle<Mirror>,
    field: fn(&AutomationControls) -> &gpui::Entity<InputState>,
    text: &str,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    cx.update_window(handle.into(), |_, w, cx| w.draw(cx).clear(cx))?;
    let position = handle.read_with(cx, |v, cx| {
        field(&v.automation).read(cx).input_bounds().center()
    })?;
    click_at(handle, position, cx)?;
    cx.update_window(handle.into(), |_, w, cx| {
        w.dispatch_keystroke(Keystroke::parse("ctrl-a").unwrap(), cx);
        type_text(text, w, cx);
    })
}

async fn save_plan(
    handle: WindowHandle<Mirror>,
    name: &str,
    cx: &mut AsyncApp,
) -> gpui::Result<crate::automation::Script> {
    let save = handle.update(cx, |_, w, _| {
        point(px(90.), w.viewport_size().height - px(18.))
    })?;
    click_at(handle, save, cx)?;
    let path = cx.update(|cx| {
        cx.global::<Desktop>()
            .preferences_file
            .with_file_name("operations")
            .join(format!("{name}.json"))
    });
    let deadline = Instant::now() + Duration::from_secs(4);
    while !path.is_file() {
        ensure(
            Instant::now() < deadline,
            "Save did not write the script to the library",
        )?;
        tick(cx).await;
    }
    tick(cx).await;
    crate::automation::Script::load(&path)
}

fn open_first_plan(handle: WindowHandle<Mirror>, cx: &mut AsyncApp) -> gpui::Result<()> {
    let library = handle.update(cx, |_, w, _| {
        point(
            w.viewport_size().width - px(RAIL_WIDTH + 39.),
            px(MIRROR_HEIGHT + 69.),
        )
    })?;
    click_at(handle, library, cx)?;
    click_at(handle, point(px(53.), px(MIRROR_HEIGHT + 106.)), cx)
}

async fn open_editor(handle: WindowHandle<Mirror>, cx: &mut AsyncApp) -> gpui::Result<()> {
    handle.update(cx, |_, w, _| w.activate_window())?;
    tick(cx).await;
    cx.update_window(handle.into(), |_, w, cx| w.draw(cx).clear(cx))?;
    let bounds = handle
        .read_with(cx, |v, _| v.rail_scroll.bounds_for_item(13))?
        .ok_or_else(|| io::Error::other("missing automation toolbar button"))?;
    ensure(
        bounds.size.width == bounds.size.height,
        "toolbar buttons must be square",
    )?;
    let offset = handle.read_with(cx, |v, _| v.rail_scroll.offset())?;
    click_at(handle, bounds.center() + offset, cx)?;
    tick(cx).await;
    ensure(
        handle.read_with(cx, |v, _| v.automation.panel)?,
        &format!("toolbar did not open editor at {bounds:?}, offset {offset:?}"),
    )
}

async fn wait_for_run(handle: WindowHandle<Mirror>, cx: &mut AsyncApp) -> gpui::Result<()> {
    let start = Instant::now();
    while handle.read_with(cx, |v, _| v.automation.player.is_some())? {
        ensure(
            start.elapsed() < Duration::from_secs(15),
            "gesture playback timed out",
        )?;
        tick(cx).await;
    }
    tick(cx).await;
    Ok(())
}

async fn await_second_press(serial: &str, from: usize, cx: &AsyncApp) -> gpui::Result<()> {
    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        let active = events(serial)?;
        if active[from..].iter().filter(|p| p[0] == 0).count() == 2
            && active.last().is_some_and(|p| p[0] == 0)
        {
            return Ok(());
        }
        ensure(
            Instant::now() < deadline,
            "did not observe the held finger on Android",
        )?;
        cx.background_executor()
            .timer(Duration::from_millis(18))
            .await;
    }
}

pub(super) async fn gesture_windows(
    devices: &[AdbDevice; 2],
    a: WindowHandle<Mirror>,
    b: WindowHandle<Mirror>,
    apk: PathBuf,
    cx: &mut AsyncApp,
) -> gpui::Result<()> {
    for (device, window) in devices.iter().zip([a, b]) {
        let s = &device.serial;
        device_output(s, &["shell", "wm", "user-rotation", "lock", "0"])?;
        if device_output(s, &["shell", "pm", "list", "packages", PROBE])?
            .lines()
            .any(|p| p == format!("package:{PROBE}"))
        {
            device_output(s, &["uninstall", PROBE])?;
        }
        device_output(s, &["install", "-r", apk.to_str().unwrap()])?;
        device_output(s, &["shell", "pm", "clear", PROBE])?;
        device_output(
            s,
            &[
                "shell",
                "am",
                "start",
                "-W",
                "-n",
                "com.droidpilot.gestureprobe/.Probe",
            ],
        )?;
        let limit = Instant::now() + Duration::from_secs(8);
        while window.read_with(cx, |v, _| {
            v.picture.as_deref().is_none_or(|image| {
                let size = super::super::dimensions(image);
                size.0 >= size.1
            })
        })? {
            ensure(
                Instant::now() < limit,
                "gesture fixture did not switch to portrait",
            )?;
            tick(cx).await;
        }
        window.update(cx, |_, w, _| w.resize(gpui::size(px(438.), px(640.))))?;
    }
    tick(cx).await;
    let (first, second) = (&devices[0].serial, &devices[1].serial);
    open_editor(a, cx).await?;
    save_preview(a, "gesture-editor.png", cx)?;
    click_at(a, point(px(39.), px(MIRROR_HEIGHT + 103.)), cx)?;
    ensure(
        a.read_with(cx, |v, _| v.automation.recorder.is_some())?,
        "Record button did not begin recording",
    )?;
    tick(cx).await;
    let record_pause = a.update(cx, |_, w, _| {
        point(
            w.viewport_size().width - px(RAIL_WIDTH + 108.),
            px(MIRROR_HEIGHT + 17.),
        )
    })?;
    click_at(a, record_pause, cx)?;
    ensure(
        a.read_with(cx, |v, _| {
            v.automation
                .recorder
                .as_ref()
                .is_some_and(|r| r.is_paused())
        })?,
        "Pause recording did not suspend capture",
    )?;
    click_at(a, screen_point(a, 0.40, 0.50, cx)?, cx)?;
    tick(cx).await;
    let paused_events = events(first)?.len();
    ensure(
        paused_events >= 2 && a.read_with(cx, |v, _| v.automation.script.steps.is_empty())?,
        "Manual tap during recording pause was not isolated",
    )?;
    click_at(a, record_pause, cx)?;
    click_at(a, screen_point(a, 0.25, 0.4, cx)?, cx)?;
    tick(cx).await;
    finger(a, "down", 0.72, 0.32, cx)?;
    cx.background_executor()
        .timer(Duration::from_millis(550))
        .await;
    finger(a, "move", 0.722, 0.321, cx)?;
    tick(cx).await;
    finger(a, "up", 0.722, 0.321, cx)?;
    tick(cx).await;
    finger(a, "down", 0.22, 0.66, cx)?;
    for (x, y) in [(0.64, 0.60), (0.64, 0.37), (0.42, 0.37)] {
        tick(cx).await;
        finger(a, "move", x, y, cx)?;
    }
    tick(cx).await;
    finger(a, "up", 0.42, 0.37, cx)?;
    let end = a.update(cx, |_, w, _| {
        point(
            w.viewport_size().width - px(RAIL_WIDTH + 32.),
            px(MIRROR_HEIGHT + 17.),
        )
    })?;
    click_at(a, end, cx)?;
    ensure(
        a.read_with(cx, |v, _| {
            let steps = &v.automation.script.steps;
            v.automation.panel
                && steps.len() == 3
                && steps
                    .iter()
                    .zip(["点击", "长按", "上滑"])
                    .all(|(s, kind)| s.label().starts_with(kind))
        })?,
        "expected tap, hold and bent swipe",
    )?;
    save_preview(a, "gesture-steps.png", cx)?;
    let original = events(first)?[paused_events..].to_vec();
    ensure(
        original.iter().filter(|p| p[0] == 0).count() == 3,
        "Android did not receive all three manual gestures",
    )?;
    ensure(
        events(second)?.is_empty(),
        "recording on A sent touches to B",
    )?;
    click_step(a, 0, cx)?;
    edit_field(a, |ui| &ui.wait, "0", cx)?;
    click_step(a, 1, cx)?;
    let recorded_hold = a.read_with(cx, |v, _| v.automation.script.steps[1].clone())?;
    edit_field(a, |ui| &ui.wait, "240", cx)?;
    edit_field(a, |ui| &ui.duration, "-", cx)?;
    click_step(a, 2, cx)?;
    ensure(
        a.read_with(cx, |v, cx| {
            v.automation.script.steps[1] == recorded_hold
                && v.toasts.message(cx).is_some_and(|m| m.contains("手势时长"))
        })?,
        "An invalid duration must keep the current editor and leave both timings intact",
    )?;
    edit_field(a, |ui| &ui.duration, "1100", cx)?;
    key(a, "enter", cx)?;
    click_step(a, 2, cx)?;
    edit_field(a, |ui| &ui.wait, "730", cx)?;
    edit_field(a, |ui| &ui.duration, "480", cx)?;
    let edited = save_plan(a, "我的操作", cx).await?;
    ensure(
        edited.steps.iter().map(|s| s.wait_ms).eq([0, 240, 730])
            && edited.steps[1].duration_ms() == Some(1100)
            && edited.steps[2].duration_ms() == Some(480),
        &format!(
            "Unexpected saved step timings: {:?}",
            edited
                .steps
                .iter()
                .map(|s| (s.wait_ms, s.duration_ms()))
                .collect::<Vec<_>>()
        ),
    )?;
    save_preview(a, "gesture-timing.png", cx)?;
    edit_field(a, |ui| &ui.wait, "50", cx)?;
    key(a, "enter", cx)?;
    ensure(
        a.read_with(cx, |v, _| v.automation.script.steps[2].wait_ms == 50)?,
        "Enter did not apply the unsaved step edit",
    )?;
    open_first_plan(a, cx)?;
    ensure(
        a.update(cx, |_, w, _| w.has_active_prompt())?,
        "Reopening from disk should confirm the unsaved 50 ms edit",
    )?;
    key(a, "tab", cx)?;
    key(a, "enter", cx)?;
    tick(cx).await;
    ensure(
        a.read_with(cx, |v, _| v.automation.script == edited)?,
        "Timings lost on reopen",
    )?;
    a.update(cx, |_, w, _| w.resize(gpui::size(px(355.), px(490.))))?;
    tick(cx).await;
    run_button(a, cx)?;
    ensure(
        a.read_with(cx, |v, _| v.automation.player.is_some())?,
        "Run button did not start playback",
    )?;
    wait_for_run(a, cx).await?;
    let trace = events(first)?;
    let replay = &trace[paused_events + original.len()..];
    for action in [0, 1] {
        let points = |trace: &[[i64; 4]]| {
            trace
                .iter()
                .filter(|p| p[0] == action)
                .map(|e| (e[1], e[2]))
                .collect::<Vec<_>>()
        };
        ensure(
            points(replay) == points(&original),
            "replay DOWN/UP positions differ after window resize",
        )?;
    }
    for point in original.iter().filter(|p| p[0] == 2) {
        ensure(
            replay
                .iter()
                .any(|p| p[0] == 2 && (p[1] - point[1]).abs() <= 3 && (p[2] - point[2]).abs() <= 3),
            "replay lost a bend in the swipe",
        )?;
    }
    let times: Vec<_> = replay
        .iter()
        .filter(|p| p[0] == 0 || p[0] == 1)
        .map(|p| p[3])
        .collect();
    ensure(
        times.len() == 6,
        "Android did not receive all three replayed gestures",
    )?;
    let measured = [
        times[2] - times[1],
        times[3] - times[2],
        times[4] - times[3],
        times[5] - times[4],
    ];
    println!(
        "Android observed [hold gap, hold duration, swipe gap, swipe duration] in ms: {measured:?}"
    );
    ensure(
        measured
            .iter()
            .zip([240, 1100, 730, 480])
            .all(|(actual, target)| (actual - target).abs() <= 120),
        "Android timings differ from the saved step settings by more than 120 ms",
    )?;
    ensure(
        a.read_with(cx, |v, _| v.automation.script.steps.len())? == 3,
        "playback re-recorded its own input",
    )?;

    open_editor(b, cx).await?;
    click_at(b, point(px(135.), px(MIRROR_HEIGHT + 103.)), cx)?; // Pick a point in B's editor.
    ensure(
        b.read_with(cx, |v, _| v.automation.picking)?,
        "point picker did not open",
    )?;
    tick(cx).await;
    click_at(b, screen_point(b, 0.34, 0.45, cx)?, cx)?;
    ensure(
        b.read_with(cx, |v, _| {
            v.automation.panel && v.automation.script.steps.len() == 1
        })?,
        "point was not added",
    )?;
    ensure(
        events(second)?.is_empty(),
        "picking the target clicked Android",
    )?;
    run_button(b, cx)?;
    wait_for_run(b, cx).await?;
    let on_b = events(second)?;
    ensure(
        on_b.iter().filter(|p| p[0] == 0).count() == 1 && on_b.last().is_some_and(|p| p[0] == 1),
        "fixed point did not click B exactly once",
    )?;
    ensure(events(first)? == trace, "fixed point targeted A")?;

    run_button(a, cx)?;
    await_second_press(first, trace.len(), cx).await?;
    cx.update_window(a.into(), |_, w, cx| {
        w.dispatch_keystroke(Keystroke::parse("f8").unwrap(), cx);
    })?;
    tick(cx).await;
    let stopped = events(first)?;
    ensure(
        stopped.last().is_some_and(|p| p[0] == 1)
            && !a.read_with(cx, |v, _| v.automation.player.is_some())?,
        "F8 did not release Android touch",
    )?;
    cx.background_executor()
        .timer(Duration::from_millis(900))
        .await;
    ensure(
        events(first)? == stopped && events(second)? == on_b,
        "additional input after stop",
    )?;
    run_button(a, cx)?;
    await_second_press(first, stopped.len(), cx).await?;
    a.update(cx, |v, w, cx| v.connect(w, cx))?;
    ready(a, cx).await?;
    let reconnected = events(first)?;
    ensure(
        reconnected.last().is_some_and(|e| matches!(e[0], 1 | 3))
            && reconnected[stopped.len()..]
                .iter()
                .filter(|e| e[0] == 0)
                .count()
                == 2,
        "reconnecting left a held touch or replayed a later step",
    )?;
    ensure(
        a.read_with(cx, |v, _| {
            v.automation.panel && v.automation.player.is_none()
        })?,
        "reconnect resumed an old player",
    )?;
    // Save a three-round plan from B and open the same file through A's library.
    b.update(cx, |_, w, _| w.activate_window())?;
    tick(cx).await;
    edit_field(b, |ui| &ui.name, "B", cx)?;
    edit_field(b, |ui| &ui.rounds, "3", cx)?;
    let saved = save_plan(b, "B", cx).await?;
    ensure(
        saved.playback.rounds == 3 && saved.steps.len() == 1,
        "saved script did not retain the edited repeat count",
    )?;
    edit_field(a, |ui| &ui.name, "draft", cx)?;
    open_first_plan(a, cx)?;
    ensure(
        a.update(cx, |_, w, _| w.has_active_prompt())?,
        "Opening a different plan must confirm unsaved edits",
    )?;
    key(a, "escape", cx)?;
    ensure(
        a.read_with(cx, |v, _| v.automation.script.steps.len() == 3)?,
        "Cancel discarded the current plan",
    )?;
    open_first_plan(a, cx)?;
    key(a, "tab", cx)?;
    key(a, "enter", cx)?;
    tick(cx).await;
    ensure(
        a.read_with(cx, |v, _| v.automation.script == saved)?,
        "opening the saved plan on A did not restore B's point and repeat count",
    )?;
    run_button(a, cx)?;
    run_button(b, cx)?;
    tick(cx).await;
    for (name, handle) in [("A", a), ("B", b)] {
        if !handle.read_with(cx, |v, _| v.automation.player.is_some())? {
            save_preview(handle, "gesture-unexpected-stop.png", cx)?;
            let state = handle.read_with(cx, |v, cx| {
                (
                    v.automation.panel,
                    v.picture.is_some(),
                    v.automation.script.playback,
                    v.toasts.message(cx),
                )
            })?;
            return Err(io::Error::other(format!(
                "{name}'s player did not stay active: {state:?}"
            ))
            .into());
        }
    }
    let pause = b.update(cx, |_, w, _| {
        point(
            w.viewport_size().width - px(RAIL_WIDTH + 69.),
            px(MIRROR_HEIGHT + 17.),
        )
    })?;
    click_at(b, pause, cx)?;
    ensure(
        b.read_with(cx, |v, _| {
            v.automation.player.as_ref().is_some_and(|p| p.is_paused())
        })?,
        "Pause did not suspend the repeat interval",
    )?;
    let manager = cx.update(|cx| cx.global::<Desktop>().manager.unwrap());
    manager.update(cx, |view, _, cx| view.stop_automation(a, cx))?;
    ensure(
        !a.read_with(cx, |v, _| v.automation.player.is_some())?,
        "manager stop did not cancel A",
    )?;
    let frozen_a = events(first)?;
    let frozen_b = events(second)?;
    cx.background_executor()
        .timer(Duration::from_millis(650))
        .await;
    ensure(
        events(second)? == frozen_b,
        "B continued clicking while paused",
    )?;
    click_at(b, pause, cx)?;
    wait_for_run(b, cx).await?;
    ensure(events(first)? == frozen_a, "resuming B restarted A")?;
    let completed_b = events(second)?;
    ensure(
        completed_b[on_b.len()..]
            .iter()
            .filter(|p| p[0] == 0)
            .count()
            == 3,
        "B did not finish exactly three rounds",
    )?;
    run_button(b, cx)?;
    tick(cx).await;
    b.update(cx, |_, w, _| w.remove_window())?;
    cx.background_executor()
        .timer(Duration::from_millis(1250))
        .await;
    let closed = events(second)?;
    ensure(
        closed[completed_b.len()..]
            .iter()
            .filter(|p| p[0] == 0)
            .count()
            == 1
            && closed.last().is_some_and(|p| p[0] == 1),
        "closing the mirror did not stop its repeat timer",
    )?;
    println!(
        "Android received matching tap, hold and bent swipe after resize. F8 and reconnect released the held finger. Saved B's point and repeat count, loaded on A, stopped A from the manager and paused/resumed B through exactly three rounds. Closing B cancelled further rounds."
    );
    Ok(())
}
