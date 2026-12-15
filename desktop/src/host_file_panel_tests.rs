use super::{DeviceTools, Location, Tab};
use crate::transfers::Preferences;
use gpui::{Modifiers, TestAppContext, VisualTestContext};
use std::{fs, time::Duration};

#[gpui::test]
fn clear_history_keeps_live_jobs_and_new_completions(cx: &mut TestAppContext) {
    use crate::transfers::{Job, Record, State, Transfers};
    let temp = tempfile::tempdir().unwrap();
    cx.update(|app| crate::initialize_at(app, Default::default(), temp.path().join("prefs.json")));
    let (panel, ui) = cx.add_window_view(|w, cx| DeviceTools::new("A", Tab::Activity, w, cx));
    let queue = panel.read_with(ui, |v, _| v.queue.clone());
    let other = ui.update(|_, app| Transfers::for_device("B", app));
    for q in [&queue, &other] {
        q.update(ui, |q, cx| {
            let job = || Job::Install {
                serial: "A".into(),
                source: temp.path().join("app.apk"),
            };
            for (i, state) in [
                State::Finished(Ok("ok".into())),
                State::Skipped,
                State::Finished(Err("failed".into())),
                State::Running,
                State::ChooseApk(job()),
                State::Queued(job()),
            ]
            .into_iter()
            .enumerate()
            {
                q.records.push_back(Record {
                    id: i as u64,
                    name: format!("{i}.apk"),
                    target: "A".into(),
                    state,
                });
            }
            cx.notify();
        });
    }
    let prompt = |ui: &mut VisualTestContext, id| {
        ui.update(|w, app| panel.update(app, |v, cx| v.confirm_history_removal(id, w, cx)));
        ui.run_until_parked();
    };
    prompt(ui, Some(0));
    ui.simulate_keystrokes("escape");
    assert_eq!(queue.read_with(ui, |q, _| q.records.len()), 6);
    prompt(ui, Some(0));
    ui.simulate_keystrokes("tab enter");
    assert_eq!(queue.read_with(ui, |q, _| q.records.front().unwrap().id), 1);
    prompt(ui, None);
    queue.update(ui, |q, _| {
        q.records.iter_mut().find(|r| r.id == 3).unwrap().state = State::Finished(Ok("late".into()))
    });
    ui.simulate_keystrokes("tab enter");
    assert_eq!(
        queue.read_with(ui, |q, _| q
            .records
            .iter()
            .map(|r| r.id)
            .collect::<Vec<_>>()),
        [3, 4, 5]
    );
    assert_eq!(other.read_with(ui, |q, _| q.records.len()), 6);
}

#[gpui::test]
fn host_file_panel_coalesces_batch_changes_for_open_destinations(cx: &mut TestAppContext) {
    use crate::transfers::{self, Job, State};
    let temp = tempfile::tempdir().unwrap();
    let [source, target, elsewhere] =
        ["source", "target", "elsewhere"].map(|name| temp.path().join(name));
    for path in [&source, &target, &elsewhere] {
        fs::create_dir(path).unwrap();
    }
    let mut jobs = Vec::new();
    for n in 0..20 {
        let path = source.join(format!("{n}.txt"));
        fs::write(&path, [n]).unwrap();
        jobs.push((
            Job::Copy {
                source: Location::Computer(path),
                directory: Location::Computer(target.clone()),
            },
            false,
        ));
    }
    jobs.push((
        Job::Copy {
            source: Location::Computer(source.join("missing")),
            directory: Location::Computer(elsewhere.clone()),
        },
        false,
    ));
    let config = temp.path().join("prefs.json");
    let mut prefs = Preferences::default();
    prefs.set_directory(&Location::Computer(source.clone()));
    prefs.save(&config).unwrap();
    cx.update(|app| crate::initialize_at(app, Default::default(), config));
    let mut add_panel = |serial| {
        cx.add_window_view(|w, cx| {
            let mut v = DeviceTools::new(serial, Tab::Activity, w, cx);
            v.remote.dir = Some(Location::Computer(target.clone()));
            v.select_tab(Tab::Files, w, cx);
            v
        })
        .0
    };
    let sender = add_panel("A");
    let receiver = add_panel("B");
    let away = add_panel("C");
    cx.run_until_parked();
    let before = sender.read_with(cx, |v, _| (v.local.generation, v.remote.generation));
    cx.update(|app| {
        let queue = transfers::Transfers::for_device("A", app);
        queue.update(app, |q, cx| q.submit(jobs, cx));
        away.update(app, |v, cx| {
            v.navigate(
                super::Side::Device,
                Some(Location::Computer(elsewhere.clone())),
                cx,
            )
        });
    });
    cx.run_until_parked();
    for panel in [&sender, &receiver] {
        panel.read_with(cx, |v, _| {
            assert_eq!(
                (v.local.generation, v.remote.generation),
                (before.0, before.1 + 1)
            );
            assert_eq!(v.remote.items.len(), 20);
        });
    }
    away.read_with(cx, |v, _| {
        assert_eq!(v.remote.generation, before.1 + 1); // only the explicit navigation
        assert!(v.remote.items.is_empty());
    });
    sender.read_with(cx, |v, app| {
        let history = &v.queue.read(app).records;
        assert_eq!(
            history
                .iter()
                .filter(|r| matches!(r.state, State::Finished(Ok(_))))
                .count(),
            20
        );
        assert_eq!(
            history
                .iter()
                .filter(|r| matches!(r.state, State::Finished(Err(_))))
                .count(),
            1
        );
    });
}

