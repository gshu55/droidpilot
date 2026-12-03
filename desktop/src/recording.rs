use anyhow::{Context, Result, anyhow, bail, ensure};
use async_channel::{Receiver, Sender, TrySendError, WeakSender};
use droidpilot_device::scrcpy::VideoPacket;
use mp4::{AvcConfig, FourCC, Mp4Config, Mp4Sample, Mp4Writer, TrackConfig};
use std::{
    fs,
    io::BufWriter,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock},
    thread::{self, JoinHandle},
    time::Instant,
};
use tempfile::NamedTempFile;

pub struct SavedRecording {
    pub paths: Vec<PathBuf>,
    pub disk_too_slow: bool,
}

pub enum RecordingEvent {
    SlowDisk,
    Finished(Result<SavedRecording, String>),
}
type FramePacket = (VideoPacket, Instant);

#[derive(Clone, Copy)]
struct End {
    at: Instant,
    disk_too_slow: bool,
}

struct Input {
    sender: Sender<FramePacket>,
    stopped: Arc<OnceLock<End>>,
    report: WeakSender<RecordingEvent>,
}

impl Drop for Input {
    fn drop(&mut self) {
        self.stopped.get_or_init(|| End {
            at: Instant::now(),
            disk_too_slow: false,
        });
        self.sender.close();
    }
}

#[derive(Default)]
struct State {
    input: Option<Input>,
    writer: Option<JoinHandle<()>>,
    closed: bool,
}

/// One port per live video stream. The bounded channel keeps disk I/O off the UI thread.
#[derive(Clone, Default)]
pub struct RecordingPort(Arc<Mutex<State>>);

impl RecordingPort {
    pub fn start(&self, path: PathBuf, size: (u16, u16)) -> Result<Receiver<RecordingEvent>> {
        let mut state = self.0.lock().unwrap();
        ensure!(!state.closed, "投屏连接已结束");
        ensure!(
            !state
                .writer
                .as_ref()
                .is_some_and(|task| !task.is_finished()),
            "上一段录屏仍在保存"
        );
        let (sender, packets) = async_channel::bounded(12);
        let (report, done) = async_channel::bounded(2);
        let notices = report.downgrade();
        let stopped = Arc::new(OnceLock::new());
        let end = stopped.clone();
        let writer = thread::Builder::new()
            .name("droidpilot-recording".into())
            .spawn(move || {
                let result =
                    write_recording(path, size, packets, &end).map_err(|e| format!("{e:#}"));
                let _ = report.try_send(RecordingEvent::Finished(result));
            })?;
        state.writer = Some(writer);
        state.input = Some(Input {
            sender,
            stopped,
            report: notices,
        });
        Ok(done)
    }

    pub fn packet(&self, packet: &VideoPacket) {
        let mut state = self.0.lock().unwrap();
        let Some(input) = &state.input else { return };
        let at = Instant::now();
        match input.sender.try_send((packet.clone(), at)) {
            Ok(()) => {}
            Err(TrySendError::Full(_)) => {
                let _ = input.stopped.set(End {
                    at,
                    disk_too_slow: true,
                });
                if let Some(report) = input.report.upgrade() {
                    let _ = report.try_send(RecordingEvent::SlowDisk);
                }
                state.input.take();
            }
            Err(TrySendError::Closed(_)) => {
                state.input.take();
            }
        }
    }

    pub fn stop(&self) {
        self.0.lock().unwrap().input.take();
    }

    // Called on the video worker, including on disconnect and application shutdown.
    pub fn shutdown(&self) {
        let writer = {
            let mut state = self.0.lock().unwrap();
            state.closed = true;
            state.input.take();
            state.writer.take()
        };
        if let Some(writer) = writer {
            let _ = writer.join();
        }
    }
}

struct Sample {
    pts_ms: u64,
    arrival: Instant,
    mp4: Mp4Sample,
}

