use crate::{
    Desktop,
    storage::{self, DEFAULT_REMOTE, Location},
};
use gpui::{prelude::*, *};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    fs,
    io::Write,
    path::{Path, PathBuf},
};

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    pub android: droidpilot_device::android::Settings,
    pub computer: PathBuf,
    pub mode: crate::style::Mode,
    pub accent: u32,
    fixed_accent: bool,
    devices: HashMap<String, String>,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            android: Default::default(),
            computer: dirs::download_dir()
                .or_else(dirs::home_dir)
                .unwrap_or_else(std::env::temp_dir),
            mode: Default::default(),
            accent: crate::style::DEFAULT_BLUE,
            fixed_accent: false,
            devices: HashMap::new(),
        }
    }
}

impl Preferences {
    pub fn accent_override(&self) -> Option<u32> {
        // Older files always stored a number, even for the default preset.
        (self.fixed_accent || self.accent != crate::style::DEFAULT_BLUE).then_some(self.accent)
    }

    pub fn set_accent(&mut self, accent: Option<u32>) {
        self.fixed_accent = accent.is_some();
        self.accent = accent.unwrap_or(crate::style::DEFAULT_BLUE);
    }

    pub fn file() -> PathBuf {
        dirs::config_dir()
            .unwrap_or_else(std::env::temp_dir)
            .join("DroidPilot")
            .join("transfers.json")
    }

    pub fn load(path: &Path) -> Result<Self, String> {
        match fs::read(path) {
            Ok(data) => {
                serde_json::from_slice(&data).map_err(|e| format!("无法读取接收位置 · {e}"))
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e.to_string()),
        }
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        let parent = path.parent().ok_or("缺少设置目录")?;
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        let mut temp = tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
        serde_json::to_writer_pretty(&mut temp, self).map_err(|e| e.to_string())?;
        temp.flush().map_err(|e| e.to_string())?;
        temp.persist(path).map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn device(&self, serial: &str) -> Location {
        Location::device(
            serial,
            self.devices
                .get(serial)
                .map(String::as_str)
                .unwrap_or(DEFAULT_REMOTE),
        )
    }

    pub fn set_directory(&mut self, dir: &Location) {
        match dir {
            Location::Computer(path) => self.computer = path.clone(),
            Location::Device { serial, path } => {
                self.devices.insert(serial.clone(), path.clone());
            }
        }
    }
}

#[derive(Clone)]
pub enum Job {
    Copy {
        source: Location,
        directory: Location,
    },
    Install {
        serial: String,
        source: PathBuf,
    },
}

impl Job {
    fn label(&self) -> String {
        match self {
            Self::Copy { source, .. } => source.name(),
            Self::Install { source, .. } => Location::Computer(source.clone()).name(),
        }
    }

    fn target(&self) -> String {
        match self {
            Self::Copy {
                directory: Location::Device { serial, path },
                ..
            } => format!("{serial} · {path}"),
            Self::Copy { directory, .. } => directory.label(),
            Self::Install { serial, .. } => format!("安装到 {serial}"),
        }
    }

    fn run(&self) -> Result<String, String> {
        match self {
            Self::Copy { source, directory } => storage::copy(source, directory),
            Self::Install { serial, source } => storage::install(serial, source),
        }
    }
}

pub enum State {
    ChooseApk(Job),
    Queued(Job),
    Running,
    Finished(Result<String, String>),
    Skipped,
}

impl State {
    pub fn is_history(&self) -> bool {
        matches!(self, Self::Finished(_) | Self::Skipped)
    }
}

pub struct Record {
    pub id: u64,
    pub name: String,
    pub target: String,
    pub state: State,
}

pub struct Completion {
    pub message: String,
}

pub struct DirectoryUpdates;
impl EventEmitter<HashSet<Location>> for DirectoryUpdates {}

#[derive(Default)]
pub struct Transfers {
    pub records: VecDeque<Record>,
    next_id: u64,
    busy: bool,
    changed_dirs: HashSet<Location>,
}
impl EventEmitter<Completion> for Transfers {}

impl Transfers {
    pub fn for_device(serial: &str, cx: &mut App) -> Entity<Self> {
        if let Some(queue) = cx.global::<Desktop>().transfers.get(serial) {
            return queue.clone();
        }
        let queue = cx.new(|_| Self::default());
        cx.global_mut::<Desktop>()
            .transfers
            .insert(serial.into(), queue.clone());
        queue
    }

    pub fn submit(&mut self, jobs: impl IntoIterator<Item = (Job, bool)>, cx: &mut Context<Self>) {
        for (job, choose) in jobs {
            self.next_id += 1;
            self.records.push_back(Record {
                id: self.next_id,
                name: job.label(),
                target: job.target(),
                state: if choose {
                    State::ChooseApk(job)
                } else {
                    State::Queued(job)
                },
            });
        }
        self.advance(cx);
    }

