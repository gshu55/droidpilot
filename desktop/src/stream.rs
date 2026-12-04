use crate::preview::Preview;
use crate::{
    control::{self, Command, Playback},
    recording::{RecordingEvent, RecordingPort},
};
use async_channel::{Receiver, Sender};
use droidpilot_device::scrcpy::{self, ScrcpyRegistry, ScrcpyStartRequest};
use openh264::decoder::Decoder;
use std::{
    collections::HashMap,
    net::{Shutdown, TcpStream},
    path::PathBuf,
    sync::{Arc, Mutex},
    thread::{self, JoinHandle},
    time::Duration,
};

pub enum StreamEvent {
    FrameReady,
    Stopped(String),
}

#[derive(Default)]
struct Cancellation {
    closed: bool,
    video: Option<TcpStream>,
}

impl Cancellation {
    fn cancel(&mut self) {
        self.closed = true;
        if let Some(socket) = self.video.take() {
            let _ = socket.shutdown(Shutdown::Both);
        }
    }
}

pub struct Session {
    pub preview: Preview,
    control: Sender<Command>,
    clipboard: Receiver<String>,
    cancel: Arc<Mutex<Cancellation>>,
    recording: RecordingPort,
}

impl Session {
    pub fn request_copy(&self) -> Result<Receiver<String>, String> {
        // Autosync is off. Discard any reply to an earlier, expired request.
        while self.clipboard.try_recv().is_ok() {}
        if !self.send(scrcpy::COPY_SELECTION.to_vec()) {
            return Err("设备控制连接已结束".into());
        }
        Ok(self.clipboard.clone())
    }

    pub fn send(&self, packet: Vec<u8>) -> bool {
        self.control.try_send(Command::Manual(packet)).is_ok()
    }

    pub fn playback(&self) -> Playback {
        Playback::new(self.control.clone())
    }

    pub fn start_recording(
        &self,
        path: PathBuf,
        size: (u16, u16),
    ) -> anyhow::Result<Receiver<RecordingEvent>> {
        let done = self.recording.start(path, size)?;
        // Restart capture to obtain codec configuration and an immediate keyframe even on a static screen.
        if !self.send(vec![scrcpy::RESET_VIDEO]) {
            self.recording.stop();
            anyhow::bail!("设备控制连接已结束");
        }
        Ok(done)
    }

    pub fn stop_recording(&self) {
        self.recording.stop();
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.recording.stop();
        // The writer drains the final finger-up before waking the video reader.
        self.cancel.lock().unwrap().closed = true;
        self.control.close();
    }
}

#[derive(Default)]
pub struct Streams {
    workers: Vec<(Arc<Mutex<Cancellation>>, JoinHandle<()>)>,
    shaking: HashMap<String, JoinHandle<()>>,
}

impl Streams {
    pub fn shake(&mut self, serial: &str) -> Result<Receiver<Result<(), String>>, String> {
        if !droidpilot_device::sensors::supports_shake(serial) {
            return Err(droidpilot_device::sensors::PHYSICAL_SHAKE_HINT.into());
        }
        self.shaking.retain(|_, worker| !worker.is_finished());
        if self.shaking.contains_key(serial) {
            return Err("这台模拟器正在摇动".into());
        }
        let device = serial.to_owned();
        let (send, done) = async_channel::bounded(1);
        let worker = thread::Builder::new()
            .name("droidpilot-shake".into())
            .spawn(move || {
                let _ = send.try_send(droidpilot_device::sensors::shake(&device));
            })
            .map_err(|e| e.to_string())?;
        self.shaking.insert(serial.into(), worker);
        Ok(done)
    }

    pub fn open(&mut self, serial: String) -> (Session, Receiver<StreamEvent>) {
        self.workers.retain(|(_, worker)| !worker.is_finished());
        let (events, receiver) = async_channel::bounded(1);
        let (control, input) = async_channel::unbounded();
        let (clipboard_out, clipboard) = async_channel::bounded(1);
        let cancel = Arc::new(Mutex::new(Cancellation::default()));
        let worker_cancel = cancel.clone();
        let recording = RecordingPort::default();
        let preview = Preview::new(events.clone());
        let worker_preview = preview.clone();
        let worker_recording = recording.clone();
        let worker = thread::spawn(move || {
            let result = stream_device(
                serial,
                &worker_cancel,
                input,
                &worker_preview,
                clipboard_out,
                &worker_recording,
            );
            if let Err(error) = result {
                let _ = events.force_send(StreamEvent::Stopped(error));
            }
            events.close();
            worker_recording.shutdown();
        });
        self.workers.push((cancel.clone(), worker));
        (
            Session {
                preview,
                control,
                clipboard,
                cancel,
                recording,
            },
            receiver,
        )
    }

    pub fn shutdown(&mut self) {
        for (cancel, _) in &self.workers {
            cancel.lock().unwrap().cancel();
        }
        for (_, worker) in self.workers.drain(..) {
            let _ = worker.join();
        }
        // Let an in-flight gesture restore the sensor even when its window was the last one.
        for (_, worker) in self.shaking.drain() {
            let _ = worker.join();
        }
    }
}

