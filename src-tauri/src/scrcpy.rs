use base64::{engine::general_purpose, Engine as _};
pub use droidpilot_device::scrcpy::ScrcpyRegistry;
use droidpilot_device::scrcpy::{self as transport, *};
use serde::Serialize;
use std::{io::Write, net::TcpStream, thread, time::Duration};
use tauri::{AppHandle, Emitter, State};

#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct ScrcpyStatusPayload {
    session_id: u64,
    status: String,
    message: String,
}

#[derive(Debug, Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct ScrcpyFramePayload {
    session_id: u64,
    pts: u64,
    key_frame: bool,
    config: bool,
    data: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    width: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    height: Option<u32>,
}

fn emit_status(app: &AppHandle, session_id: u64, status: &str, message: impl Into<String>) {
    let _ = app.emit_to(
        "main",
        "scrcpy://status",
        ScrcpyStatusPayload {
            session_id,
            status: status.to_string(),
            message: message.into(),
        },
    );
}

fn spawn_video_reader(
    app: AppHandle,
    registry: ScrcpyRegistry,
    session_id: u64,
    mut stream: TcpStream,
) {
    thread::spawn(move || {
        loop {
            let payload = match read_video_packet(&mut stream) {
                Ok(payload) => payload,
                Err(err) => {
                    emit_status(&app, session_id, "stopped", format!("视频流已结束: {err}"));
                    break;
                }
            };

            let payload = ScrcpyFramePayload {
                session_id,
                pts: payload.pts,
                key_frame: payload.key_frame,
                config: payload.config,
                data: general_purpose::STANDARD.encode(payload.data),
                width: payload.width,
                height: payload.height,
            };
            if app.emit_to("main", "scrcpy://frame", payload).is_err() {
                break;
            }
        }

        transport::stop(&registry, session_id);
    });
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct ScrcpyClipboardPayload {
    session_id: u64,
    text: String,
}

fn spawn_control_reader(app: AppHandle, session_id: u64, mut stream: TcpStream) {
    thread::spawn(move || loop {
        match read_device_message(&mut stream) {
            Ok(Some(text)) => {
                if app
                    .emit_to(
                        "main",
                        "scrcpy://clipboard",
                        ScrcpyClipboardPayload { session_id, text },
                    )
                    .is_err()
                {
                    break;
                }
            }
            Ok(None) => {}
            Err(error) => {
                emit_status(&app, session_id, "control-error", error);
                break;
            }
        }
    });
}

#[tauri::command]
pub async fn scrcpy_clipboard(
    registry: State<'_, ScrcpyRegistry>,
    session_id: u64,
    action: String,
) -> Result<(), String> {
    let registry = registry.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let payload = match action.as_str() {
            "copy" => COPY_SELECTION.to_vec(),
            "cut" => vec![8, 2],
            "paste" => serialize_clipboard(&crate::read_text_from_clipboard()?)?,
            _ => return Err("不支持的剪贴板操作".into()),
        };
        with_control_stream(&registry, session_id, |stream| {
            stream
                .write_all(&payload)
                .map_err(|err| format!("发送剪贴板操作失败: {err}"))
        })
    })
    .await
    .map_err(|err| format!("剪贴板任务失败: {err}"))?
}

#[tauri::command]
pub async fn start_scrcpy_mirror(
    registry: State<'_, ScrcpyRegistry>,
    request: ScrcpyStartRequest,
) -> Result<ScrcpyStartResult, String> {
    let registry = registry.inner().clone();
    tauri::async_runtime::spawn_blocking(move || transport::start(&registry, request, true))
        .await
        .map_err(|err| format!("scrcpy 启动任务失败: {err}"))?
}

#[tauri::command]
pub async fn attach_scrcpy_mirror(
    app: AppHandle,
    registry: State<'_, ScrcpyRegistry>,
    session_id: u64,
) -> Result<(), String> {
    let registry = registry.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let (video, control) = transport::attach(&registry, session_id)?;
        emit_status(&app, session_id, "running", "scrcpy server 已连接");
        spawn_control_reader(app.clone(), session_id, control);
        spawn_video_reader(app, registry, session_id, video);
        Ok(())
    })
    .await
    .map_err(|err| format!("scrcpy 接入任务失败: {err}"))?
}

#[tauri::command]
pub async fn stop_scrcpy_mirror(
    registry: State<'_, ScrcpyRegistry>,
    session_id: u64,
) -> Result<(), String> {
    let registry = registry.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        transport::stop(&registry, session_id);
        Ok(())
    })
    .await
    .map_err(|err| format!("scrcpy 停止任务失败: {err}"))?
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScrcpyTouchRequest {
    session_id: u64,
    #[serde(flatten)]
    touch: Touch,
}

#[tauri::command]
pub async fn scrcpy_touch(
    registry: State<'_, ScrcpyRegistry>,
    request: ScrcpyTouchRequest,
) -> Result<(), String> {
    let registry = registry.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let session_id = request.session_id;
        let payload = serialize_touch(request.touch)?;
        with_control_stream(&registry, session_id, |stream| {
            stream
                .write_all(&payload)
                .map_err(|err| format!("发送触控事件失败: {err}"))
        })
    })
    .await
    .map_err(|err| format!("触控任务失败: {err}"))?
}

#[tauri::command]
pub async fn scrcpy_keyevent(
    registry: State<'_, ScrcpyRegistry>,
    session_id: u64,
    keycode: u32,
) -> Result<(), String> {
    let registry = registry.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let down = serialize_keycode(0, keycode);
        let up = serialize_keycode(1, keycode);
        with_control_stream(&registry, session_id, |stream| {
            stream
                .write_all(&down)
                .and_then(|_| {
                    thread::sleep(Duration::from_millis(16));
                    stream.write_all(&up)
                })
                .map_err(|err| format!("发送按键事件失败: {err}"))
        })
    })
    .await
    .map_err(|err| format!("按键任务失败: {err}"))?
}

#[tauri::command]
pub async fn scrcpy_text(
    registry: State<'_, ScrcpyRegistry>,
    session_id: u64,
    text: String,
) -> Result<(), String> {
    if text.is_empty() {
        return Ok(());
    }

    let registry = registry.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let payload = serialize_text(&text);
        with_control_stream(&registry, session_id, |stream| {
            stream
                .write_all(&payload)
                .map_err(|err| format!("发送文本输入失败: {err}"))
        })
    })
    .await
    .map_err(|err| format!("文本输入任务失败: {err}"))?
}
