use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{BufReader, Write},
    path::Path,
    time::{Duration, Instant},
};

pub type FrameSize = (u16, u16);
const SCRIPT_VERSION: u32 = 2;

/// Fractions of the distance between the first and last pixels of each axis.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Position {
    x: u32,
    y: u32,
}

impl Position {
    pub fn from_pixels((x, y): (i32, i32), (w, h): FrameSize) -> Self {
        let axis = |v: i32, size: u16| {
            let end = u64::from(size.saturating_sub(1));
            ((v.clamp(0, end as i32) as u64 * u64::from(u32::MAX) + end / 2) / end.max(1)) as u32
        };
        Self {
            x: axis(x, w),
            y: axis(y, h),
        }
    }

    pub fn pixels(self, (w, h): FrameSize) -> (i32, i32) {
        let axis = |v: u32, size: u16| {
            let scale = u64::from(u32::MAX);
            ((u64::from(v) * u64::from(size.saturating_sub(1)) + scale / 2) / scale) as i32
        };
        (axis(self.x, w), axis(self.y, h))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sample {
    pub at_ms: u32,
    pub position: Position,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Action {
    Gesture {
        path: Vec<Sample>,
        /// Keep the recording's original timing so repeated duration edits are lossless.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        duration_ms: Option<u32>,
    },
    Key {
        code: u32,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Step {
    pub wait_ms: u32,
    pub frame: FrameSize,
    pub action: Action,
}

impl Step {
    pub fn tap(point: (i32, i32), frame: FrameSize) -> Self {
        let position = Position::from_pixels(point, frame);
        Self {
            wait_ms: 0,
            frame,
            action: Action::Gesture {
                duration_ms: None,
                path: vec![
                    Sample { at_ms: 0, position },
                    Sample {
                        at_ms: 50,
                        position,
                    },
                ],
            },
        }
    }

    pub fn duration_ms(&self) -> Option<u32> {
        match &self.action {
            Action::Gesture { path, duration_ms } => {
                duration_ms.or_else(|| path.last().map(|s| s.at_ms))
            }
            Action::Key { .. } => None,
        }
    }

    pub fn set_duration_ms(&mut self, ms: u32) {
        if let Action::Gesture { path, duration_ms } = &mut self.action {
            let recorded = path.last().unwrap().at_ms;
            *duration_ms = (recorded != ms).then_some(ms);
        }
    }

    pub fn label(&self) -> String {
        match &self.action {
            Action::Key { code } => match code {
                4 => "返回".into(),
                3 => "主页".into(),
                187 => "最近任务".into(),
                24 => "增大音量".into(),
                25 => "减小音量".into(),
                164 => "静音".into(),
                _ => format!("设备按键 {code}"),
            },
            Action::Gesture { path, duration_ms } => {
                let last = path.last().expect("validated gesture has an UP sample");
                let (x, y) = path[0].position.pixels(self.frame);
                let (end_x, end_y) = last.position.pixels(self.frame);
                let (dx, dy) = (end_x - x, end_y - y);
                let slop = i32::from(self.frame.0.min(self.frame.1) / 100).clamp(2, 12);
                let near_start = |(px, py): (i32, i32)| (px - x).abs().max((py - y).abs()) <= slop;
                if near_start((end_x, end_y))
                    && path
                        .iter()
                        .all(|sample| near_start(sample.position.pixels(self.frame)))
                {
                    let kind = if duration_ms.unwrap_or(last.at_ms) >= 500 {
                        "长按"
                    } else {
                        "点击"
                    };
                    return format!("{kind}  ({x}, {y})");
                }
                let direction = if dy.abs() > slop && dy.abs() >= 2 * dx.abs() {
                    if dy < 0 { "上滑" } else { "下滑" }
                } else if dx.abs() > slop && dx.abs() >= 2 * dy.abs() {
                    if dx < 0 { "左滑" } else { "右滑" }
                } else {
                    "滑动"
                };
                format!("{direction}  ({x}, {y}) → ({end_x}, {end_y})")
            }
        }
    }
}

fn sample_time(path: &[Sample], index: usize, duration_ms: Option<u32>) -> u32 {
    let Some(duration) = duration_ms else {
        return path[index].at_ms;
    };
    let original = path.last().unwrap().at_ms;
    if original == 0 {
        // All samples fell in the same millisecond. Spread them in their recorded order.
        return (index as u128 * u128::from(duration) / (path.len() - 1) as u128) as u32;
    }
    ((u64::from(path[index].at_ms) * u64::from(duration) + u64::from(original / 2))
        / u64::from(original)) as u32
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Script {
    version: u32,
    pub name: String,
    pub steps: Vec<Step>,
    #[serde(default)]
    pub playback: RunOptions,
}

impl Default for Script {
    fn default() -> Self {
        Self {
            version: SCRIPT_VERSION,
            name: "我的操作".into(),
            steps: Vec::new(),
            playback: RunOptions::default(),
        }
    }
}

impl Script {
    fn validate(&self) -> anyhow::Result<()> {
        anyhow::ensure!(
            self.version == SCRIPT_VERSION,
            "无法读取第 {} 版操作方案",
            self.version
        );
        anyhow::ensure!(!self.name.trim().is_empty(), "请填写方案名称");
        anyhow::ensure!(!self.steps.is_empty(), "请先录制操作或选取点击位置");
        anyhow::ensure!(
            (1..=9999).contains(&self.playback.rounds)
                && [50, 100, 150, 200].contains(&self.playback.speed_percent),
            "执行次数或速度无效"
        );
        for (i, step) in self.steps.iter().enumerate() {
            anyhow::ensure!(
                step.frame.0 != 0 && step.frame.1 != 0,
                "第 {} 步的画面尺寸无效",
                i + 1
            );
            if let Action::Gesture { path, .. } = &step.action {
                anyhow::ensure!(
                    path.len() >= 2
                        && path[0].at_ms == 0
                        && path.windows(2).all(|pair| pair[0].at_ms <= pair[1].at_ms),
                    "第 {} 步的触控轨迹或时间无效",
                    i + 1
                );
            }
        }
        Ok(())
    }

    pub fn load(path: &Path) -> anyhow::Result<Self> {
        let mut script: Self = serde_json::from_reader(BufReader::new(fs::File::open(path)?))?;
        if script.version == 1 {
            // V1 paths already contain the recorded timing and have no duration override.
            script.version = SCRIPT_VERSION;
        }
        script.validate()?;
        Ok(script)
    }

    pub fn save(&self, path: &Path, replace: bool) -> anyhow::Result<()> {
        self.validate()?;
        let directory = path
            .parent()
            .ok_or_else(|| anyhow::anyhow!("缺少保存目录"))?;
        fs::create_dir_all(directory)?;
        let mut temp = tempfile::NamedTempFile::new_in(directory)?;
        serde_json::to_writer(&mut temp, self)?;
        temp.flush()?;
        if replace {
            temp.persist(path)?;
        } else {
            temp.persist_noclobber(path)?;
        }
        Ok(())
    }
}

fn millis(since: Instant, now: Instant) -> u32 {
    now.saturating_duration_since(since)
        .as_millis()
        .min(u32::MAX.into()) as u32
}

struct Stroke {
    start: Instant,
    frame: FrameSize,
    path: Vec<Sample>,
}

pub struct Recorder {
    last_end: Instant,
    paused_at: Option<Instant>,
    stroke: Option<Stroke>,
}

impl Recorder {
    pub fn new(now: Instant) -> Self {
        Self {
            last_end: now,
            paused_at: None,
            stroke: None,
        }
    }

    pub fn is_paused(&self) -> bool {
        self.paused_at.is_some()
    }

    /// The window releases any live contact before toggling recording.
    pub fn toggle_pause(&mut self, now: Instant) {
        if let Some(start) = self.paused_at.take() {
            self.last_end += now.saturating_duration_since(start);
        } else {
            self.paused_at = Some(now);
        }
    }

    pub fn touch(
        &mut self,
        action: &str,
        point: (i32, i32),
        frame: FrameSize,
        now: Instant,
    ) -> Option<Step> {
        if self.is_paused() {
            return None;
        }
        let position = Position::from_pixels(point, frame);
        match action {
            "down" => {
                self.stroke = Some(Stroke {
                    start: now,
                    frame,
                    path: vec![Sample { at_ms: 0, position }],
                })
            }
            "move" => {
                let stroke = self.stroke.as_mut()?;
                if stroke.path.last()?.position != position {
                    stroke.path.push(Sample {
                        at_ms: millis(stroke.start, now),
                        position,
                    });
                }
            }
            "up" => {
                let mut stroke = self.stroke.take()?;
                stroke.path.push(Sample {
                    at_ms: millis(stroke.start, now),
                    position,
                });
                let wait_ms = millis(self.last_end, stroke.start);
                self.last_end = now;
                return Some(Step {
                    wait_ms,
                    frame: stroke.frame,
                    action: Action::Gesture {
                        path: stroke.path,
                        duration_ms: None,
                    },
                });
            }
            _ => {}
        }
        None
    }

    pub fn key(&mut self, code: u32, frame: FrameSize, now: Instant) -> Option<Step> {
        if self.is_paused() {
            return None;
        }
        let wait_ms = millis(self.last_end, now);
        self.last_end = now;
        Some(Step {
            wait_ms,
            frame,
            action: Action::Key { code },
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Input {
    Touch(&'static str, Position),
    Key(u32),
}

#[derive(Debug, PartialEq, Eq)]
pub enum Next {
    Input(Input),
    Wait(Duration),
    Paused,
    Done,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunOptions {
    pub rounds: u32,
    pub gap_ms: u32,
    pub speed_percent: u32,
}

impl Default for RunOptions {
    fn default() -> Self {
        Self {
            rounds: 1,
            gap_ms: 500,
            speed_percent: 100,
        }
    }
}

impl RunOptions {
    fn time(self, ms: u32) -> Duration {
        Duration::from_micros(u64::from(ms) * 100_000 / u64::from(self.speed_percent))
    }
}

pub struct Player {
    steps: Vec<Step>,
    options: RunOptions,
    pub step: usize,
    pub round: u32,
    event: usize,
    due: Instant,
    stroke_start: Instant,
    pub pause_after_gesture: bool,
    paused: Option<(&'static str, Duration)>,
}

fn orientation((w, h): FrameSize) -> std::cmp::Ordering {
    w.cmp(&h)
}

pub fn orientation_label(size: FrameSize) -> &'static str {
    match orientation(size) {
        std::cmp::Ordering::Less => "竖屏",
        std::cmp::Ordering::Greater => "横屏",
        std::cmp::Ordering::Equal => "方形画面",
    }
}

impl Player {
    pub fn new(steps: Vec<Step>, options: RunOptions, now: Instant) -> Option<Self> {
        if steps.is_empty() || options.rounds == 0 || options.speed_percent == 0 {
            return None;
        }
        let due = now + options.time(steps[0].wait_ms);
        Some(Self {
            steps,
            options,
            step: 0,
            round: 1,
            event: 0,
            due,
            stroke_start: now,
            pause_after_gesture: false,
            paused: None,
        })
    }

    pub fn status(&self) -> String {
        let label = self
            .paused
            .map(|p| p.0)
            .unwrap_or(if self.pause_after_gesture {
                "本步结束后暂停"
            } else {
                "执行中"
            });
        format!(
            "{label} · {}/{} 轮 · {}/{} 步",
            self.round.min(self.options.rounds),
            self.options.rounds,
            self.step + 1,
            self.steps.len()
        )
    }

    pub fn is_paused(&self) -> bool {
        self.paused.is_some()
    }

    pub fn pause(&mut self, now: Instant) {
        if self.paused.is_some() {
            return;
        }
        if self.event > 0 {
            self.pause_after_gesture = true;
        } else {
            self.paused = Some(("已暂停", self.due.saturating_duration_since(now)));
        }
    }

    pub fn resume(&mut self, frame: FrameSize, now: Instant) -> Result<(), String> {
        let required = self.steps[self.step].frame;
        if orientation(required) != orientation(frame) {
            return Err(format!(
                "请将设备切换到{}后继续",
                orientation_label(required)
            ));
        }
        if let Some((_, left)) = self.paused.take() {
            self.due = now + left;
        }
        Ok(())
    }

    /// A lifted contact must restart at DOWN even if only the stream resolution changed.
    pub fn resized(&mut self, now: Instant) {
        if self.event > 0 {
            self.event = 0;
            self.pause_after_gesture = false;
            self.paused = Some(("画面已变，本步待重试", Duration::ZERO));
            self.due = now;
        }
    }

    pub fn next(&mut self, frame: FrameSize, now: Instant) -> Next {
        if self.round > self.options.rounds {
            return Next::Done;
        }
        self.check_orientation(frame, now);
        if self.is_paused() {
            return Next::Paused;
        }
        let step = &self.steps[self.step];
        if now < self.due {
            return Next::Wait(self.due - now);
        }
        let input = match &step.action {
            Action::Key { code } => Input::Key(*code),
            Action::Gesture { path, duration_ms } => {
                let sample = &path[self.event];
                let action = if self.event == 0 {
                    self.stroke_start = now;
                    "down"
                } else if self.event + 1 == path.len() {
                    "up"
                } else {
                    "move"
                };
                let input = Input::Touch(action, sample.position);
                self.event += 1;
                if self.event < path.len() {
                    let at_ms = sample_time(path, self.event, *duration_ms);
                    self.due = self.stroke_start + self.options.time(at_ms);
                    return Next::Input(input);
                }
                input
            }
        };
        self.event = 0;
        self.step += 1;
        let mut gap = Duration::ZERO;
        if self.step == self.steps.len() {
            self.step = 0;
            self.round += 1;
            gap = Duration::from_millis(u64::from(self.options.gap_ms));
        }
        self.due = now + gap + self.options.time(self.steps[self.step].wait_ms);
        if self.pause_after_gesture {
            self.pause_after_gesture = false;
            self.pause(now);
        }
        Next::Input(input)
    }

    pub fn check_orientation(&mut self, frame: FrameSize, now: Instant) {
        let required = self.steps[self.step].frame;
        if !self.is_paused() && orientation(required) != orientation(frame) {
            let reason = match orientation(required) {
                std::cmp::Ordering::Less => "等待竖屏",
                std::cmp::Ordering::Greater => "等待横屏",
                std::cmp::Ordering::Equal => "等待方形画面",
            };
            self.paused = Some((reason, self.due.saturating_duration_since(now)));
        }
    }
}

#[cfg(test)]
#[path = "automation_tests.rs"]
mod tests;
