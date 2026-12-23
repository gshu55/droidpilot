use super::{LIMIT, Update};
use anyhow::{Context, Result, ensure};
use sha2::{Digest, Sha256};
use std::io::{Read, Write};

/// Only a complete download with a matching SHA-256 may become an installer.
pub struct VerifiedPackage {
    pub(super) path: tempfile::TempPath,
}

pub(super) fn receive(
    mut input: impl Read,
    update: &Update,
    mut progress: impl FnMut(u8),
) -> Result<VerifiedPackage> {
    let size = update.size;
    ensure!((1..=LIMIT).contains(&size), "安装程序大小无效");
    let cache = dirs::cache_dir()
        .context("无法定位更新缓存")?
        .join("DroidPilot")
        .join("updates");
    std::fs::create_dir_all(&cache)?;
    let mut file = tempfile::NamedTempFile::new_in(cache)?;
    let mut hash = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    let mut count = 0u64;
    let mut reported = 0;
    loop {
        let n = input.read(&mut buffer).context("下载中断，请重试")?;
        if n == 0 {
            break;
        }
        count += n as u64;
        ensure!(count <= size, "安装程序大小校验失败");
        hash.update(&buffer[..n]);
        file.write_all(&buffer[..n]).context("无法保存安装程序")?;
        let percent = (count * 100 / size) as u8;
        if percent != reported && percent < 100 {
            reported = percent;
            progress(percent);
        }
    }
    ensure!(count == size, "安装程序大小校验失败");
    ensure!(
        format!("{:x}", hash.finalize()) == update.sha256,
        "安装程序 SHA-256 校验失败"
    );
    file.as_file().sync_all()?;
    progress(100);
    Ok(VerifiedPackage {
        path: file.into_temp_path(),
    })
}

impl VerifiedPackage {
    pub fn install(self) -> Result<()> {
        ensure!(
            cfg!(all(windows, target_arch = "x86_64")),
            "当前平台不支持此安装程序"
        );
        let cache = self.path.parent().context("无法定位更新缓存")?;
        let lock = std::fs::File::options()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(cache.join("update.lock"))?;
        lock.try_lock().context("另一个 DroidPilot 正在安装更新")?;
        // NSIS outlives this process. Never execute a path supplied by the service.
        let setup = cache.join("DroidPilot-setup.exe");
        self.path
            .persist(&setup)
            .context("无法保存已校验的安装程序")?;
        let mut command = std::process::Command::new(setup);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW);
        }
        // NSIS /P still shows a progress window. /S installs silently and /R
        // starts the installed binary only after the installer succeeds.
        command
            .args(["/S", "/UPDATE", "/R", "/ARGS", super::RESTART_ARG])
            .spawn()
            .context("无法启动更新安装程序")?;
        Ok(())
    }
}