struct Segment {
    path: PathBuf,
    writer: Mp4Writer<BufWriter<NamedTempFile>>,
    pending: Option<Sample>,
}

impl Segment {
    fn new(path: PathBuf, avc: AvcConfig) -> Result<Self> {
        // mp4 uses the three profile bytes immediately after the SPS header.
        ensure!(
            (4..=65535).contains(&avc.seq_param_set.len())
                && (2..=65535).contains(&avc.pic_param_set.len()),
            "设备提供了无效的 H.264 编码参数"
        );
        let file = NamedTempFile::new_in(path.parent().context("缺少录屏目录")?)?;
        let config = Mp4Config {
            major_brand: FourCC::from(*b"isom"),
            minor_version: 512,
            compatible_brands: [*b"isom", *b"iso2", *b"avc1", *b"mp41"]
                .map(FourCC::from)
                .into(),
            timescale: 1000,
        };
        let mut writer = Mp4Writer::write_start(BufWriter::new(file), &config)?;
        writer.add_track(&TrackConfig {
            timescale: 1000,
            ..avc.into()
        })?;
        Ok(Self {
            path,
            writer,
            pending: None,
        })
    }

    fn flush_sample(&mut self, next_pts: Option<u64>, now: Instant) -> Result<()> {
        if let Some(mut frame) = self.pending.take() {
            let wall_time = now.saturating_duration_since(frame.arrival).as_millis() as u64;
            let elapsed = next_pts
                .and_then(|pts| pts.checked_sub(frame.pts_ms))
                .unwrap_or(wall_time);
            frame.mp4.duration = elapsed.clamp(1, u32::MAX.into()) as u32;
            self.writer.write_sample(1, &frame.mp4)?;
        }
        Ok(())
    }

    fn finish(mut self, now: Instant) -> Result<PathBuf> {
        self.flush_sample(None, now)?;
        self.writer.write_end()?;
        let file = self.writer.into_writer().into_inner()?;
        file.persist_noclobber(&self.path)
            .with_context(|| format!("不能保存录屏到 {}", self.path.display()))?;
        Ok(self.path)
    }
}

struct Movie {
    path: PathBuf,
    avc: AvcConfig,
    segment: Option<Segment>,
    saved: Vec<PathBuf>,
}

impl Movie {
    fn finish_segment(&mut self, now: Instant) -> Result<()> {
        if let Some(segment) = self.segment.take() {
            self.saved.push(segment.finish(now)?);
        }
        Ok(())
    }

    fn packet(&mut self, packet: &VideoPacket, arrival: Instant) -> Result<()> {
        if let (Some(w), Some(h)) = (packet.width, packet.height) {
            let size = (w.try_into()?, h.try_into()?);
            if size != (self.avc.width, self.avc.height) {
                self.finish_segment(arrival)?;
                self.avc = AvcConfig {
                    width: size.0,
                    height: size.1,
                    ..Default::default()
                };
            }
            return Ok(());
        }
        let mut bytes = Vec::with_capacity(packet.data.len());
        let mut has_picture = false;
        let mut sync = packet.key_frame;
        for annex_b in openh264::nal_units(&packet.data) {
            // nal_units includes the three-byte start code and may leave Annex B padding at the end.
            let payload = &annex_b[3..];
            let Some(end) = payload.iter().rposition(|byte| *byte != 0) else {
                continue;
            };
            let nal = &payload[..=end];
            let kind = nal[0] & 0x1f;
            if kind == 7 || kind == 8 {
                let old = if kind == 7 {
                    &self.avc.seq_param_set
                } else {
                    &self.avc.pic_param_set
                };
                if old != nal {
                    self.finish_segment(arrival)?;
                    if kind == 7 {
                        self.avc.seq_param_set = nal.to_vec();
                    } else {
                        self.avc.pic_param_set = nal.to_vec();
                    }
                }
            } else {
                has_picture |= (1..=5).contains(&kind);
                sync |= kind == 5;
                bytes.extend_from_slice(&(nal.len() as u32).to_be_bytes());
                bytes.extend_from_slice(nal);
            }
        }
        if !has_picture {
            return Ok(());
        }
        if self.segment.is_none() {
            if !sync || self.avc.seq_param_set.is_empty() || self.avc.pic_param_set.is_empty() {
                return Ok(());
            }
            let path = if self.saved.is_empty() {
                self.path.clone()
            } else {
                let stem = self
                    .path
                    .file_stem()
                    .context("录屏文件名无效")?
                    .to_string_lossy();
                self.path
                    .with_file_name(format!("{stem}-{:02}.mp4", self.saved.len() + 1))
            };
            self.segment = Some(Segment::new(path, self.avc.clone())?);
        }
        let segment = self.segment.as_mut().unwrap();
        let pts_ms = packet.pts / 1000;
        segment.flush_sample(Some(pts_ms), arrival)?;
        segment.pending = Some(Sample {
            pts_ms,
            arrival,
            mp4: Mp4Sample {
                start_time: 0,
                duration: 0,
                rendering_offset: 0,
                is_sync: sync,
                bytes: bytes.into(),
            },
        });
        Ok(())
    }
}

