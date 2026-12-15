use droidpilot_updater::{Check, Update};
use serde::Serialize;
use tauri::{ipc::Channel, AppHandle, State};
use tokio::sync::Mutex;

#[derive(Default)]
pub struct UpdateService {
    // Only Rust holds the validated CLM URL and installation target.
    pending: Mutex<Option<Update>>,
}

#[derive(Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum UpdateCheck {
    NoRelease,
    Current,
    Available {
        version: String,
        build: u32,
        notes: String,
        required: bool,
    },
}

#[derive(Clone, Serialize)]
pub struct UpdateProgress {
    phase: &'static str,
    percent: u8,
}

#[derive(Debug, Serialize)]
pub struct UpdateError {
    code: &'static str,
    detail: String,
}

impl UpdateError {
    fn new(code: &'static str, detail: impl ToString) -> Self {
        Self {
            code,
            detail: detail.to_string(),
        }
    }
}

#[tauri::command]
pub async fn app_update_check(
    service: State<'_, UpdateService>,
) -> Result<UpdateCheck, UpdateError> {
    let mut pending = service
        .pending
        .try_lock()
        .map_err(|_| UpdateError::new("busy", "Update in progress"))?;
    *pending = None;
    let check = tauri::async_runtime::spawn_blocking(droidpilot_updater::check)
        .await
        .map_err(|e| UpdateError::new("check", e))?
        .map_err(|e| UpdateError::new("check", e))?;
    let update = match check {
        Check::NoRelease => return Ok(UpdateCheck::NoRelease),
        Check::Current => return Ok(UpdateCheck::Current),
        Check::Available(update) => update,
    };
    let metadata = UpdateCheck::Available {
        version: update.version.clone(),
        build: update.build,
        notes: update.notes.clone(),
        required: update.required,
    };
    *pending = Some(update);
    Ok(metadata)
}

#[tauri::command]
pub async fn app_update_install(
    app: AppHandle,
    service: State<'_, UpdateService>,
    progress: Channel<UpdateProgress>,
) -> Result<(), UpdateError> {
    let mut pending = service
        .pending
        .try_lock()
        .map_err(|_| UpdateError::new("busy", "Update in progress"))?;
    let update = pending
        .clone()
        .ok_or_else(|| UpdateError::new("missing", "Check for updates first"))?;
    tauri::async_runtime::spawn_blocking(move || {
        let report = |phase, percent| {
            let _ = progress.send(UpdateProgress { phase, percent });
        };
        report("downloading", 0);
        let verified = update
            .download(|p| report("downloading", p))
            .map_err(|e| UpdateError::new("download", e))?;
        report("installing", 100);
        verified
            .install()
            .map_err(|e| UpdateError::new("install", e))
    })
    .await
    .map_err(|e| UpdateError::new("install", e))??;
    *pending = None;
    // The verified installer starts the next process.
    app.exit(0);
    Ok(())
}
