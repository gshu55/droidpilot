use super::{Planes, Preview, PreviewFrame, StreamEvent};
use image::RgbaImage;
use openh264::{
    decoder::Decoder,
    encoder::Encoder,
    formats::{YUVBuffer, YUVSource},
};
use std::{
    hint::black_box,
    sync::Barrier,
    thread,
    time::{Duration, Instant},
};

fn solid(width: usize, height: usize, y: u8, u: u8, v: u8) -> YUVBuffer {
    let size = width * height;
    let mut bytes = vec![y; size];
    bytes.resize(size + size / 4, u);
    bytes.resize(size + size / 2, v);
    YUVBuffer::from_vec(bytes, width, height)
}

#[test]
fn hidden_preview_only_reports_size_and_restores_the_latest_static_picture() {
    let (events, ready) = async_channel::bounded(1);
    let preview = Preview::new(events);
    preview.set_visible(false);
    preview.offer(&solid(18, 4, 81, 90, 240)).unwrap();
    assert!(matches!(ready.try_recv(), Ok(StreamEvent::FrameReady)));
    assert!(matches!(
        preview.read_latest().unwrap(),
        Some(PreviewFrame {
            size: (18, 4),
            image: None
        })
    ));
    preview.offer(&solid(18, 4, 41, 240, 110)).unwrap();
    assert!(ready.is_empty());
    preview.offer(&solid(4, 18, 81, 90, 240)).unwrap();
    ready.try_recv().unwrap();
    assert!(matches!(
        preview.read_latest().unwrap(),
        Some(PreviewFrame {
            size: (4, 18),
            image: None
        })
    ));
    preview.offer(&solid(4, 18, 41, 240, 110)).unwrap();
    assert!(ready.is_empty());
    preview.set_visible(true);
    ready.try_recv().unwrap();
    let latest = preview.read_latest().unwrap().unwrap();
    assert_eq!(latest.size, (4, 18));
    let frame = latest.image.unwrap();
    for bgra in frame.as_bytes(0).unwrap().as_chunks::<4>().0 {
        assert!(bgra[0] >= 253 && bgra[1] <= 2 && bgra[2] <= 2 && bgra[3] == 255);
    }
    preview.offer(&solid(18, 4, 41, 240, 110)).unwrap();
    preview.offer(&solid(18, 4, 81, 90, 240)).unwrap();
    assert_eq!(ready.len(), 1);
    let frame = preview.read_latest().unwrap().unwrap().image.unwrap();
    for bgra in frame.as_bytes(0).unwrap().as_chunks::<4>().0 {
        assert!(bgra[0] <= 2 && bgra[1] <= 2 && bgra[2] >= 252 && bgra[3] == 255);
    }
}

#[test]
fn direct_bgra_matches_decoder_colors_with_padded_rows() {
    let (width, height) = (66, 50);
    let bytes = (0..(width * height * 3 / 2))
        .map(|n| (16 + n * 23 % 220) as u8)
        .collect();
    let encoded = Encoder::new()
        .unwrap()
        .encode(&YUVBuffer::from_vec(bytes, width, height))
        .unwrap()
        .to_vec();
    let mut decoder = Decoder::new().unwrap();
    let yuv = decoder.decode(&encoded).unwrap().unwrap();
    assert!(yuv.strides().0 > width);
    let mut before = vec![0; width * height * 4];
    yuv.write_rgba8(&mut before);
    let mut planes = Planes::default();
    planes.copy_from(&yuv);
    let after = planes.bgra((width as u16, height as u16)).unwrap();
    let (rgba_pixels, _) = before.as_chunks::<4>();
    let (bgra_pixels, _) = after.as_chunks::<4>();
    for (i, (rgba, bgra)) in rgba_pixels.iter().zip(bgra_pixels).enumerate() {
        let luma = yuv.y()[i / width * yuv.strides().0 + i % width];
        // A lossy codec can overshoot studio black. The SIMD converter clamps this
        // excursion before applying chroma; the decoder's reference clamps after it.
        let tolerance = 2 + (u16::from(16u8.saturating_sub(luma)) * 255).div_ceil(219) as u8;
        for (a, b) in [(rgba[0], bgra[2]), (rgba[1], bgra[1]), (rgba[2], bgra[0])] {
            assert!(a.abs_diff(b) <= tolerance, "Y={luma}, {rgba:?} vs {bgra:?}");
        }
        assert_eq!(bgra[3], 255);
    }
}

#[test]
#[ignore = "time the old and new preview paths on an idle host using --release --nocapture"]
fn measure_preview_conversion() {
    const FRAMES: u32 = 32;
    let encoded = Encoder::new()
        .unwrap()
        .encode(&solid(1280, 720, 115, 75, 162))
        .unwrap()
        .to_vec();
    let measure = |streams: usize, current: bool| {
        let sync = Barrier::new(streams + 1);
        thread::scope(|scope| {
            for _ in 0..streams {
                scope.spawn(|| {
                    let mut decoder = Decoder::new().unwrap();
                    let yuv = decoder.decode(&encoded).unwrap().unwrap();
                    let (events, ready) = async_channel::bounded(1);
                    let preview = Preview::new(events);
                    let render = || {
                        if current {
                            preview.offer(&yuv).unwrap();
                            ready.try_recv().unwrap();
                            black_box(preview.read_latest().unwrap().unwrap());
                        } else {
                            let mut rgba = RgbaImage::new(1280, 720);
                            yuv.write_rgba8(rgba.as_mut());
                            for pixel in rgba.pixels_mut() {
                                pixel.0.swap(0, 2);
                            }
                            black_box(gpui::RenderImage::new([image::Frame::new(rgba)]));
                        }
                    };
                    for _ in 0..4 {
                        render();
                    }
                    sync.wait();
                    for _ in 0..FRAMES {
                        render();
                    }
                    sync.wait();
                });
            }
            sync.wait();
            let start = Instant::now();
            sync.wait();
            start.elapsed() / FRAMES
        })
    };
    for streams in [1, 4] {
        let mut samples = [Vec::<Duration>::new(), Vec::new()];
        for sample in 0..9 {
            for i in [sample % 2, 1 - sample % 2] {
                samples[i].push(measure(streams, i == 1));
            }
        }
        for values in &mut samples {
            values.sort();
        }
        println!(
            "1280x720, {streams} stream(s), median wall time per batch of {streams} frames: old {:.3} ms, new {:.3} ms",
            samples[0][4].as_secs_f64() * 1000.,
            samples[1][4].as_secs_f64() * 1000.
        );
    }
}