fn stream_device(
    serial: String,
    cancel: &Arc<Mutex<Cancellation>>,
    input: Receiver<Command>,
    preview: &Preview,
    clipboard: Sender<String>,
    recording: &RecordingPort,
) -> Result<(), String> {
    let registry = ScrcpyRegistry::default();
    let request = ScrcpyStartRequest {
        serial,
        // Let the device capture its whole display. Some vendor compositors crop
        // the top-left of the display when asked to encode a smaller surface.
        max_size: None,
        video_bit_rate: Some(4_000_000),
        max_fps: Some(30),
    };
    let info = scrcpy::start(&registry, request, false)?;
    let result = (|| {
        let (mut video, mut control) = scrcpy::attach(&registry, info.session_id)?;
        {
            let mut state = cancel.lock().unwrap();
            if state.closed {
                return Ok(());
            }
            state.video = Some(video.try_clone().map_err(|err| err.to_string())?);
        }
        control
            .set_write_timeout(Some(Duration::from_secs(2)))
            .map_err(|err| err.to_string())?;
        let writer_input = input.clone();
        let wake_reader = video.try_clone().map_err(|err| err.to_string())?;
        let mut incoming = control.try_clone().map_err(|err| err.to_string())?;
        let stop_control = control.try_clone().map_err(|err| err.to_string())?;
        let wake_video = video.try_clone().map_err(|err| err.to_string())?;
        let reader = thread::spawn(move || {
            loop {
                match scrcpy::read_device_message(&mut incoming) {
                    Ok(Some(text)) => {
                        let _ = clipboard.force_send(text);
                    }
                    Ok(None) => {}
                    Err(_) => {
                        let _ = wake_video.shutdown(Shutdown::Both);
                        break;
                    }
                }
            }
        });
        let writer = thread::spawn(move || -> Result<(), String> {
            let result = control::write_commands(writer_input, &mut control);
            let _ = wake_reader.shutdown(Shutdown::Both);
            result.map_err(|err| format!("设备控制连接已中断 · {err}"))
        });
        let result = decode_video(&mut video, preview, recording);
        input.close();
        let write_result = writer.join().map_err(|_| "控制线程已退出")?;
        let _ = stop_control.shutdown(Shutdown::Both);
        let _ = reader.join();
        write_result.and(result)
    })();
    scrcpy::stop(&registry, info.session_id);
    result
}

pub(super) fn decode_video(
    video: &mut impl std::io::Read,
    preview: &Preview,
    recording: &RecordingPort,
) -> Result<(), String> {
    let mut decoder = Decoder::new().map_err(|err| err.to_string())?;
    loop {
        let packet = scrcpy::read_video_packet(video)?;
        recording.packet(&packet);
        if packet.width.is_some() {
            // A new capture session starts on rotation, with fresh SPS/PPS.
            decoder = Decoder::new().map_err(|err| err.to_string())?;
            continue;
        }
        let Some(yuv) = decoder
            .decode(&packet.data)
            .map_err(|err| format!("视频解码失败 · {err}"))?
        else {
            continue;
        };
        preview.offer(&yuv)?;
    }
}

#[cfg(test)]
mod tests {
    use super::{StreamEvent, Streams};
    use std::{
        collections::HashSet,
        time::{Duration, Instant},
    };

    // Opt-in because this opens actual scrcpy sessions on the listed paired devices.
    #[test]
    #[ignore = "set DROIDPILOT_TEST_SERIALS to comma-separated authorized ADB serials"]
    fn live_device_streams() {
        let serials =
            std::env::var("DROIDPILOT_TEST_SERIALS").expect("set DROIDPILOT_TEST_SERIALS");
        let mut streams = Streams::default();
        let mut sessions = Vec::new();
        let mut seen = HashSet::new();
        for serial in serials.split(',').map(str::trim) {
            assert!(!serial.is_empty() && seen.insert(serial));
            let (session, events) = streams.open(serial.to_owned());
            sessions.push((serial, session, events));
        }
        for (serial, session, events) in &sessions {
            let deadline = Instant::now() + Duration::from_secs(45);
            loop {
                match events.try_recv() {
                    Ok(StreamEvent::FrameReady) => {
                        let picture = session
                            .preview
                            .read_latest()
                            .unwrap()
                            .unwrap()
                            .image
                            .unwrap();
                        let size = picture.size(0);
                        assert!(size.width.0 > 0 && size.height.0 > 0);
                        println!("{serial}: {} x {} decoded", size.width.0, size.height.0);
                        break;
                    }
                    Ok(StreamEvent::Stopped(error)) => panic!("{serial}: {error}"),
                    Err(async_channel::TryRecvError::Closed) => panic!("{serial}: stream closed"),
                    Err(_) if Instant::now() < deadline => {
                        std::thread::sleep(Duration::from_millis(25))
                    }
                    Err(_) => panic!("{serial}: timed out waiting for a frame"),
                }
            }
        }
        if std::env::var_os("DROIDPILOT_TEST_CLIPBOARD").is_some() {
            assert!(
                sessions.len() >= 2
                    && sessions
                        .iter()
                        .all(|(id, _, _)| id.starts_with("emulator-"))
            );
            let mut pending = Vec::new();
            for (serial, session, _) in &sessions {
                let text = format!("{serial} · 剪贴板 📋\nsecond line");
                session.send(droidpilot_device::scrcpy::serialize_clipboard(&text).unwrap());
            }
            for (serial, session, _) in &sessions {
                pending.push((serial, session.request_copy().unwrap()));
            }
            for (serial, reply) in pending {
                let deadline = Instant::now() + Duration::from_secs(5);
                let text = loop {
                    match reply.try_recv() {
                        Ok(text) => break text,
                        Err(async_channel::TryRecvError::Empty) if Instant::now() < deadline => {
                            std::thread::sleep(Duration::from_millis(15));
                        }
                        other => panic!("{serial}: missing device clipboard ({other:?})"),
                    }
                };
                assert_eq!(text, format!("{serial} · 剪贴板 📋\nsecond line"));
                println!("{serial}: clipboard round trip preserved Unicode and newline");
            }
        }
        drop(sessions);
        streams.shutdown();
    }
}
