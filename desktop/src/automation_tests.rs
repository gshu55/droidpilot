use super::*;

const PORTRAIT: FrameSize = (540, 960);
fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

#[test]
fn fractions_restore_pixel_centers_and_screen_edges() {
    for w in [1, 2, 540, 1080, 65535] {
        for x in 0..i32::from(w) {
            let p = Position::from_pixels((x, x), (w, w));
            assert_eq!(p.pixels((w, w)), (x, x));
        }
    }
    assert_eq!(
        Position::from_pixels((539, 959), PORTRAIT).pixels((1080, 1920)),
        (1079, 1919)
    );
    assert_eq!(
        Position::from_pixels((270, 480), PORTRAIT).pixels((1080, 1920)),
        (541, 961)
    );
}

#[test]
fn recorder_preserves_holds_turns_releases_and_idle_time() {
    let start = Instant::now();
    let mut r = Recorder::new(start);
    let at = |n| start + ms(n);
    assert!(r.touch("move", (4, 7), PORTRAIT, at(3)).is_none());
    r.touch("down", (10, 20), PORTRAIT, at(50));
    r.touch("move", (10, 20), PORTRAIT, at(350));
    let hold = r.touch("up", (10, 20), PORTRAIT, at(800)).unwrap();
    assert_eq!(hold.wait_ms, 50);
    assert!(hold.label().starts_with("长按"));
    let Action::Gesture { path, .. } = hold.action else {
        panic!()
    };
    assert_eq!(path.iter().map(|s| s.at_ms).collect::<Vec<_>>(), [0, 750]);
    r.touch("down", (10, 20), PORTRAIT, at(900));
    r.touch("move", (110, 20), PORTRAIT, at(940));
    r.touch("move", (110, 120), PORTRAIT, at(980));
    let swipe = r.touch("up", (10, 20), PORTRAIT, at(1000)).unwrap();
    assert!(swipe.label().starts_with("滑动"));
    assert_eq!(swipe.wait_ms, 100);
    let Action::Gesture { path, .. } = swipe.action else {
        panic!()
    };
    assert_eq!(
        path.iter()
            .map(|s| (s.at_ms, s.position.pixels(PORTRAIT)))
            .collect::<Vec<_>>(),
        [
            (0, (10, 20)),
            (40, (110, 20)),
            (80, (110, 120)),
            (100, (10, 20))
        ]
    );
    assert!(r.touch("up", (10, 20), PORTRAIT, at(1020)).is_none());
    assert_eq!(r.key(4, PORTRAIT, at(1120)).unwrap().wait_ms, 120);
}

#[test]
fn labels_distinguish_stationary_jitter_direction_and_returning_swipes() {
    let start = Instant::now();
    let origin = (220, 360);
    for (end, label) in [
        ((224, 363), "长按"),
        ((222, 110), "上滑"),
        ((216, 600), "下滑"),
        ((100, 362), "左滑"),
        ((380, 356), "右滑"),
        ((310, 450), "滑动"),
    ] {
        let mut rec = Recorder::new(start);
        rec.touch("down", origin, PORTRAIT, start);
        let mut step = rec.touch("up", end, PORTRAIT, start + ms(600)).unwrap();
        assert!(step.label().starts_with(label), "{}", step.label());
        step.set_duration_ms(100);
        assert!(
            step.label()
                .starts_with(if label == "长按" { "点击" } else { label })
        );
    }
    let mut rec = Recorder::new(start);
    rec.touch("down", origin, PORTRAIT, start);
    rec.touch("move", (220, 180), PORTRAIT, start + ms(300));
    let returned = rec.touch("up", origin, PORTRAIT, start + ms(700)).unwrap();
    assert!(returned.label().starts_with("滑动"));
}

#[test]
fn recording_pause_excludes_manual_input_and_only_the_paused_time() {
    let start = Instant::now();
    let at = |n| start + ms(n);
    let mut rec = Recorder::new(start);
    rec.toggle_pause(at(20));
    rec.touch("down", (1, 2), PORTRAIT, at(30));
    assert!(rec.touch("up", (1, 2), PORTRAIT, at(50)).is_none());
    assert!(rec.key(4, PORTRAIT, at(100)).is_none());
    rec.toggle_pause(at(1020));
    assert_eq!(rec.key(3, PORTRAIT, at(1040)).unwrap().wait_ms, 40);
    rec.toggle_pause(at(1100));
    rec.toggle_pause(at(9100));
    rec.touch("down", (4, 6), PORTRAIT, at(9120));
    let tap = rec.touch("up", (4, 6), PORTRAIT, at(9170)).unwrap();
    assert_eq!((tap.wait_ms, tap.duration_ms()), (80, Some(50)));
}