    pub fn decide(&mut self, id: u64, choice: ApkChoice, cx: &mut Context<Self>) {
        let Some(record) = self.records.iter_mut().find(|r| r.id == id) else {
            return;
        };
        let State::ChooseApk(Job::Copy {
            source: Location::Computer(path),
            directory: Location::Device { serial, .. },
        }) = &record.state
        else {
            return;
        };
        let state = match choice {
            ApkChoice::Install => {
                let job = Job::Install {
                    serial: serial.clone(),
                    source: path.clone(),
                };
                record.target = job.target();
                State::Queued(job)
            }
            ApkChoice::Send => match std::mem::replace(&mut record.state, State::Skipped) {
                State::ChooseApk(job) => State::Queued(job),
                _ => unreachable!(),
            },
            ApkChoice::Cancel => State::Skipped,
        };
        record.state = state;
        self.advance(cx);
    }

    pub fn remove_history(&mut self, ids: &HashSet<u64>, cx: &mut Context<Self>) -> usize {
        let before = self.records.len();
        self.records
            .retain(|r| !(ids.contains(&r.id) && r.state.is_history()));
        let removed = before - self.records.len();
        if removed > 0 {
            cx.notify();
        }
        removed
    }

    fn advance(&mut self, cx: &mut Context<Self>) {
        while self.records.len() > 120 {
            let Some(i) = self.records.iter().position(|r| r.state.is_history()) else {
                break;
            };
            self.records.remove(i);
        }
        cx.notify();
        if self.busy {
            return;
        }
        let Some(r) = self
            .records
            .iter_mut()
            .find(|r| matches!(r.state, State::Queued(_)))
        else {
            if !self.changed_dirs.is_empty() {
                let dirs = std::mem::take(&mut self.changed_dirs);
                let updates = cx.global::<Desktop>().directory_updates.clone();
                updates.update(cx, |_, cx| cx.emit(dirs));
            }
            return;
        };
        let State::Queued(job) = std::mem::replace(&mut r.state, State::Running) else {
            unreachable!()
        };
        let (id, name) = (r.id, r.name.clone());
        self.busy = true;
        let result = cx.background_executor().spawn(async move {
            let result = job.run();
            (job, result)
        });
        cx.spawn(async move |queue, cx| {
            let (job, result) = result.await;
            let _ = queue.update(cx, |q, cx| {
                q.busy = false;
                let message = match (&job, &result) {
                    (Job::Copy { .. }, Ok(_)) => format!("传输完成 · {name}"),
                    (Job::Install { .. }, Ok(_)) => format!("安装完成 · {name}"),
                    (_, Err(err)) => format!("{name} 失败 · {err}"),
                };
                if result.is_ok()
                    && let Job::Copy { directory, .. } = job
                {
                    q.changed_dirs.insert(directory);
                }
                if let Some(r) = q.records.iter_mut().find(|r| r.id == id) {
                    r.state = State::Finished(result);
                }
                cx.emit(Completion { message });
                q.advance(cx);
            });
        })
        .detach();
    }
}

#[derive(Clone, Copy)]
pub enum ApkChoice {
    Install,
    Send,
    Cancel,
}

/// Both the native file picker and an OS drop capture the destination before any APK decision.
pub fn receive(
    paths: Vec<PathBuf>,
    directory: Location,
    queue: &Entity<Transfers>,
    cx: &mut App,
) -> bool {
    submit_files(
        paths.into_iter().map(Location::Computer),
        directory,
        queue,
        cx,
    )
}

pub fn copy_file(source: Location, cx: &mut App) -> Result<(), String> {
    let desktop = cx.global_mut::<Desktop>();
    if let Location::Computer(path) = &source {
        if desktop.system_files.is_none() {
            desktop.system_files = arboard::Clipboard::new().ok();
        }
        if let Some(clipboard) = &mut desktop.system_files {
            clipboard
                .set()
                .file_list(&[path])
                .map_err(|e| format!("无法复制文件 · {e}"))?;
            desktop.clipboard_revision += 1;
            desktop.file_clipboard = None;
            return Ok(());
        }
    }
    let token = format!(
        "DroidPilot/file/{}/{}",
        std::process::id(),
        desktop.clipboard_revision + 1
    );
    let item = ClipboardItem::new_string_with_metadata(source.label(), token.clone());
    desktop.file_clipboard = Some((token, source));
    crate::write_clipboard(item, cx);
    Ok(())
}

pub enum Paste {
    Files(Vec<Location>),
    Text(String),
}

pub fn read_paste(cx: &App) -> Task<Paste> {
    let item = cx.read_from_clipboard();
    if let Some(item) = &item {
        // Only an app-owned clipboard entry can designate a file on an Android device.
        if let Some((token, source)) = &cx.global::<Desktop>().file_clipboard
            && item.metadata() == Some(token)
        {
            return Task::ready(Paste::Files(vec![source.clone()]));
        }
        let files: Vec<_> = item
            .entries()
            .iter()
            .filter_map(|entry| match entry {
                ClipboardEntry::ExternalPaths(paths) => Some(paths.paths()),
                _ => None,
            })
            .flatten()
            .cloned()
            .map(Location::Computer)
            .collect();
        if !files.is_empty() {
            return Task::ready(Paste::Files(files));
        }
    }
    let text = item.and_then(|item| item.text()).unwrap_or_default();
    #[cfg(target_os = "linux")]
    // GPUI's Linux clipboard reads text and images. File managers also offer text/uri-list.
    // Its owner may need this same UI thread to answer, so probe the typed format off-thread.
    return cx.background_executor().spawn(async move {
        if let Ok(mut clipboard) = arboard::Clipboard::new()
            && let Ok(paths) = clipboard.get().file_list()
            && !paths.is_empty()
        {
            return Paste::Files(paths.into_iter().map(Location::Computer).collect());
        }
        Paste::Text(text)
    });
    #[cfg(not(target_os = "linux"))]
    Task::ready(Paste::Text(text))
}

pub fn submit_files(
    sources: impl IntoIterator<Item = Location>,
    directory: Location,
    queue: &Entity<Transfers>,
    cx: &mut App,
) -> bool {
    let mut pending_apk = false;
    let jobs = sources.into_iter().map(|source| {
        let apk = matches!((&source, &directory), (Location::Computer(path), Location::Device { .. }) if storage::is_apk(path));
        pending_apk |= apk;
        (
            Job::Copy {
                source,
                directory: directory.clone(),
            },
            apk,
        )
    });
    queue.update(cx, |q, cx| q.submit(jobs, cx));
    pending_apk
}

#[cfg(test)]
mod tests {
    use super::{DEFAULT_REMOTE, Location, Preferences, fs};
    use crate::style::{DEFAULT_BLUE, Mode};
    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "run under a disposable X11 or Wayland session"]
    fn linux_system_file_clipboard() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("测试 file #1.txt");
        fs::write(&path, b"file clipboard").unwrap();
        let mut owner = arboard::Clipboard::new().unwrap();
        let mut reader = arboard::Clipboard::new().unwrap();
        owner.set().file_list(&[&path]).unwrap();
        assert_eq!(reader.get().file_list().unwrap(), vec![path.clone()]);
        owner.set_text(path.to_string_lossy()).unwrap();
        assert!(
            reader.get().file_list().is_err(),
            "plain path text must stay text"
        );
    }
    #[test]
    fn legacy_preset_and_explicit_blue_survive_reopening() {
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("settings.json");
        for (legacy, expected) in [
            (DEFAULT_BLUE, None),
            (0, Some(0)),
            (0x6352b9, Some(0x6352b9)),
        ] {
            fs::write(&file, format!(r#"{{"accent":{legacy}}}"#)).unwrap();
            let mut prefs = Preferences::load(&file).unwrap();
            assert_eq!(prefs.accent_override(), expected);
            for choice in [Some(DEFAULT_BLUE), None] {
                prefs.set_accent(choice);
                prefs.save(&file).unwrap();
                prefs = Preferences::load(&file).unwrap();
                assert_eq!(prefs.accent_override(), choice);
            }
        }
    }

    #[test]
    fn preferences_reopen_per_serial_and_migrate_missing_appearance() {
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("settings.json");
        fs::write(&file, b"{}").unwrap();
        let mut prefs = Preferences::load(&file).unwrap();
        assert_eq!(prefs.mode, Mode::System);
        assert_eq!(prefs.accent, DEFAULT_BLUE);
        prefs.mode = Mode::Dark;
        prefs.accent = 0x6265ca;
        prefs.set_directory(&Location::device("first", "/sdcard/目录"));
        prefs.set_directory(&Location::Computer(temp.path().into()));
        prefs.save(&file).unwrap();
        let saved = Preferences::load(&file).unwrap();
        assert_eq!((saved.mode, saved.accent), (Mode::Dark, 0x6265ca));
        assert_eq!(saved.computer, temp.path());
        assert_eq!(saved.device("first").label(), "/sdcard/目录");
        assert_eq!(saved.device("second").label(), DEFAULT_REMOTE);
    }
}
