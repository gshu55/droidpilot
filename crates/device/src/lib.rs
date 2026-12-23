use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
    sync::OnceLock,
};

pub mod android;
pub mod host_files;
pub mod host_shell;
pub mod scrcpy;
pub mod sensors;

// ── 内嵌 ADB 二进制 ────────────────────────────────────────────────────────────
// 将各平台 adb 放入 src-tauri/binaries/<platform>/ 目录后重新编译，
// 程序将在运行时自动提取到用户缓存目录并使用，无需系统环境中安装 adb。

#[cfg(all(has_embedded_adb, target_os = "windows"))]
static ADB_BINARY: &[u8] = include_bytes!("../../../src-tauri/binaries/windows/adb.exe");

#[cfg(all(has_embedded_adb, target_os = "windows"))]
static ADB_WIN_API_DLL: &[u8] = include_bytes!("../../../src-tauri/binaries/windows/AdbWinApi.dll");

#[cfg(all(has_embedded_adb, target_os = "windows"))]
static ADB_WIN_USB_DLL: &[u8] =
    include_bytes!("../../../src-tauri/binaries/windows/AdbWinUsbApi.dll");

#[cfg(all(has_embedded_adb, target_os = "linux", target_arch = "x86_64"))]
static ADB_BINARY: &[u8] = include_bytes!("../../../src-tauri/binaries/linux/adb");

#[cfg(all(has_embedded_adb, target_os = "linux", target_arch = "aarch64"))]
static ADB_BINARY: &[u8] = include_bytes!("../../../src-tauri/binaries/linux-arm64/adb");

#[cfg(all(has_embedded_adb, target_os = "macos"))]
static ADB_BINARY: &[u8] = include_bytes!("../../../src-tauri/binaries/macos/adb");

#[cfg(has_embedded_adb)]
fn embedded_bytes_hash(parts: &[&[u8]]) -> u64 {
    let mut hash = 0xcbf29ce484222325_u64;
    for part in parts {
        for byte in *part {
            hash ^= u64::from(*byte);
            hash = hash.wrapping_mul(0x100000001b3);
        }
    }
    hash
}

#[cfg(has_embedded_adb)]
fn write_embedded_file_if_needed(path: &Path, bytes: &[u8], label: &str) {
    use std::io::Write;
    let installed = || {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if !fs::metadata(path).is_ok_and(|m| m.permissions().mode() & 0o100 != 0) {
                return false;
            }
        }
        matches!(fs::read(path), Ok(existing) if existing == bytes)
    };
    if installed() {
        return;
    }
    let result = (|| -> std::io::Result<()> {
        let mut temp =
            tempfile::NamedTempFile::new_in(path.parent().expect("ADB cache directory"))?;
        temp.write_all(bytes)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            temp.as_file()
                .set_permissions(fs::Permissions::from_mode(0o755))?;
        }
        temp.persist(path).map_err(|e| e.error)?;
        Ok(())
    })();
    if let Err(error) = result {
        // A concurrent instance may have already installed and started this binary.
        if !installed() {
            panic!("{label}: {error}");
        }
    }
}

/// 返回 adb 可执行文件的路径。
/// 内置二进制按内容缓存并保留原始签名；其它架构使用 PATH 中的 adb。
pub fn get_adb_path() -> &'static PathBuf {
    static ADB_PATH: OnceLock<PathBuf> = OnceLock::new();
    ADB_PATH.get_or_init(|| {
        #[cfg(has_embedded_adb)]
        {
            #[cfg(target_os = "windows")]
            let embedded_hash =
                embedded_bytes_hash(&[ADB_BINARY, ADB_WIN_API_DLL, ADB_WIN_USB_DLL]);
            #[cfg(not(target_os = "windows"))]
            let embedded_hash = embedded_bytes_hash(&[ADB_BINARY]);

            let dir = dirs::cache_dir()
                .unwrap_or_else(std::env::temp_dir)
                .join("DroidPilot")
                .join(format!("adb-{embedded_hash:016x}"));
            std::fs::create_dir_all(&dir).expect("创建内嵌 adb 目录失败");

            #[cfg(target_os = "windows")]
            let path = dir.join("adb.exe");
            #[cfg(not(target_os = "windows"))]
            let path = dir.join("adb");

            write_embedded_file_if_needed(&path, ADB_BINARY, "提取内嵌 adb 失败");

            #[cfg(target_os = "windows")]
            {
                write_embedded_file_if_needed(
                    &dir.join("AdbWinApi.dll"),
                    ADB_WIN_API_DLL,
                    "提取 AdbWinApi.dll 失败",
                );
                write_embedded_file_if_needed(
                    &dir.join("AdbWinUsbApi.dll"),
                    ADB_WIN_USB_DLL,
                    "提取 AdbWinUsbApi.dll 失败",
                );
            }

            path
        }
        #[cfg(not(has_embedded_adb))]
        {
            PathBuf::from("adb")
        }
    })
}