#[test]
fn independently_edited_intervals_and_gesture_times_survive_reopening_and_playback() {
    let start = Instant::now();
    let at = |n| start + ms(n);
    let mut rec = Recorder::new(start);
    let mut tap = Step::tap((15, 40), PORTRAIT);
    rec.touch("down", (50, 500), PORTRAIT, at(100));
    rec.touch("move", (54, 499), PORTRAIT, at(450));
    let mut hold = rec.touch("up", (54, 499), PORTRAIT, at(800)).unwrap();
    rec.touch("down", (60, 700), PORTRAIT, at(900));
    rec.touch("move", (90, 500), PORTRAIT, at(930));
    let mut swipe = rec.touch("up", (65, 300), PORTRAIT, at(1020)).unwrap();
    tap.wait_ms = 0;
    hold.wait_ms = 240;
    hold.set_duration_ms(1100);
    swipe.wait_ms = 730;
    swipe.set_duration_ms(1);
    swipe.set_duration_ms(0);
    swipe.set_duration_ms(480);
    assert!(swipe.label().starts_with("上滑"));
    let script = Script {
        steps: vec![tap, hold, swipe],
        ..Script::default()
    };
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("timing.json");
    script.save(&file, false).unwrap();
    let loaded = Script::load(&file).unwrap();
    assert_eq!(loaded, script);
    let mut player = Player::new(loaded.steps, loaded.playback, start).unwrap();
    let mut now = start;
    let mut events = Vec::new();
    loop {
        match player.next(PORTRAIT, now) {
            Next::Wait(delay) => now += delay,
            Next::Input(Input::Touch(kind, pos)) => events.push((
                now.duration_since(start).as_millis(),
                kind,
                pos.pixels(PORTRAIT),
            )),
            Next::Done => break,
            other => panic!("unexpected event {other:?}"),
        }
    }
    assert_eq!(
        events,
        [
            (0, "down", (15, 40)),
            (50, "up", (15, 40)),
            (290, "down", (50, 500)),
            (840, "move", (54, 499)),
            (1390, "up", (54, 499)),
            (2120, "down", (60, 700)),
            (2240, "move", (90, 500)),
            (2600, "up", (65, 300)),
        ]
    );
}

#[test]
fn legacy_same_millisecond_paths_can_be_stretched_and_restored() {
    let legacy = r#"{"version":1,"name":"旧方案","steps":[{"wait_ms":0,"frame":[2,2],"action":{"type":"gesture","path":[{"at_ms":0,"position":{"x":0,"y":0}},{"at_ms":0,"position":{"x":0,"y":15}},{"at_ms":0,"position":{"x":0,"y":30}}]}}]}"#;
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("legacy.json");
    fs::write(&file, legacy).unwrap();
    let mut script = Script::load(&file).unwrap();
    assert_eq!(fs::read_to_string(&file).unwrap(), legacy);
    assert_eq!(script.version, SCRIPT_VERSION);
    let step = &mut script.steps[0];
    step.set_duration_ms(u32::MAX);
    let Action::Gesture { path, duration_ms } = &step.action else {
        panic!()
    };
    for (i, expected) in [0, u32::MAX / 2, u32::MAX].into_iter().enumerate() {
        assert_eq!(sample_time(path, i, *duration_ms), expected);
    }
    step.set_duration_ms(0);
    assert!(
        !serde_json::to_string(&script)
            .unwrap()
            .contains("duration_ms")
    );
}

#[test]
fn order_timing_speed_and_repetitions_follow_the_recorded_path() {
    let t = Instant::now();
    let pos = Position::from_pixels((50, 50), PORTRAIT);
    let mid = Position::from_pixels((0, 100), PORTRAIT);
    let mut tap = Step::tap((50, 50), PORTRAIT);
    tap.wait_ms = 40;
    let Action::Gesture { path, .. } = &mut tap.action else {
        panic!()
    };
    path.insert(
        1,
        Sample {
            at_ms: 20,
            position: mid,
        },
    );
    let key = Step {
        wait_ms: 16,
        frame: PORTRAIT,
        action: Action::Key { code: 4 },
    };
    let mut p = Player::new(
        vec![tap, key],
        RunOptions {
            rounds: 2,
            gap_ms: 100,
            speed_percent: 200,
        },
        t,
    )
    .unwrap();
    let mut events = Vec::new();
    let mut now = t;
    loop {
        match p.next(PORTRAIT, now) {
            Next::Wait(delay) => now += delay,
            Next::Input(input) => events.push((now.duration_since(t).as_millis(), input)),
            Next::Done => break,
            Next::Paused => panic!("unexpected pause"),
        }
    }
    assert_eq!(
        events,
        [
            (20, Input::Touch("down", pos)),
            (30, Input::Touch("move", mid)),
            (45, Input::Touch("up", pos)),
            (53, Input::Key(4)),
            (173, Input::Touch("down", pos)),
            (183, Input::Touch("move", mid)),
            (198, Input::Touch("up", pos)),
            (206, Input::Key(4))
        ]
    );
}

