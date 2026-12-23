//! Android CLI integration. Lifecycle and SDK operations use the current `android`
//! command, while configurable devices use the emulator's standard AVD files.
use serde::{Deserialize, Serialize};
use std::{
    cmp::Reverse,
    collections::BTreeMap,
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    thread,
    time::{Duration, Instant},
};

type Result<T> = std::result::Result<T, String>;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub tool_dir: PathBuf,
    pub sdk_dir: PathBuf,
    pub data_dir: PathBuf,
    pub custom_images: Vec<PathBuf>,
}

impl Default for Settings {
    fn default() -> Self {
        let home = dirs::home_dir().unwrap_or_else(std::env::temp_dir);
        let data = dirs::data_local_dir()
            .unwrap_or_else(|| home.clone())
            .join("DroidPilot/android");
        let installed_cli = home.join("AppData/AndroidCLI");
        let tool_dir = find_on_path(cli_name())
            .and_then(|p| p.parent().map(Path::to_owned))
            .or_else(|| {
                installed_cli
                    .join(cli_name())
                    .is_file()
                    .then_some(installed_cli)
            })
            .unwrap_or_else(|| data.join("cli"));
        let sdk_dir = std::env::var_os("ANDROID_HOME")
            .or_else(|| std::env::var_os("ANDROID_SDK_ROOT"))
            .map(PathBuf::from)
            .or_else(|| {
                [
                    home.join("AppData/Local/Android/Sdk"),
                    home.join("Library/Android/sdk"),
                    home.join("Android/Sdk"),
                ]
                .into_iter()
                .find(|p| p.is_dir())
            })
            .unwrap_or_else(|| data.join("sdk"));
        let data_dir = std::env::var_os("ANDROID_USER_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".android"));
        Self {
            tool_dir,
            sdk_dir,
            data_dir,
            custom_images: Vec::new(),
        }
    }
}

fn find_on_path(name: &str) -> Option<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH")?)
        .map(|p| p.join(name))
        .find(|p| p.is_file())
}

fn cli_name() -> &'static str {
    if cfg!(windows) {
        "android.exe"
    } else {
        "android"
    }
}

pub fn host_abi() -> Result<&'static str> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows" | "linux" | "macos", "x86_64") => Ok("x86_64"),
        ("macos", "aarch64") => Ok("arm64-v8a"),
        _ => Err("官方 Android Emulator 暂不支持当前系统与 CPU 架构".into()),
    }
}

/// Bounded live log shared with the desktop. Dropping the owner cancels its job.
#[derive(Clone, Default)]
pub struct Job {
    cancelled: Arc<AtomicBool>,
    log: Arc<Mutex<String>>,
}

impl Job {
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }
    pub fn text(&self) -> String {
        self.log.lock().unwrap().clone()
    }
    pub fn note(&self, text: &str) {
        let mut log = self.log.lock().unwrap();
        log.push_str(text);
        if log.len() > 24_000 {
            let mut start = log.len() - 24_000;
            while !log.is_char_boundary(start) {
                start += 1;
            }
            log.drain(..start);
        }
    }
    fn check(&self) -> Result<()> {
        if self.cancelled.load(Ordering::Relaxed) {
            Err("操作已取消".into())
        } else {
            Ok(())
        }
    }
}

fn command(program: impl AsRef<std::ffi::OsStr>) -> Command {
    let mut command = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    command
}