fn write_recording(
    path: PathBuf,
    (width, height): (u16, u16),
    packets: Receiver<FramePacket>,
    stopped: &OnceLock<End>,
) -> Result<SavedRecording> {
    let dir = path.parent().context("缺少录屏目录")?;
    fs::create_dir_all(dir).with_context(|| format!("无法创建录屏目录 {}", dir.display()))?;
    let mut movie = Movie {
        path,
        avc: AvcConfig {
            width,
            height,
            ..Default::default()
        },
        segment: None,
        saved: Vec::new(),
    };
    let result = (|| -> Result<()> {
        while let Ok((packet, arrival)) = packets.recv_blocking() {
            movie.packet(&packet, arrival)?;
        }
        movie.finish_segment(stopped.get().map_or_else(Instant::now, |end| end.at))
    })();
    let disk_too_slow = stopped.get().is_some_and(|end| end.disk_too_slow);
    if let Err(e) = result {
        if let Some(path) = movie.saved.last() {
            return Err(anyhow!(
                "{e:#} · 已保存 {} 段，最后一段位于 {}",
                movie.saved.len(),
                path.display()
            ));
        }
        return Err(e);
    }
    if movie.saved.is_empty() {
        if disk_too_slow {
            bail!("写盘速度不足，收到首个可保存的关键帧前录屏已停止");
        }
        bail!("录屏结束前没有收到可用的关键帧");
    }
    Ok(SavedRecording {
        paths: movie.saved,
        disk_too_slow,
    })
}