/// 创建一个预配置的 adb Command，Windows 上自动隐藏控制台窗口。
#[cfg(target_os = "windows")]
pub fn adb_command() -> Command {
    let mut cmd = Command::new(get_adb_path());
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x08000000;
    cmd.creation_flags(CREATE_NO_WINDOW);
    cmd
}

/// 创建一个预配置的 adb Command。
#[cfg(not(target_os = "windows"))]
pub fn adb_command() -> Command {
    Command::new(get_adb_path())
}

pub fn run_adb(args: &[&str]) -> Result<std::process::Output, String> {
    adb_command()
        .args(args)
        .output()
        .map_err(|err| format!("执行 adb 失败: {err}"))
}

pub fn adb_failure_message(output: &Output, fallback: &str) -> String {
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    if !stderr.is_empty() {
        return stderr;
    }

    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if !stdout.is_empty() {
        return stdout;
    }

    match output.status.code() {
        Some(code) => format!("{fallback}，退出码 {code}"),
        None => format!("{fallback}，状态 {}", output.status),
    }
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AdbDevice {
    pub serial: String,
    pub status: String,
    pub model: Option<String>,
    pub usb: bool,
}

pub fn list_devices() -> Result<Vec<AdbDevice>, String> {
    let output = run_adb(&["devices", "-l"])?;

    if !output.status.success() {
        return Err(adb_failure_message(&output, "获取设备列表失败"));
    }

    Ok(parse_device_roster(&String::from_utf8_lossy(
        &output.stdout,
    )))
}

fn parse_device_roster(stdout: &str) -> Vec<AdbDevice> {
    let mut devices = Vec::new();

    for line in stdout.lines().skip(1) {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }

        let mut segments = trimmed.split_whitespace();
        let serial = segments.next().unwrap_or_default();
        let status = segments.next().unwrap_or("unknown");

        if serial.is_empty() {
            continue;
        }

        let mut model = None;
        let mut usb = false;
        for field in segments {
            if let Some(value) = field.strip_prefix("model:") {
                model = Some(value.replace('_', " "));
            }
            usb |= field.starts_with("usb:");
        }
        devices.push(AdbDevice {
            serial: serial.to_string(),
            status: status.to_string(),
            model,
            usb,
        });
    }

    devices
}

pub fn capture_png(serial: &str) -> Result<Vec<u8>, String> {
    let serial_value = serial.trim();
    if serial_value.is_empty() {
        return Err("请先选择设备".to_string());
    }

    let output = adb_command()
        .args(["-s", serial_value, "exec-out", "screencap", "-p"])
        .output()
        .map_err(|err| format!("执行 adb 失败: {err}"))?;

    if !output.status.success() || !output.stdout.starts_with(b"\x89PNG\r\n\x1a\n") {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(if stderr.is_empty() {
            "设备截图失败".to_string()
        } else {
            stderr
        });
    }

    Ok(output.stdout)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(all(unix, has_embedded_adb))]
    #[test]
    fn restored_adb_cache_regains_execute_permission() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("adb");
        fs::write(&path, b"original").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        write_embedded_file_if_needed(&path, b"original", "test adb");
        assert_eq!(fs::read(&path).unwrap(), b"original");
        assert_ne!(fs::metadata(path).unwrap().permissions().mode() & 0o100, 0);
    }
    #[cfg(has_embedded_adb)]
    #[test]
    fn bundled_adb_runs_and_retains_its_original_bytes() {
        let output = run_adb(&["version"]).unwrap();
        assert!(output.status.success(), "{:?}", output.stderr);
        assert!(String::from_utf8_lossy(&output.stdout).contains("Android Debug Bridge"));
        assert!(fs::read(get_adb_path()).unwrap() == ADB_BINARY);
    }
    #[test]
    fn roster_keeps_transport_model_and_non_ready_devices() {
        let devices = parse_device_roster("List of devices attached\r\nUSB1 device usb:2-1 model:Pixel_8 transport_id:2\r\n10.0.0.2:5555 offline transport_id:3\nemulator-5554 unauthorized\n");
        assert_eq!(devices.len(), 3);
        assert_eq!(devices[0].model.as_deref(), Some("Pixel 8"));
        assert!(devices[0].usb);
        assert_eq!(devices[1].serial, "10.0.0.2:5555");
        assert!(!devices[1].usb);
        assert_eq!(devices[1].status, "offline");
        assert_eq!(devices[2].status, "unauthorized");
    }
}