// Exercise the normal panel, queue and feedback with two temporary directories.
// The separate live_file_copy_between_device_windows test exercises real ADB endpoints.
#[gpui::test]
fn host_file_panel(cx: &mut TestAppContext) {
    let temp = tempfile::tempdir().unwrap();
    let left = temp.path().join("电脑");
    let right = temp.path().join("目标");
    fs::create_dir(&left).unwrap();
    fs::create_dir(&right).unwrap();
    fs::write(left.join("initial.txt"), b"payload").unwrap();
    let config = temp.path().join("preferences.json");
    let mut prefs = Preferences::default();
    prefs.set_directory(&Location::Computer(left.clone()));
    prefs.save(&config).unwrap();
    cx.update(|app| crate::initialize_at(app, Default::default(), config));
    let (panel, ui) = cx.add_window_view(|w, cx| {
        let mut view = DeviceTools::new("file-panel-test", Tab::Activity, w, cx);
        view.remote.dir = Some(Location::Computer(right.clone()));
        view.select_tab(Tab::Files, w, cx);
        view
    });
    let click = |ui: &mut VisualTestContext, selector: &'static str| {
        ui.update(|w, app| w.draw(app).clear(app));
        let bounds = ui.debug_bounds(selector).expect(selector);
        ui.simulate_click(bounds.center(), Modifiers::default());
        ui.run_until_parked();
    };
    click(ui, "computer-entry-0");
    assert!(panel.read_with(ui, |v, _| v.local.selected.is_some()));
    click(ui, "computer-entry-0");
    assert!(panel.read_with(ui, |v, _| v.local.selected.is_none()));
    click(ui, "computer-entry-0");
    click(ui, "rename-pc");
    ui.simulate_keystrokes(if cfg!(target_os = "macos") {
        "cmd-a"
    } else {
        "ctrl-a"
    });
    ui.simulate_input("带 空格.txt");
    ui.simulate_keystrokes("enter");
    assert_eq!(fs::read(left.join("带 空格.txt")).unwrap(), b"payload");
    click(ui, "from-pc");
    assert_eq!(fs::read(right.join("带 空格.txt")).unwrap(), b"payload");
    click(ui, "remove-pc");
    assert!(ui.update(|w, _| w.has_active_prompt()));
    ui.simulate_keystrokes("escape");
    assert!(left.join("带 空格.txt").is_file());
    click(ui, "remove-pc");
    ui.simulate_keystrokes("tab enter");
    assert!(!left.join("带 空格.txt").exists());
    assert!(panel.read_with(ui, |v, app| v.toasts.message(app).is_some()));
    ui.update(|w, app| w.draw(app).clear(app));
    let notice = ui.debug_bounds("notice-area").unwrap();
    assert!(notice.bottom() <= ui.debug_bounds("to-pc").unwrap().top());
    click(ui, "传输记录");
    ui.update(|w, app| w.draw(app).clear(app));
    assert_eq!(ui.debug_bounds("notice-area"), Some(notice));
    click(ui, "文件管理");
    click(ui, "android-entry-0");
    click(ui, "to-pc");
    assert_eq!(fs::read(left.join("带 空格.txt")).unwrap(), b"payload");
    ui.executor().advance_clock(Duration::from_secs(5));
    ui.run_until_parked();
    assert!(panel.read_with(ui, |v, app| v.toasts.message(app).is_none()));
}
