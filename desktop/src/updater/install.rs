use super::RESTART_ARG;
use anyhow::{Context, Result, ensure};
use std::{path::Path, process::Command};

#[cfg(windows)]
pub(super) fn platform(exe: &Path) -> Result<&'static str> {
    ensure!(cfg!(target_arch = "x86_64"), "此架构暂无 Windows 更新包");
    let installed = exe
        .file_name()
        .is_some_and(|n| n.eq_ignore_ascii_case("droidpilot.exe"))
        && exe.with_file_name("uninstall.exe").is_file();
    Ok(if installed {
        "windows-x86_64"
    } else {
        "windows-x86_64-portable"
    })
}

#[cfg(target_os = "linux")]
pub(super) fn platform(_: &Path) -> Result<&'static str> {
    match std::env::consts::ARCH {
        "x86_64" => Ok("linux-x86_64"),
        "aarch64" => Ok("linux-aarch64"),
        _ => anyhow::bail!("此架构暂无 Linux 更新包"),
    }
}

#[cfg(target_os = "macos")]
pub(super) fn platform(_: &Path) -> Result<&'static str> {
    ensure!(cfg!(target_arch = "aarch64"), "此架构暂无 macOS 更新包");
    Ok("darwin-aarch64")
}

#[cfg(windows)]
pub(super) fn apply(exe: &Path, package: &Path, platform: &str) -> Result<()> {
    use std::{fs, os::windows::process::CommandExt};
    use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;
    if platform == "windows-x86_64-portable" {
        // Finish the potentially failing copy before moving the running executable.
        let parent = exe.parent().context("无法定位便携版目录")?;
        let mut next = tempfile::NamedTempFile::new_in(parent).context("无法写入便携版目录")?;
        std::io::copy(&mut fs::File::open(package)?, next.as_file_mut())?;
        next.as_file().sync_all()?;
        let old = tempfile::Builder::new()
            .prefix(".droidpilot-previous-")
            .suffix(".exe")
            .tempfile_in(parent)?
            .into_temp_path();
        fs::rename(exe, &old).context("无法替换正在使用的便携版")?;
        let replaced = next
            .persist(exe)
            .map(drop)
            .map_err(std::io::Error::from)
            .and_then(|()| {
                Command::new(exe)
                    .arg(RESTART_ARG)
                    .creation_flags(CREATE_NO_WINDOW)
                    .spawn()
            });
        if let Err(error) = replaced {
            if fs::rename(&old, exe).is_err() {
                let path = old.keep()?;
                anyhow::bail!("无法恢复原路径，原程序保存在 {}", path.display());
            }
            return Err(error).context("启动更新失败，已恢复原便携版");
        }
        // The old image is still mapped until the GPUI windows have shut down.
        let _ = self_replace::self_delete_at(&old);
    } else {
        // NSIS outlives this process. Keep one complete installer in the user's cache.
        let cache = dirs::cache_dir()
            .context("无法定位更新缓存")?
            .join("DroidPilot")
            .join("updates");
        fs::create_dir_all(&cache)?;
        let mut file = tempfile::NamedTempFile::new_in(&cache)?;
        std::io::copy(&mut fs::File::open(package)?, file.as_file_mut())?;
        let setup = cache.join("DroidPilot-setup.exe");
        drop(file.persist(&setup)?);
        Command::new(setup)
            .args(["/P", "/UPDATE", "/R", "/ARGS", RESTART_ARG])
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .context("无法启动更新安装程序")?;
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn install_deb(package: &Path) -> Result<()> {
    let apt = "/usr/bin/apt-get";
    let mut command = if rustix::process::geteuid().is_root() {
        Command::new(apt)
    } else {
        let mut authorize = Command::new("/usr/bin/pkexec");
        authorize.arg("--disable-internal-agent").arg(apt);
        authorize
    };
    let status = command
        .args(["-y", "--no-remove", "install"])
        .arg(package)
        .stdin(std::process::Stdio::null())
        .status()
        .context("无法启动系统软件包安装程序")?;
    ensure!(
        status.success(),
        "系统未完成安装，请检查安装授权和软件包管理器"
    );
    Ok(())
}

#[cfg(target_os = "linux")]
pub(super) fn apply(_: &Path, package: &Path, _: &str) -> Result<()> {
    install_deb(package)?;
    Command::new("/usr/bin/droidpilot-desktop")
        .arg(RESTART_ARG)
        .spawn()
        .context("已安装更新，请重新打开 DroidPilot")?;
    Ok(())
}

#[cfg(target_os = "macos")]
fn replace_bundle(bundle: &Path, package: &Path) -> Result<()> {
    use rustix::fs::{CWD, RenameFlags, renameat_with};
    let parent = bundle.parent().context("无法定位应用目录")?;
    let dir = tempfile::Builder::new()
        .prefix(".droidpilot-update-")
        .tempdir_in(parent);
    let (stage, needs_authorization) = match dir {
        Ok(dir) => (dir, false),
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => (tempfile::tempdir()?, true),
        Err(e) => return Err(e).context("请将 DroidPilot 移至可安装更新的应用程序目录"),
    };
    ensure!(
        Command::new("/usr/bin/ditto")
            .args(["-x", "-k"])
            .arg(package)
            .arg(stage.path())
            .status()?
            .success(),
        "无法解压更新包"
    );
    let unpacked = stage.path().join("DroidPilot.app");
    ensure!(
        unpacked.join("Contents/MacOS/droidpilot-desktop").is_file()
            && Command::new("/usr/bin/codesign")
                .args(["--verify", "--strict"])
                .arg(&unpacked)
                .status()?
                .success(),
        "macOS 应用签名校验失败"
    );
    if needs_authorization {
        // Finder handles protected Applications folders and presents the system authorization UI.
        let source = stage
            .path()
            .join(bundle.file_name().context("无法定位应用名称")?);
        if unpacked != source {
            std::fs::rename(unpacked, &source)?;
        }
        let script = "on run argv\nset src to POSIX file (item 1 of argv) as alias\nset dst to POSIX file (item 2 of argv) as alias\ntell application \"Finder\" to duplicate src to dst with replacing\nend run";
        ensure!(
            Command::new("/usr/bin/osascript")
                .args(["-e", script])
                .arg(source)
                .arg(parent)
                .status()?
                .success(),
            "系统未完成安装，请检查应用程序目录的访问权限"
        );
    } else {
        renameat_with(CWD, &unpacked, CWD, bundle, RenameFlags::EXCHANGE)
            .context("无法替换应用程序，请检查安装目录的写入权限")?;
    }
    Ok(())
}

#[cfg(target_os = "macos")]
pub(super) fn apply(exe: &Path, package: &Path, _: &str) -> Result<()> {
    let bundle = exe
        .ancestors()
        .nth(3)
        .filter(|p| p.extension().is_some_and(|e| e == "app"))
        .context("请先将 DroidPilot.app 放入应用程序目录，再检查更新")?;
    ensure!(
        !bundle
            .components()
            .any(|c| c.as_os_str() == "AppTranslocation"),
        "请先将 DroidPilot.app 移至应用程序目录"
    );
    replace_bundle(bundle, package)?;
    ensure!(
        Command::new("/usr/bin/open")
            .arg("-n")
            .arg(bundle)
            .args(["--args", RESTART_ARG])
            .status()?
            .success(),
        "已安装更新，请重新打开 DroidPilot"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "runs as root on a disposable native release runner"]
    fn install_packaged_update() {
        let package = std::env::var_os("DROIDPILOT_TEST_PACKAGE").unwrap();
        install_deb(Path::new(&package)).unwrap();
    }

    #[cfg(target_os = "macos")]
    #[test]
    #[ignore = "requires the packaged macOS application"]
    fn install_packaged_update() {
        let dir = tempfile::tempdir().unwrap();
        let bundle = dir.path().join("DroidPilot 测试.app");
        std::fs::create_dir(&bundle).unwrap();
        std::fs::write(bundle.join("old"), "previous version").unwrap();
        let package = std::env::var_os("DROIDPILOT_TEST_PACKAGE").unwrap();
        replace_bundle(&bundle, Path::new(&package)).unwrap();
        assert!(bundle.join("Contents/MacOS/droidpilot-desktop").is_file());
        assert!(!bundle.join("old").exists());
    }

    #[cfg(windows)]
    #[test]
    fn windows_selects_the_installer_only_in_an_installed_copy() {
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("droidpilot.exe");
        assert_eq!(platform(&exe).unwrap(), "windows-x86_64-portable");
        std::fs::write(dir.path().join("uninstall.exe"), []).unwrap();
        assert_eq!(platform(&exe).unwrap(), "windows-x86_64");
        assert_eq!(
            platform(&dir.path().join("重命名.exe")).unwrap(),
            "windows-x86_64-portable"
        );
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "child of the disposable portable update test"]
    fn replace_running_copy() {
        let exe = std::env::current_exe().unwrap();
        let package = std::env::var_os("DROIDPILOT_TEST_PACKAGE").unwrap();
        let result = apply(&exe, Path::new(&package), "windows-x86_64-portable");
        assert_eq!(
            result.is_err(),
            std::env::var_os("DROIDPILOT_TEST_EXPECT_ROLLBACK").is_some(),
            "{result:?}"
        );
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "installs and relaunches a disposable Windows GUI executable"]
    fn install_packaged_update() {
        use std::{fs, time::Duration};
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("便携版 DroidPilot.exe");
        let candidate = dir.path().join("candidate.exe");
        let marker = exe.with_extension("started");
        let child = || {
            let mut cmd = Command::new(&exe);
            cmd.args([
                "--exact",
                "--ignored",
                "updater::install::tests::replace_running_copy",
            ])
            .env("DROIDPILOT_TEST_PACKAGE", &candidate);
            cmd
        };
        let original = std::env::current_exe().unwrap();
        fs::copy(&original, &exe).unwrap();
        fs::write(&candidate, b"invalid executable").unwrap();
        assert!(
            child()
                .env("DROIDPILOT_TEST_EXPECT_ROLLBACK", "1")
                .status()
                .unwrap()
                .success()
        );
        assert_eq!(
            fs::metadata(&exe).unwrap().len(),
            fs::metadata(original).unwrap().len()
        );
        let source = dir.path().join("probe.rs");
        fs::write(&source, r#"#![windows_subsystem="windows"]
            fn main() {
                let exe = std::env::current_exe().unwrap();
                std::fs::write(exe.with_extension("started"), std::env::args().nth(1).unwrap()).unwrap();
            }"#).unwrap();
        assert!(
            Command::new("rustc")
                .arg(source)
                .arg("-o")
                .arg(&candidate)
                .status()
                .unwrap()
                .success()
        );
        assert!(child().status().unwrap().success());
        for _ in 0..100 {
            if marker.exists() {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        assert_eq!(fs::read_to_string(marker).unwrap(), RESTART_ARG);
        assert_eq!(fs::read(&exe).unwrap(), fs::read(&candidate).unwrap());
    }
}