fn run(mut cmd: Command, job: &Job, timeout: Duration) -> Result<String> {
    job.check()?;
    // Emulator launchers can leave inherited stdout/stderr open in the long-lived
    // emulator. Regular files let us return when the CLI exits, without waiting
    // for EOF from the virtual machine or leaking pipe-reader threads.
    let mut output = [
        tempfile::NamedTempFile::new(),
        tempfile::NamedTempFile::new(),
    ]
    .into_iter()
    .collect::<std::io::Result<Vec<_>>>()
    .map_err(|e| e.to_string())?;
    let mut captured = [Vec::new(), Vec::new()];
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(output[0].reopen().map_err(|e| e.to_string())?)
        .stderr(output[1].reopen().map_err(|e| e.to_string())?)
        .spawn()
        .map_err(|e| format!("无法运行命令 · {e}"))?;
    let start = Instant::now();
    let status = loop {
        for (file, bytes) in output.iter_mut().zip(captured.iter_mut()) {
            drain_output(file.as_file_mut(), bytes, job)?;
        }
        match child.try_wait() {
            Ok(Some(status)) => break Ok(status),
            Ok(None) => {}
            Err(e) => break Err(e.to_string()),
        }
        if job.check().is_err() || start.elapsed() > timeout {
            #[cfg(windows)]
            {
                let _ = command_kill_tree(child.id());
            }
            #[cfg(unix)]
            {
                let _ = command("kill")
                    .args(["-TERM", "--", &format!("-{}", child.id())])
                    .status();
            }
            let _ = child.kill();
            let _ = child.wait();
            break Err(if job.check().is_err() {
                "操作已取消"
            } else {
                "命令执行超时，可查看日志后重试"
            }
            .into());
        }
        thread::sleep(Duration::from_millis(100));
    };
    for (file, bytes) in output.iter_mut().zip(captured.iter_mut()) {
        drain_output(file.as_file_mut(), bytes, job)?;
    }
    let stdout = String::from_utf8_lossy(&captured[0]).into_owned();
    let stderr = String::from_utf8_lossy(&captured[1]).into_owned();
    let status = status?;
    if status.success() {
        Ok(stdout)
    } else {
        Err(format!(
            "命令失败 ({status}) · {}",
            if stderr.trim().is_empty() {
                stdout.trim()
            } else {
                stderr.trim()
            }
        ))
    }
}

fn drain_output(file: &mut fs::File, captured: &mut Vec<u8>, job: &Job) -> Result<()> {
    let mut bytes = Vec::new();
    file.take(2_000_000)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if !bytes.is_empty() {
        job.note(&String::from_utf8_lossy(&bytes));
        let count = bytes
            .len()
            .min(2_000_000_usize.saturating_sub(captured.len()));
        captured.extend_from_slice(&bytes[..count]);
    }
    Ok(())
}