#[test]
fn pausing_waits_and_gestures_preserves_remaining_time_and_isolates_players() {
    let t = Instant::now();
    let step = Step::tap((90, 150), PORTRAIT);
    let mut delayed = step.clone();
    delayed.wait_ms = 60000;
    let mut a = Player::new(vec![delayed, step.clone()], RunOptions::default(), t).unwrap();
    let mut b = Player::new(vec![step.clone()], RunOptions::default(), t).unwrap();
    a.pause(t + ms(500));
    assert_eq!(a.next(PORTRAIT, t + ms(99000)), Next::Paused);
    assert!(matches!(
        b.next(PORTRAIT, t),
        Next::Input(Input::Touch("down", _))
    ));
    assert!(matches!(
        b.next(PORTRAIT, t + ms(50)),
        Next::Input(Input::Touch("up", _))
    ));
    assert_eq!(b.next(PORTRAIT, t + ms(50)), Next::Done);
    let resumed = t + ms(100000);
    a.resume(PORTRAIT, resumed).unwrap();
    assert_eq!(a.next(PORTRAIT, resumed), Next::Wait(ms(59500)));
    let down = resumed + ms(59500);
    assert!(matches!(
        a.next(PORTRAIT, down),
        Next::Input(Input::Touch("down", _))
    ));
    a.pause(down + ms(5));
    assert!(!a.is_paused());
    assert!(matches!(
        a.next(PORTRAIT, down + ms(50)),
        Next::Input(Input::Touch("up", _))
    ));
    assert_eq!(a.next(PORTRAIT, down + ms(50)), Next::Paused);
}

#[test]
fn orientation_change_requires_resume_and_interrupted_stroke_starts_again_at_down() {
    let t = Instant::now();
    let step = Step::tap((90, 150), PORTRAIT);
    let mut p = Player::new(vec![step], RunOptions::default(), t).unwrap();
    let landscape = (960, 540);
    assert_eq!(p.next(landscape, t), Next::Paused);
    assert!(p.resume(landscape, t).is_err());
    p.resume(PORTRAIT, t).unwrap();
    assert!(matches!(
        p.next(PORTRAIT, t),
        Next::Input(Input::Touch("down", _))
    ));
    p.resized(t + ms(4));
    assert_eq!(p.next(landscape, t + ms(5)), Next::Paused);
    p.resume((1080, 1920), t + ms(9)).unwrap();
    assert!(matches!(
        p.next((1080, 1920), t + ms(9)),
        Next::Input(Input::Touch("down", _))
    ));
    assert!(matches!(
        p.next((1080, 1920), t + ms(59)),
        Next::Input(Input::Touch("up", _))
    ));
}

#[test]
fn json_roundtrip_keeps_geometry_timing_and_options_and_rejects_broken_paths() {
    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join("打开收藏.json");
    let mut s = Script {
        name: "打开收藏".into(),
        steps: vec![Step::tap((4, 19), PORTRAIT)],
        ..Script::default()
    };
    s.playback.rounds = 3;
    s.save(&file, false).unwrap();
    assert!(s.save(&file, false).is_err());
    assert_eq!(Script::load(&file).unwrap(), s);
    s.steps[0].wait_ms = 750;
    s.save(&file, true).unwrap();
    let saved = fs::read(&file).unwrap();
    let mut invalid = s.clone();
    invalid.version = 99;
    assert!(invalid.save(&file, true).is_err());
    assert_eq!(fs::read(&file).unwrap(), saved);
    let mut json: serde_json::Value = serde_json::from_slice(&saved).unwrap();
    json["steps"][0]["action"]["path"] = serde_json::json!([]);
    fs::write(&file, json.to_string()).unwrap();
    assert!(Script::load(&file).is_err());
}