pub fn capture_path(dir: &Path, serial: &str, extension: &str) -> PathBuf {
    use std::time::{SystemTime, UNIX_EPOCH};
    let safe: String = serial
        .chars()
        .take(80)
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    dir.join(format!("DroidPilot-{safe}-{stamp}.{extension}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use openh264::{encoder::Encoder, formats::YUVBuffer};
    use std::{fs::File, time::Duration};

    #[test]
    fn still_picture_keeps_its_duration_and_recordings_never_replace_an_existing_file() -> Result<()>
    {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("static.mp4");
        let start = Instant::now();
        let first = Encoder::new()?.encode(&YUVBuffer::new(64, 48))?.to_vec();
        let picture = VideoPacket {
            pts: 8_000_000,
            key_frame: true,
            config: false,
            data: first,
            width: None,
            height: None,
        };
        let record = || {
            let (send, packets) = async_channel::bounded(1);
            send.send_blocking((picture.clone(), start)).unwrap();
            send.close();
            let stop = OnceLock::from(End {
                at: start + Duration::from_millis(2400),
                disk_too_slow: false,
            });
            write_recording(path.clone(), (64, 48), packets, &stop)
        };
        assert_eq!(record()?.paths, vec![path.clone()]);
        let original = fs::read(&path)?;
        let movie = mp4::read_mp4(File::open(&path)?)?;
        assert_eq!(movie.duration(), Duration::from_millis(2400));
        assert_eq!(movie.tracks()[&1].sample_count(), 1);
        assert!(record().is_err());
        assert_eq!(fs::read(path)?, original);
        assert_eq!(fs::read_dir(dir.path())?.count(), 1);
        Ok(())
    }

    #[test]
    fn stop_before_first_keyframe_leaves_no_empty_video() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let port = RecordingPort::default();
        let done = port.start(dir.path().join("early.mp4"), (64, 48))?;
        port.stop();
        port.shutdown();
        assert!(matches!(
            done.recv_blocking()?,
            RecordingEvent::Finished(Err(_))
        ));
        assert_eq!(fs::read_dir(dir.path())?.count(), 0);
        Ok(())
    }

    #[test]
    fn a_stalled_disk_finishes_the_decodable_prefix_and_preview_keeps_rotating() -> Result<()> {
        use crate::{
            preview::Preview,
            stream::{StreamEvent, decode_video},
        };
        use std::{io::Cursor, sync::mpsc};
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("slow.mp4");
        let (sender, packets) = async_channel::bounded(12);
        let stopped = Arc::new(OnceLock::new());
        let port = RecordingPort::default();
        let (report, status) = async_channel::bounded(2);
        port.0.lock().unwrap().input = Some(Input {
            sender,
            stopped: stopped.clone(),
            report: report.downgrade(),
        });
        let mut wire = Vec::new();
        // Leave the disk reader parked. Rotation #1 fits in the recording queue,
        // rotation #2 is visible only in preview, after the recording has stopped.
        for (width, height, count) in [(64, 48, 2), (48, 64, 15), (80, 48, 2)] {
            wire.extend_from_slice(&0x8000_0000u32.to_be_bytes());
            wire.extend_from_slice(&(width as u32).to_be_bytes());
            wire.extend_from_slice(&(height as u32).to_be_bytes());
            let key = Encoder::new()?
                .encode(&YUVBuffer::new(width, height))?
                .to_vec();
            for i in 0..count {
                wire.extend_from_slice(&((1u64 << 61) | (i * 33_000)).to_be_bytes());
                wire.extend_from_slice(&(key.len() as u32).to_be_bytes());
                wire.extend_from_slice(&key);
            }
        }
        let (events, ready) = async_channel::bounded(1);
        let preview = Preview::new(events);
        let decoded = preview.clone();
        let (tx, done) = mpsc::channel();
        let worker = thread::spawn(move || {
            let result = decode_video(&mut Cursor::new(wire), &decoded, &port);
            tx.send(result).ok();
            port.shutdown();
        });
        // On a blocking regression, unwinding drops the receiver and frees the writer.
        let eof = done.recv_timeout(Duration::from_secs(4))?.unwrap_err();
        assert!(eof.contains("读取视频包头"));
        assert!(matches!(status.try_recv()?, RecordingEvent::SlowDisk));
        assert!(status.is_empty());
        assert!(matches!(ready.try_recv()?, StreamEvent::FrameReady));
        let frame = preview.read_latest().unwrap().unwrap();
        assert_eq!(frame.size, (80, 48));
        assert!(frame.image.is_some());
        worker.join().unwrap();
        let saved = write_recording(path.clone(), (64, 48), packets, &stopped)?;
        assert!(saved.disk_too_slow);
        assert_eq!(
            saved.paths,
            [path.clone(), path.with_file_name("slow-02.mp4")]
        );
        let counts: Vec<_> = saved
            .paths
            .iter()
            .map(|p| {
                let movie = mp4::read_mp4(File::open(p).unwrap()).unwrap();
                let track = &movie.tracks()[&1];
                (track.width(), track.height(), track.sample_count())
            })
            .collect();
        assert_eq!(counts, [(64, 48, 2), (48, 64, 8)]);
        Ok(())
    }
}
