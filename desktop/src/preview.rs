use crate::{automation::FrameSize, stream::StreamEvent};
use async_channel::Sender;
use gpui::RenderImage;
use image::{Frame, RgbaImage};
use openh264::formats::YUVSource;
use std::sync::{Arc, Mutex};
use yuv::{YuvPlanarImage, YuvRange, YuvStandardMatrix, yuv420_to_bgra};

#[derive(Default)]
struct Planes {
    y: Vec<u8>,
    u: Vec<u8>,
    v: Vec<u8>,
    strides: (usize, usize, usize),
}

impl Planes {
    fn copy_from(&mut self, frame: &impl YUVSource) {
        self.strides = frame.strides();
        for (buffer, plane) in [
            (&mut self.y, frame.y()),
            (&mut self.u, frame.u()),
            (&mut self.v, frame.v()),
        ] {
            buffer.clear();
            buffer.extend_from_slice(plane);
        }
    }

    fn bgra(&self, size: FrameSize) -> Result<RgbaImage, String> {
        let (width, height) = (u32::from(size.0), u32::from(size.1));
        let planar = YuvPlanarImage {
            y_plane: &self.y,
            y_stride: self.strides.0 as u32,
            u_plane: &self.u,
            u_stride: self.strides.1 as u32,
            v_plane: &self.v,
            v_stride: self.strides.2 as u32,
            width,
            height,
        };
        // GPUI stores BGRA bytes, including in image::Frame's RGBA-typed buffer.
        let mut pixels = RgbaImage::new(width, height);
        yuv420_to_bgra(
            &planar,
            pixels.as_mut(),
            width * 4,
            YuvRange::Limited,
            YuvStandardMatrix::Bt601,
        )
        .map_err(|e| format!("画面颜色转换失败 · {e}"))?;
        Ok(pixels)
    }
}

struct State {
    visible: bool,
    size: Option<FrameSize>,
    latest: Option<Planes>,
    spare: Option<Planes>,
}

#[derive(Clone)]
pub struct Preview {
    state: Arc<Mutex<State>>,
    events: Sender<StreamEvent>,
}

pub struct PreviewFrame {
    pub size: FrameSize,
    pub image: Option<Arc<RenderImage>>,
}

impl Preview {
    pub fn new(events: Sender<StreamEvent>) -> Self {
        Self {
            events,
            state: Arc::new(Mutex::new(State {
                visible: true,
                size: None,
                latest: None,
                spare: None,
            })),
        }
    }

    pub fn set_visible(&self, visible: bool) {
        let mut state = self.state.lock().unwrap();
        if visible && !state.visible && state.latest.is_some() {
            let _ = self.events.try_send(StreamEvent::FrameReady);
        }
        state.visible = visible;
    }

    pub fn offer(&self, frame: &impl YUVSource) -> Result<(), String> {
        let (w, h) = frame.dimensions();
        let size = (u16::try_from(w), u16::try_from(h));
        let (Ok(w), Ok(h)) = size else {
            return Err("设备画面尺寸超出范围".into());
        };
        let mut state = self.state.lock().unwrap();
        let changed = state.size.replace((w, h)) != Some((w, h));
        // Coalesce frames before expanding to four bytes per pixel. Keep native YUV even
        // while hidden so restoring a static screen never needs another device packet.
        let mut latest = state
            .latest
            .take()
            .or_else(|| state.spare.take())
            .unwrap_or_default();
        latest.copy_from(frame);
        state.latest = Some(latest);
        if state.visible || changed {
            let _ = self.events.try_send(StreamEvent::FrameReady);
        }
        Ok(())
    }

    // There is one consumer per device, so converted frames stay ordered.
    pub fn read_latest(&self) -> Result<Option<PreviewFrame>, String> {
        let (size, planes) = {
            let mut state = self.state.lock().unwrap();
            let Some(size) = state.size else {
                return Ok(None);
            };
            if !state.visible {
                return Ok(Some(PreviewFrame { size, image: None }));
            }
            let Some(planes) = state.latest.take() else {
                return Ok(None);
            };
            (size, planes)
        };
        let pixels = planes.bgra(size)?;
        self.state.lock().unwrap().spare = Some(planes);
        Ok(Some(PreviewFrame {
            size,
            image: Some(Arc::new(RenderImage::new([Frame::new(pixels)]))),
        }))
    }
}

#[cfg(test)]
#[path = "preview_tests.rs"]
mod tests;
