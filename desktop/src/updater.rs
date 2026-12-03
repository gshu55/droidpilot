use anyhow::{Context as _, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use gpui::{App, Context};
use minisign_verify::{PublicKey, Signature};
use reqwest::blocking::Client;
use semver::Version;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs::File,
    io::{Read, Write},
    time::Duration,
};

use crate::feedback::Toasts;

mod install;
#[cfg(test)]
mod tests;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const RESTART_ARG: &str = "--droidpilot-updated";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Idle,
    Checking,
    Downloading(u8),
    Installing,
}

impl Phase {
    pub fn label(self) -> String {
        match self {
            Self::Idle => "检查更新".into(),
            Self::Checking => "正在检查…".into(),
            Self::Downloading(percent) => format!("正在下载 {percent}%"),
            Self::Installing => "正在安装…".into(),
        }
    }
}

pub struct Updater {
    pub phase: Phase,
    pub toasts: Toasts,
}

impl Updater {
    pub fn new(cx: &mut App) -> Self {
        Self {
            phase: Phase::Idle,
            toasts: Toasts::new(cx),
        }
    }

    pub fn start(&mut self, cx: &mut Context<Self>) {
        if self.phase != Phase::Idle {
            return;
        }
        self.phase = Phase::Checking;
        cx.notify();
        let (send, progress) = async_channel::unbounded();
        let job = cx.background_executor().spawn(async move {
            run(|phase| {
                let _ = send.try_send(phase);
            })
        });
        cx.spawn(async move |this, cx| {
            while let Ok(phase) = progress.recv().await {
                let _ = this.update(cx, |v, cx| {
                    v.phase = phase;
                    cx.notify();
                });
            }
            let result = job.await;
            let _ = this.update(cx, |v, cx| {
                match result {
                    Ok(true) => {
                        // The new process (or installer) has started. Close the old windows normally.
                        cx.defer(crate::tray::quit);
                        return;
                    }
                    Ok(false) => v.toasts.show(format!("已是最新版本 v{VERSION}"), cx),
                    Err(e) => v.toasts.show(format!("更新失败 · {e}"), cx),
                }
                v.phase = Phase::Idle;
                cx.notify();
            });
        })
        .detach();
    }
}

#[derive(Deserialize)]
struct Manifest {
    version: String,
    #[serde(default)]
    native: HashMap<String, Package>,
}

#[derive(Deserialize)]
struct Package {
    file: String,
    size: u64,
    sha256: String,
}

fn read_metadata(client: &Client, url: &str) -> Result<Vec<u8>> {
    const LIMIT: u64 = 1024 * 1024;
    let response = client
        .get(url)
        .timeout(Duration::from_secs(45))
        .send()?
        .error_for_status()?;
    let mut data = Vec::new();
    response.take(LIMIT + 1).read_to_end(&mut data)?;
    ensure!(data.len() as u64 <= LIMIT, "更新清单过大");
    Ok(data)
}

fn verify_manifest(data: &[u8], signature: &[u8], public_key: &str) -> Result<()> {
    let key = STANDARD.decode(public_key.trim())?;
    let signature = STANDARD.decode(std::str::from_utf8(signature)?.trim())?;
    let key = PublicKey::decode(std::str::from_utf8(&key)?)?;
    key.verify(
        data,
        &Signature::decode(std::str::from_utf8(&signature)?)?,
        false,
    )?;
    Ok(())
}

fn newer_version(remote: &str, current: &str) -> Result<bool> {
    let remote = Version::parse(remote).context("更新版本号无效")?;
    ensure!(
        remote.pre.is_empty() && remote.build.is_empty(),
        "更新源未返回正式版本"
    );
    Ok(remote > Version::parse(current)?)
}

fn run(mut notify: impl FnMut(Phase)) -> Result<bool> {
    let client = Client::builder()
        .user_agent(concat!("DroidPilot/", env!("CARGO_PKG_VERSION")))
        .https_only(true)
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(30 * 60))
        .build()?;
    let config: serde_json::Value =
        serde_json::from_str(include_str!("../../src-tauri/tauri.conf.json"))?;
    let settings = &config["plugins"]["updater"];
    let endpoint = settings["endpoints"][0].as_str().context("缺少更新地址")?;
    let releases = endpoint
        .strip_suffix("/latest/download/latest.json")
        .context("更新地址无效")?;
    let key = settings["pubkey"].as_str().context("缺少更新公钥")?;
    let exe = std::env::current_exe()?;
    let platform = install::platform(&exe)?;
    let Some(package) = prepare(&client, releases, VERSION, key, platform, &mut notify)? else {
        return Ok(false);
    };
    let cache = dirs::cache_dir()
        .context("无法定位更新缓存")?
        .join("DroidPilot");
    std::fs::create_dir_all(&cache)?;
    let lock = File::options()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(cache.join("update.lock"))?;
    lock.try_lock().context("另一个 DroidPilot 正在安装更新")?;
    notify(Phase::Installing);
    install::apply(&exe, &package, platform)?;
    Ok(true)
}

fn prepare(
    client: &Client,
    releases: &str,
    current: &str,
    key: &str,
    platform: &str,
    mut notify: impl FnMut(Phase),
) -> Result<Option<tempfile::TempPath>> {
    let data = read_metadata(client, &format!("{releases}/latest/download/latest.json"))
        .context("无法获取版本信息，请检查网络后重试")?;
    let manifest: Manifest = serde_json::from_slice(&data).context("无法读取更新清单")?;
    if !newer_version(&manifest.version, current)? {
        return Ok(None);
    }
    let release = format!("{releases}/download/v{}", manifest.version);
    let signature = read_metadata(client, &format!("{release}/latest.json.sig"))
        .context("无法获取更新签名，请稍后重试")?;
    verify_manifest(&data, &signature, key).context("更新清单签名校验失败")?;
    let package = manifest
        .native
        .get(platform)
        .context("此版本没有适用于当前系统的更新包")?;
    ensure!(
        !package.file.starts_with('.')
            && !package.file.is_empty()
            && package
                .file
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b)),
        "更新包名称无效"
    );
    ensure!(
        package.size > 0 && package.size <= 512 * 1024 * 1024,
        "更新包大小无效"
    );
    let mut staged = tempfile::Builder::new()
        .prefix("droidpilot-update-")
        .suffix(&package.file)
        .tempfile()?;
    notify(Phase::Downloading(0));
    let response = client
        .get(format!("{release}/{}", package.file))
        .send()
        .and_then(|r| r.error_for_status())
        .context("下载更新包失败，请检查网络后重试")?;
    download(response, staged.as_file_mut(), package, |p| {
        notify(Phase::Downloading(p))
    })?;
    Ok(Some(staged.into_temp_path()))
}

fn download(
    mut input: impl Read,
    output: &mut File,
    package: &Package,
    mut progress: impl FnMut(u8),
) -> Result<()> {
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
        ensure!(count <= package.size, "更新包大小校验失败");
        hash.update(&buffer[..n]);
        output
            .write_all(&buffer[..n])
            .context("无法保存更新包，请检查可用空间")?;
        let percent = (count * 100 / package.size) as u8;
        if percent != reported {
            reported = percent;
            progress(percent);
        }
    }
    ensure!(
        count == package.size && format!("{:x}", hash.finalize()) == package.sha256,
        "更新包完整性校验失败，请重试"
    );
    output.sync_all()?;
    Ok(())
}
