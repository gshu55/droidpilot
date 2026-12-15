//! The native and classic desktop clients use the same CLM check, download and verification logic.
use anyhow::{Context, Result, ensure};
use reqwest::{StatusCode, Url, blocking::Client, redirect::Policy};
use semver::Version;
use serde::Deserialize;
use std::{io::Read, sync::LazyLock, time::Duration};

mod package;
pub use package::VerifiedPackage;
#[cfg(test)]
mod tests;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const RESTART_ARG: &str = "--droidpilot-updated";
const ORIGIN: &str = "https://update.clm.show";
const LIMIT: u64 = 512 * 1024 * 1024;

#[derive(Deserialize)]
struct Settings {
    project: String,
    channel: String,
    build: u32,
    platform: String,
}

static SETTINGS: LazyLock<Settings> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../../../updates.json")).expect("invalid updates.json")
});

pub fn build() -> u32 {
    SETTINGS.build
}

#[derive(Deserialize)]
struct Response {
    project: String,
    platform: String,
    channel: String,
    current_version: String,
    current_build: u32,
    latest_version: Option<String>,
    latest_build: Option<u32>,
    has_update: bool,
    force_update: bool,
    reason: String,
    url: Option<String>,
    filename: Option<String>,
    notes: Option<String>,
    size: Option<u64>,
    sha256: Option<String>,
}

#[derive(Debug)]
pub enum Check {
    NoRelease,
    Current,
    Available(Update),
}

#[derive(Clone, Debug)]
pub struct Update {
    pub version: String,
    pub build: u32,
    pub required: bool,
    pub notes: String,
    url: Url,
    size: u64,
    sha256: String,
}

fn download_url(address: &str) -> Result<Url> {
    let url = Url::parse(address)?;
    ensure!(
        url.origin().ascii_serialization() == ORIGIN
            && url.username().is_empty()
            && url.password().is_none()
            && url.path().starts_with("/d/")
            && url.path().len() > 3
            && url.fragment().is_none(),
        "更新包地址无效"
    );
    Ok(url)
}

fn validate(data: Response, platform: &str, current: &str, build: u32) -> Result<Check> {
    ensure!(
        data.project == SETTINGS.project
            && data.channel == SETTINGS.channel
            && data.platform == platform
            && data.current_version == current
            && data.current_build == build,
        "更新响应与本机信息不匹配"
    );
    if !data.has_update {
        ensure!(!data.force_update && data.url.is_none(), "更新状态无效");
        return match data.reason.as_str() {
            "no_release" => Ok(Check::NoRelease),
            "up_to_date" | "client_newer" => Ok(Check::Current),
            _ => anyhow::bail!("无法确认更新状态"),
        };
    }
    let version = data.latest_version.context("缺少更新版本")?;
    let next = Version::parse(&version).context("更新版本号无效")?;
    let local = Version::parse(current)?;
    let next_build = data.latest_build.context("缺少构建号")?;
    ensure!(
        next.pre.is_empty()
            && next.build.is_empty()
            && (1..=i32::MAX as u32).contains(&next_build)
            && (next > local || next == local && next_build > build),
        "更新版本或构建号无效"
    );
    ensure!(
        match (data.reason.as_str(), data.force_update) {
            ("new_build", false) => next == local,
            ("new_version", false) => next > local,
            ("forced" | "below_min_version", true) => true,
            _ => false,
        },
        "更新策略无效"
    );
    ensure!(
        data.filename.as_deref() == Some(&format!("DroidPilot_{version}_x64-setup.exe")),
        "更新文件与 Windows x64 安装程序不匹配"
    );
    let size = data.size.context("缺少更新包大小")?;
    let sha256 = data.sha256.context("缺少更新包校验值")?;
    ensure!(
        (1..=LIMIT).contains(&size)
            && sha256.len() == 64
            && sha256
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()),
        "更新包大小或校验值无效"
    );
    Ok(Check::Available(Update {
        version,
        build: next_build,
        required: data.force_update,
        notes: data.notes.unwrap_or_default(),
        size,
        sha256,
        url: download_url(&data.url.context("缺少更新包地址")?)?,
    }))
}

fn client() -> Result<Client> {
    Ok(Client::builder()
        .user_agent(concat!("DroidPilot/", env!("CARGO_PKG_VERSION")))
        .https_only(true)
        .redirect(Policy::none())
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(30 * 60))
        .build()?)
}

fn query(
    client: &Client,
    origin: &str,
    platform: &str,
    version: &str,
    build: u32,
) -> Result<Check> {
    let url = format!(
        "{origin}/api/v1/check/{}/{platform}/{}",
        SETTINGS.project, SETTINGS.channel
    );
    let response = client
        .get(url)
        .query(&[("version", version), ("build", &build.to_string())])
        .timeout(Duration::from_secs(45))
        .send()
        .context("无法连接更新服务，请检查网络后重试")?;
    ensure!(
        response.status() == StatusCode::OK,
        "检查更新失败 · HTTP {}",
        response.status()
    );
    const MAX_METADATA: u64 = 64 * 1024;
    let mut bytes = Vec::new();
    response.take(MAX_METADATA + 1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 <= MAX_METADATA, "更新响应过大");
    validate(
        serde_json::from_slice(&bytes).context("无法读取更新信息")?,
        platform,
        version,
        build,
    )
}

/// Blocking I/O. Call only from a background worker.
pub fn check() -> Result<Check> {
    if !cfg!(all(windows, target_arch = "x86_64")) {
        return Ok(Check::NoRelease);
    }
    ensure!(SETTINGS.platform == "windows-x64", "更新平台配置无效");
    query(&client()?, ORIGIN, &SETTINGS.platform, VERSION, build())
}

impl Update {
    #[cfg(feature = "test-support")]
    pub fn test_offer(required: bool) -> Self {
        Self {
            version: "3.0.0".into(),
            build: 2,
            required,
            notes: "更新说明".into(),
            url: Url::parse("https://example.invalid/d/test").unwrap(),
            size: 1,
            sha256: "0".repeat(64),
        }
    }

    pub fn download(&self, progress: impl FnMut(u8)) -> Result<VerifiedPackage> {
        self.fetch(&client()?, progress)
    }

    fn fetch(&self, client: &Client, progress: impl FnMut(u8)) -> Result<VerifiedPackage> {
        let response = client
            .get(self.url.clone())
            .send()
            .context("下载更新包失败，请检查网络后重试")?;
        ensure!(
            response.status() == StatusCode::OK,
            "下载更新包失败 · HTTP {}",
            response.status()
        );
        if let Some(size) = response.content_length() {
            ensure!(size == self.size, "安装程序大小校验失败");
        }
        package::receive(response, self, progress)
    }
}
