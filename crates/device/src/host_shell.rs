use crate::get_adb_path;
use portable_pty::CommandBuilder;
use std::ffi::OsString;
#[cfg(windows)]
use std::path::Path;

#[cfg(target_os = "windows")]
fn find_windows_executable(name: &str) -> Option<String> {
    let candidate = Path::new(name);
    if candidate.is_absolute() && candidate.is_file() {
        return Some(name.to_string());
    }

    std::env::var_os("PATH").and_then(|paths| {
        std::env::split_paths(&paths)
            .map(|path| path.join(name))
            .find(|path| path.is_file())
            .map(|path| path.to_string_lossy().to_string())
    })
}

#[cfg(target_os = "windows")]
fn default_terminal_shell() -> (String, Vec<String>) {
    for shell in ["pwsh.exe", "powershell.exe"] {
        if let Some(path) = find_windows_executable(shell) {
            return (path, vec!["-NoLogo".to_string()]);
        }
    }

    let shell = std::env::var("COMSPEC").unwrap_or_else(|_| "cmd.exe".to_string());
    (shell, Vec::new())
}

#[cfg(target_os = "macos")]
fn default_terminal_shell() -> (String, Vec<String>) {
    let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/zsh".to_string());
    (shell, Vec::new())
}

#[cfg(all(unix, not(target_os = "macos")))]
fn default_terminal_shell() -> (String, Vec<String>) {
    let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".to_string());
    (shell, Vec::new())
}

fn add_adb_to_terminal_env(cmd: &mut CommandBuilder) {
    let adb_path = get_adb_path();
    cmd.env("ADBTOOLS_ADB_PATH", adb_path.as_os_str());

    let Some(parent) = adb_path
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
    else {
        return;
    };

    let separator = if cfg!(target_os = "windows") {
        ";"
    } else {
        ":"
    };
    let mut next_path = OsString::from(parent.as_os_str());
    if let Some(existing) = std::env::var_os("PATH").filter(|value| !value.is_empty()) {
        next_path.push(separator);
        next_path.push(existing);
    }
    cmd.env("PATH", next_path);
}

pub fn terminal_command(serial: Option<&str>) -> (String, CommandBuilder) {
    let (shell, args) = default_terminal_shell();
    let mut cmd = CommandBuilder::new(&shell);
    cmd.args(args);
    add_adb_to_terminal_env(&mut cmd);
    cmd.env(
        "ANDROID_SERIAL",
        serial
            .filter(|s| !s.is_empty())
            .unwrap_or("DroidPilot: no device selected"),
    );
    (shell, cmd)
}