#[cfg(windows)]
fn command_kill_tree(pid: u32) -> std::io::Result<std::process::ExitStatus> {
    command("taskkill.exe")
        .args(["/PID", &pid.to_string(), "/T", "/F"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SystemImage {
    pub package: String,
    pub api: String,
    pub tag: String,
    pub abi: String,
    pub description: String,
    pub directory: Option<PathBuf>,
}

impl SystemImage {
    pub fn label(&self) -> String {
        format!(
            "API {} · {} · {}{}{}",
            self.api,
            self.tag,
            self.abi,
            if self.package.starts_with("custom:") {
                format!(
                    " · 自定义：{} ({})",
                    self.description,
                    self.directory
                        .as_ref()
                        .and_then(|p| p.file_name())
                        .unwrap_or_default()
                        .to_string_lossy()
                )
            } else {
                String::new()
            },
            if self.directory.is_some() {
                " · 已安装"
            } else {
                ""
            }
        )
    }
}

#[derive(Clone, Debug)]
pub struct VirtualDevice {
    pub id: String,
    pub name: String,
    pub api: String,
    pub status: String,
    pub serial: Option<String>,
}

impl VirtualDevice {
    pub fn running(&self) -> bool {
        self.serial.is_some()
            || self.status.eq_ignore_ascii_case("running")
            || self.status.eq_ignore_ascii_case("online")
    }
}

#[derive(Clone, Debug)]
pub struct DeviceSpec {
    pub name: String,
    pub cores: u32,
    pub ram_mb: u32,
    pub disk_gb: u32,
    pub width: u32,
    pub height: u32,
    pub density: u32,
    pub gpu: String,
}

impl Default for DeviceSpec {
    fn default() -> Self {
        Self {
            name: "DroidPilot Phone".into(),
            cores: 4,
            ram_mb: 4096,
            disk_gb: 16,
            width: 1080,
            height: 1920,
            density: 420,
            gpu: "auto".into(),
        }
    }
}

impl DeviceSpec {
    fn validate(&self) -> Result<()> {
        if self.name.trim().is_empty()
            || self.name.chars().count() > 80
            || self.name.chars().any(char::is_control)
        {
            return Err("设备名称应为 1–80 个字符，不能包含控制字符".into());
        }
        for (name, value, min, max) in [
            ("CPU 核心数", self.cores, 1, 64),
            ("内存 (MiB)", self.ram_mb, 512, 32768),
            ("磁盘 (GiB)", self.disk_gb, 2, 2048),
            ("宽度", self.width, 240, 8192),
            ("高度", self.height, 240, 8192),
            ("DPI", self.density, 72, 1000),
        ] {
            if !(min..=max).contains(&value) {
                return Err(format!("{name} 应在 {min}–{max} 之间"));
            }
        }
        if !self.width.is_multiple_of(2) || !self.height.is_multiple_of(2) {
            return Err("屏幕宽高请使用偶数像素".into());
        }
        if !matches!(self.gpu.as_str(), "auto" | "host" | "software") {
            return Err("GPU 模式无效".into());
        }
        Ok(())
    }
}

impl Settings {
    pub fn avd_dir(&self) -> PathBuf {
        self.data_dir.join("avd")
    }
    pub fn cli_path(&self) -> PathBuf {
        self.tool_dir.join(cli_name())
    }

    pub fn validate(&self) -> Result<()> {
        host_abi()?;
        for p in [&self.tool_dir, &self.sdk_dir, &self.data_dir] {
            if !p.is_absolute() || p.to_string_lossy().contains(['\n', '\r', '\0']) {
                return Err("工具、SDK 和虚拟设备目录必须是有效的绝对路径".into());
            }
        }
        Ok(())
    }

    fn cli(&self, args: &[&str], job: &Job) -> Result<String> {
        self.validate()?;
        if !self.cli_path().is_file() {
            return Err("请先安装 Android CLI，或选择包含 android 可执行文件的工具目录".into());
        }
        fs::create_dir_all(self.avd_dir()).map_err(|e| e.to_string())?;
        job.note(&format!("\n$ android {}\n", args.join(" ")));
        let mut cmd = command(self.cli_path());
        cmd.arg("--no-metrics")
            .arg(format!("--sdk={}", self.sdk_dir.display()))
            .args(args)
            .env("ANDROID_HOME", &self.sdk_dir)
            .env("ANDROID_SDK_ROOT", &self.sdk_dir)
            .env("ANDROID_USER_HOME", &self.data_dir)
            .env("ANDROID_AVD_HOME", self.avd_dir());
        run(cmd, job, Duration::from_secs(1800))
    }

    pub fn version(&self, job: &Job) -> Result<String> {
        self.cli(&["--version"], job).map(|s| s.trim().into())
    }
    pub fn update_cli(&self, job: &Job) -> Result<()> {
        self.cli(&["update"], job).map(drop)
    }

    pub fn install_cli(&self, job: &Job) -> Result<()> {
        self.validate()?;
        if self.cli_path().exists() {
            return Err("工具目录已有 Android CLI，请使用「更新 CLI」".into());
        }
        let platform = match (std::env::consts::OS, std::env::consts::ARCH) {
            ("windows", "x86_64") => "windows_x86_64",
            ("linux", "x86_64") => "linux_x86_64",
            ("macos", "x86_64") => "darwin_x86_64",
            ("macos", "aarch64") => "darwin_arm64",
            _ => unreachable!(),
        };
        fs::create_dir_all(&self.tool_dir).map_err(|e| e.to_string())?;
        let temp = tempfile::NamedTempFile::new_in(&self.tool_dir).map_err(|e| e.to_string())?;
        let url = format!(
            "https://dl.google.com/android/cli/latest/{platform}/{}",
            cli_name()
        );
        job.note("下载 Google 官方最新 Android CLI…\n");
        let mut curl = command(if cfg!(windows) { "curl.exe" } else { "curl" });
        curl.args([
            "--fail",
            "--location",
            "--proto",
            "=https",
            "--connect-timeout",
            "30",
            "--max-time",
            "600",
            "--output",
        ])
        .arg(temp.path())
        .arg(url);
        run(curl, job, Duration::from_secs(650))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            temp.as_file()
                .set_permissions(fs::Permissions::from_mode(0o755))
                .map_err(|e| e.to_string())?;
        }
        temp.persist_noclobber(self.cli_path())
            .map_err(|e| e.to_string())?;
        self.version(job).map(drop)
    }

    pub fn install_package(&self, package: &str, job: &Job) -> Result<()> {
        if !matches!(package, "emulator" | "platform-tools") && parse_package(package).is_none() {
            return Err("SDK 包名称无效".into());
        }
        fs::create_dir_all(&self.sdk_dir).map_err(|e| e.to_string())?;
        self.cli(&["sdk", "install", package], job).map(drop)
    }

    pub fn list_devices(&self, job: &Job) -> Result<Vec<VirtualDevice>> {
        let output = self.cli(&["emulator", "list", "--long"], job)?;
        parse_devices(&output)
    }

    pub fn list_images(&self, online: bool, job: &Job) -> Result<Vec<SystemImage>> {
        let args = if online {
            vec!["sdk", "list", "--all", "system-images/*"]
        } else {
            vec!["sdk", "list", "system-images/*"]
        };
        let output = self.cli(&args, job)?;
        let mut images = parse_images(&output, &self.sdk_dir);
        let mut imported = self.custom_images.clone();
        if let Ok(entries) = fs::read_dir(self.sdk_dir.join("droidpilot-images")) {
            imported.extend(entries.filter_map(|e| e.ok()).map(|e| e.path()));
        }
        for dir in imported {
            let Ok(dir) = fs::canonicalize(dir) else {
                continue;
            };
            if let Ok(image) = inspect_image(&dir) {
                if !images.iter().any(|i| i.directory.as_ref() == Some(&dir)) {
                    images.push(image);
                }
            }
        }
        let abi = host_abi()?;
        images.retain(|i| i.abi == abi);
        images.sort_by_key(|image| {
            let version = api_level(image.api.split('-').next().unwrap_or_default());
            let preview = version.is_none() || image.api.contains("-beta");
            let kind = match image.tag.as_str() {
                "google_apis" => 0,
                "google_apis_playstore" => 1,
                "default" => 2,
                _ => 3,
            };
            (image.directory.is_none(), preview, Reverse(version), kind)
        });
        Ok(images)
    }

    pub fn lifecycle(&self, action: &str, id: &str, cold: bool, job: &Job) -> Result<()> {
        if !matches!(action, "start" | "stop" | "remove") || !valid_id(id) {
            return Err("虚拟设备命令或标识无效".into());
        }
        if action == "remove"
            && self
                .list_devices(job)?
                .iter()
                .any(|d| d.id == id && d.running())
        {
            return Err("请先停止这台虚拟设备，再删除其数据".into());
        }
        let mut args = vec!["emulator", action, id];
        if action == "start" && cold {
            args.push("--cold");
        }
        self.cli(&args, job).map(drop)
    }

    pub fn acceleration(&self, job: &Job) -> Result<String> {
        let name = if cfg!(windows) {
            "emulator.exe"
        } else {
            "emulator"
        };
        let mut cmd = command(self.sdk_dir.join("emulator").join(name));
        cmd.arg("-accel-check");
        run(cmd, job, Duration::from_secs(30))
    }

    pub fn create_device(
        &self,
        image: &SystemImage,
        spec: &DeviceSpec,
        job: &Job,
    ) -> Result<String> {
        self.validate()?;
        spec.validate()?;
        let directory = image.directory.as_ref().ok_or("请先下载所选系统镜像")?;
        let checked = inspect_image(directory)?;
        if checked.abi != host_abi()? {
            return Err("镜像架构与当前电脑不匹配".into());
        }
        // Emulator enforces this floor on first boot (API >= 24 or Play Store).
        if spec.disk_gb < 6
            && (api_level(&checked.api) >= Some((24, 0)) || checked.tag.contains("playstore"))
        {
            return Err(
                "此系统镜像的内部存储至少需要 6 GiB（Android API 24 及以上或 Google Play 镜像）"
                    .into(),
            );
        }
        let id = device_id(spec.name.trim());
        fs::create_dir_all(self.avd_dir()).map_err(|e| e.to_string())?;
        let root = fs::canonicalize(self.avd_dir()).map_err(|e| e.to_string())?;
        let dir = root.join(format!("{id}.avd"));
        let index = root.join(format!("{id}.ini"));
        if index.exists() || dir.exists() {
            return Err("已有同名虚拟设备，请修改名称".into());
        }
        job.check()?;
        fs::create_dir(&dir).map_err(|e| e.to_string())?;
        let result = (|| {
            let config = device_config(&id, &checked, spec)?;
            fs::write(dir.join("config.ini"), config).map_err(|e| e.to_string())?;
            let mut ini = tempfile::NamedTempFile::new_in(&root).map_err(|e| e.to_string())?;
            write!(
                ini,
                "avd.ini.encoding=UTF-8\npath={}\ntarget=android-{}\n",
                ini_path(&dir)?,
                checked.api
            )
            .map_err(|e| e.to_string())?;
            ini.flush().map_err(|e| e.to_string())?;
            ini.persist_noclobber(&index).map_err(|e| e.to_string())?;
            Ok::<_, String>(())
        })();
        if let Err(error) = result {
            // Only files made by this creation are removed; existing AVDs are never overwritten.
            let _ = fs::remove_file(dir.join("config.ini"));
            let _ = fs::remove_dir(&dir);
            return Err(error);
        }
        job.note(&format!("已创建 {id}\n设备目录：{}\n", dir.display()));
        Ok(id)
    }

    /// Copy a complete SDK/AOSP emulator image, or replace system.img in a selected base.
    /// The source is preserved; imported files live in the selected SDK directory.
    pub fn import_image(
        &self,
        source: &Path,
        base: Option<&SystemImage>,
        job: &Job,
    ) -> Result<PathBuf> {
        self.validate()?;
        let (base_dir, override_system) = if source.is_file() {
            let base = base
                .and_then(|i| i.directory.as_deref())
                .ok_or("导入单独 system.img 前，请选择已安装的基础镜像")?;
            (base, Some(source))
        } else {
            (source, None)
        };
        let image = inspect_image(base_dir)?;
        if image.abi != host_abi()? {
            return Err("镜像 CPU 架构与当前电脑不匹配".into());
        }
        let root = self.sdk_dir.join("droidpilot-images");
        fs::create_dir_all(&root).map_err(|e| e.to_string())?;
        let root = fs::canonicalize(root).map_err(|e| e.to_string())?;
        let source_root = fs::canonicalize(base_dir).map_err(|e| e.to_string())?;
        if root.starts_with(&source_root) {
            return Err("导入目标不能位于源镜像目录内".into());
        }
        let stage = tempfile::Builder::new()
            .prefix("import-")
            .tempdir_in(&root)
            .map_err(|e| e.to_string())?;
        copy_tree(&source_root, stage.path(), override_system, job)?;
        if let Some(system) = override_system {
            copy_file(system, &stage.path().join("system.img"), job)?;
        }
        let name = source.file_name().unwrap_or_default().to_string_lossy();
        fs::write(
            stage.path().join("droidpilot-image-name.txt"),
            name.as_bytes(),
        )
        .map_err(|e| e.to_string())?;
        inspect_image(stage.path())?;
        job.check()?;
        let path = stage.keep();
        job.note(&format!("导入完成：{}\n", path.display()));
        Ok(path)
    }
}

fn copy_tree(src: &Path, dst: &Path, override_system: Option<&Path>, job: &Job) -> Result<()> {
    for entry in fs::read_dir(src).map_err(|e| e.to_string())? {
        job.check()?;
        let entry = entry.map_err(|e| e.to_string())?;
        let kind = entry.file_type().map_err(|e| e.to_string())?;
        let target = dst.join(entry.file_name());
        if kind.is_symlink() {
            return Err(format!(
                "镜像含符号链接，请先展开：{}",
                entry.path().display()
            ));
        }
        if kind.is_dir() {
            fs::create_dir(&target).map_err(|e| e.to_string())?;
            copy_tree(&entry.path(), &target, override_system, job)?;
        } else if kind.is_file()
            && !(override_system.is_some() && entry.file_name() == "system.img")
        {
            copy_file(&entry.path(), &target, job)?;
        }
    }
    Ok(())
}

fn copy_file(src: &Path, dst: &Path, job: &Job) -> Result<()> {
    job.note(&format!("复制 {}\n", src.display()));
    let mut input = fs::File::open(src).map_err(|e| e.to_string())?;
    let mut output = fs::File::create(dst).map_err(|e| e.to_string())?;
    let mut buffer = vec![0; 1024 * 1024];
    loop {
        job.check()?;
        let n = input.read(&mut buffer).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        output.write_all(&buffer[..n]).map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn properties(text: &str) -> BTreeMap<String, String> {
    text.lines()
        .filter_map(|line| {
            let line = line.trim();
            if line.starts_with('#') {
                return None;
            }
            let (k, v) = line.split_once('=')?;
            Some((k.trim().into(), v.trim().into()))
        })
        .collect()
}

pub fn inspect_image(directory: &Path) -> Result<SystemImage> {
    let props = fs::read_to_string(directory.join("source.properties")).map_err(|_| {
        "请选择包含 source.properties 的完整 Android Emulator 系统镜像目录".to_string()
    })?;
    let props = properties(&props);
    let api = props
        .get("AndroidVersion.ApiLevel")
        .filter(|s| api_level(s).is_some())
        .ok_or("镜像缺少有效的 AndroidVersion.ApiLevel")?
        .clone();
    let abi = props
        .get("SystemImage.Abi")
        .filter(|s| matches!(s.as_str(), "x86_64" | "arm64-v8a" | "x86"))
        .ok_or("镜像缺少受支持的 SystemImage.Abi")?
        .clone();
    let nonempty =
        |file: &str| fs::metadata(directory.join(file)).is_ok_and(|m| m.is_file() && m.len() > 0);
    for file in ["system.img", "ramdisk.img"] {
        if !nonempty(file) {
            return Err(format!("镜像缺少 {file}，无法创建可启动的虚拟设备"));
        }
    }
    // Recent SDK images initialize userdata from data/ (e.g. data/empty_data_disk).
    if !nonempty("userdata.img") && !directory.join("data").is_dir() {
        return Err("镜像缺少 userdata.img 或 data 初始化目录".into());
    }
    if !["kernel-ranchu", "kernel-ranchu-64", "kernel-qemu"]
        .into_iter()
        .any(nonempty)
    {
        return Err("镜像缺少 Emulator 内核 kernel-ranchu / kernel-qemu".into());
    }
    let tag = props
        .get("SystemImage.TagId")
        .cloned()
        .unwrap_or_else(|| "default".into());
    let description = fs::read_to_string(directory.join("droidpilot-image-name.txt"))
        .ok()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| props.get("Pkg.Desc").cloned())
        .unwrap_or_else(|| "自定义镜像".into());
    Ok(SystemImage {
        package: format!("custom:{}", directory.display()),
        api,
        tag,
        abi,
        description,
        directory: Some(directory.to_path_buf()),
    })
}

fn parse_package(package: &str) -> Option<(&str, &str, &str)> {
    let parts: Vec<_> = package.split('/').collect();
    if parts.len() != 4
        || parts[0] != "system-images"
        || !parts[1].starts_with("android-")
        || parts.iter().any(|p| {
            p.is_empty()
                || *p == "."
                || *p == ".."
                || !p
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        })
    {
        return None;
    }
    Some((parts[1].strip_prefix("android-")?, parts[2], parts[3]))
}

fn parse_images(text: &str, sdk: &Path) -> Vec<SystemImage> {
    let mut images = BTreeMap::new();
    for line in text.lines() {
        let Some(package) = line.split_whitespace().next() else {
            continue;
        };
        let Some((api, tag, abi)) = parse_package(package) else {
            continue;
        };
        let dir = sdk.join(package);
        let directory = inspect_image(&dir).ok().map(|_| dir);
        images
            .entry(package.to_string())
            .or_insert_with(|| SystemImage {
                package: package.into(),
                api: api.into(),
                tag: tag.into(),
                abi: abi.into(),
                description: line.trim().to_string(),
                directory,
            });
    }
    images.into_values().collect()
}

fn api_level(api: &str) -> Option<(u32, u32)> {
    let (major, minor) = api.split_once('.').unwrap_or((api, "0"));
    Some((major.parse().ok()?, minor.parse().ok()?))
}

fn parse_devices(text: &str) -> Result<Vec<VirtualDevice>> {
    if text.trim().is_empty()
        || text.to_lowercase().contains("no virtual devices")
        || text.to_lowercase().contains("no avds")
    {
        return Ok(Vec::new());
    }
    let mut devices = Vec::new();
    let mut header = false;
    for line in text.lines() {
        if line.starts_with("AVD ID") {
            header = true;
            continue;
        }
        if !header || line.trim().is_empty() {
            continue;
        }
        // Names may contain repeated spaces and even "android-". The last
        // Android API token starts the fixed, whitespace-separated tail.
        let (identity, tail) = line
            .rfind("android-")
            .map(|at| line.split_at(at))
            .unwrap_or(("", ""));
        let identity = identity.trim();
        let id = identity.split_whitespace().next().unwrap_or("");
        let name = identity.get(id.len()..).unwrap_or("").trim();
        let fields: Vec<_> = tail.split_whitespace().collect();
        if !(2..=3).contains(&fields.len()) || !valid_id(id) || name.is_empty() {
            return Err(format!(
                "无法识别 Android CLI 设备列表，请更新 CLI 后重试：{line}"
            ));
        }
        devices.push(VirtualDevice {
            id: id.into(),
            name: name.into(),
            api: fields[0].into(),
            status: fields[1].into(),
            serial: fields.get(2).map(|s| (*s).into()),
        });
    }
    if !header {
        return Err(format!("Android CLI 列表格式发生变化：{}", text.trim()));
    }
    Ok(devices)
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 120
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
        && !id.starts_with('.')
        && !id.starts_with('-')
}

fn device_id(name: &str) -> String {
    // Keep short ASCII names readable and fit the CLI's ID column. Other names
    // get a stable, portable file identifier.
    let plain: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let plain = plain.trim_matches('_');
    if !plain.is_empty() && plain.len() <= 20 && name.is_ascii() {
        format!("DP_{plain}")
    } else {
        let hash = name.as_bytes().iter().fold(0xcbf29ce484222325_u64, |a, b| {
            (a ^ u64::from(*b)).wrapping_mul(0x100000001b3)
        });
        format!("DP_{hash:016x}")
    }
}

fn ini_path(path: &Path) -> Result<String> {
    let path = path.to_str().ok_or("镜像或设备路径不是有效的 UTF-8")?;
    if path.contains(['\n', '\r', '\0']) {
        return Err("路径含有无效控制字符".into());
    }
    // Windows canonical paths may have an extended prefix unsupported by emulator INIs.
    Ok(path
        .strip_prefix(r"\\?\")
        .unwrap_or(path)
        .replace('\\', "/"))
}

fn device_config(id: &str, image: &SystemImage, spec: &DeviceSpec) -> Result<String> {
    let path = ini_path(image.directory.as_ref().ok_or("镜像尚未安装")?)?;
    let arch = match image.abi.as_str() {
        "arm64-v8a" => "arm64",
        other => other,
    };
    let props = [
        ("AvdId", id.to_string()),
        ("avd.ini.displayname", spec.name.trim().into()),
        ("avd.ini.encoding", "UTF-8".into()),
        ("abi.type", image.abi.clone()),
        ("hw.cpu.arch", arch.into()),
        ("hw.cpu.ncore", spec.cores.to_string()),
        ("hw.ramSize", spec.ram_mb.to_string()),
        ("disk.dataPartition.size", format!("{}G", spec.disk_gb)),
        ("hw.lcd.width", spec.width.to_string()),
        ("hw.lcd.height", spec.height.to_string()),
        ("hw.lcd.density", spec.density.to_string()),
        ("hw.gpu.enabled", "yes".into()),
        ("hw.gpu.mode", spec.gpu.clone()),
        ("hw.keyboard", "yes".into()),
        ("hw.mainKeys", "no".into()),
        ("hw.battery", "yes".into()),
        ("hw.accelerometer", "yes".into()),
        ("hw.gps", "yes".into()),
        ("hw.audioInput", "yes".into()),
        ("hw.camera.back", "virtualscene".into()),
        ("hw.camera.front", "emulated".into()),
        ("image.sysdir.1", format!("{}/", path.trim_end_matches('/'))),
        ("tag.id", image.tag.clone()),
        ("tag.display", image.tag.clone()),
        ("target", format!("android-{}", image.api)),
        ("skin.dynamic", "yes".into()),
        ("skin.name", format!("{}x{}", spec.width, spec.height)),
        ("showDeviceFrame", "no".into()),
        ("fastboot.forceColdBoot", "no".into()),
        ("fastboot.forceFastBoot", "yes".into()),
        (
            "PlayStore.enabled",
            if image.tag.contains("playstore") {
                "true"
            } else {
                "false"
            }
            .into(),
        ),
    ];
    Ok(props
        .into_iter()
        .map(|(k, v)| format!("{k}={v}\n"))
        .collect())
}

#[cfg(test)]
mod tests;
