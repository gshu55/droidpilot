use crate::automation::{FrameSize, Input};
use async_channel::{Receiver, Sender};
use droidpilot_device::scrcpy::{self, Touch};
use std::{
    io::{self, Write},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

pub enum Command {
    Manual(Vec<u8>),
    Replay {
        cancelled: Arc<AtomicBool>,
        input: Input,
        size: FrameSize,
        written: Sender<()>,
    },
    Wake,
}

pub struct Playback {
    control: Sender<Command>,
    cancelled: Arc<AtomicBool>,
}

impl Playback {
    pub fn new(control: Sender<Command>) -> Self {
        Self {
            control,
            cancelled: Default::default(),
        }
    }

    pub fn send(&self, input: Input, size: FrameSize) -> Option<Receiver<()>> {
        let (written, receipt) = async_channel::bounded(1);
        self.control
            .try_send(Command::Replay {
                cancelled: self.cancelled.clone(),
                input,
                size,
                written,
            })
            .ok()?;
        Some(receipt)
    }
}

impl Drop for Playback {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Release);
        // Also wake a writer that is idle halfway through a long press.
        let _ = self.control.try_send(Command::Wake);
    }
}

pub fn touch_packet(
    action: &str,
    (x, y): (i32, i32),
    (width, height): FrameSize,
) -> Result<Vec<u8>, String> {
    scrcpy::serialize_touch(Touch {
        pointer_id: None,
        action: action.into(),
        x,
        y,
        video_width: width,
        video_height: height,
    })
}

pub fn key_packet(code: u32) -> Vec<u8> {
    let mut packet = scrcpy::serialize_keycode(0, code);
    packet.extend(scrcpy::serialize_keycode(1, code));
    packet
}

struct Contact {
    run: Arc<AtomicBool>,
    point: (i32, i32),
    size: FrameSize,
}

impl Contact {
    fn lift(self, output: &mut impl Write) -> io::Result<()> {
        output.write_all(&touch_packet("up", self.point, self.size).map_err(io::Error::other)?)
    }
}

pub fn write_commands(input: Receiver<Command>, mut output: impl Write) -> io::Result<()> {
    let mut held: Option<Contact> = None;
    while let Ok(command) = input.recv_blocking() {
        if let Some(contact) = held.take_if(|c| c.run.load(Ordering::Acquire)) {
            contact.lift(&mut output)?;
        }
        match command {
            Command::Manual(packet) => output.write_all(&packet)?,
            Command::Wake => {}
            Command::Replay {
                cancelled,
                input,
                size,
                written,
            } => {
                if cancelled.load(Ordering::Acquire) {
                    continue;
                }
                match input {
                    Input::Key(code) => output.write_all(&key_packet(code))?,
                    Input::Touch(action, position) => {
                        let point = position.pixels(size);
                        output.write_all(
                            &touch_packet(action, point, size).map_err(io::Error::other)?,
                        )?;
                        held = (action != "up").then_some(Contact {
                            run: cancelled,
                            point,
                            size,
                        });
                    }
                }
                let _ = written.try_send(());
            }
        }
    }
    if let Some(contact) = held {
        contact.lift(&mut output)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::automation::Position;
    use std::{sync::mpsc, thread, time::Duration};

    const SIZE: FrameSize = (1280, 720);

    fn touch(action: &'static str, x: i32) -> Input {
        Input::Touch(action, Position::from_pixels((x, 19), SIZE))
    }

    #[test]
    fn cancelled_backlog_preserves_manual_input_and_the_next_run() {
        let (tx, rx) = async_channel::unbounded();
        let old = Playback::new(tx.clone());
        for event in [touch("down", 10), touch("up", 10), Input::Key(3)] {
            old.send(event, SIZE).unwrap();
        }
        tx.try_send(Command::Manual(key_packet(24))).unwrap();
        drop(old);
        let new = Playback::new(tx.clone());
        let down = new.send(touch("down", 20), SIZE).unwrap();
        let up = new.send(touch("up", 21), SIZE).unwrap();
        let writer = thread::spawn(move || {
            let mut bytes = Vec::new();
            write_commands(rx, &mut bytes).unwrap();
            bytes
        });
        down.recv_blocking().unwrap();
        up.recv_blocking().unwrap();
        drop(new);
        drop(tx);
        assert_eq!(
            writer.join().unwrap(),
            [
                key_packet(24),
                touch_packet("down", (20, 19), SIZE).unwrap(),
                touch_packet("up", (21, 19), SIZE).unwrap(),
            ]
            .concat()
        );
    }

    #[test]
    fn cancelling_during_a_socket_write_lifts_only_the_last_sent_contact() {
        struct StalledOutput {
            entered: Option<mpsc::Sender<()>>,
            resume: mpsc::Receiver<()>,
            bytes: Vec<u8>,
        }
        impl Write for StalledOutput {
            fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
                if let Some(entered) = self.entered.take() {
                    entered.send(()).unwrap();
                    self.resume.recv_timeout(Duration::from_secs(5)).unwrap();
                }
                self.bytes.extend_from_slice(bytes);
                Ok(bytes.len())
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        let (tx, rx) = async_channel::unbounded();
        let (entered, stalled) = mpsc::channel();
        let (resume, wait) = mpsc::channel();
        let writer = thread::spawn(move || {
            let mut out = StalledOutput {
                entered: Some(entered),
                resume: wait,
                bytes: vec![],
            };
            write_commands(rx, &mut out).unwrap();
            out.bytes
        });
        let playback = Playback::new(tx.clone());
        playback.send(touch("down", 17), SIZE).unwrap();
        stalled.recv_timeout(Duration::from_secs(5)).unwrap();
        playback.send(touch("move", 121), SIZE).unwrap();
        playback.send(touch("up", 122), SIZE).unwrap();
        drop(playback);
        tx.try_send(Command::Manual(key_packet(3))).unwrap();
        drop(tx);
        resume.send(()).unwrap();
        assert_eq!(
            writer.join().unwrap(),
            [
                touch_packet("down", (17, 19), SIZE).unwrap(),
                touch_packet("up", (17, 19), SIZE).unwrap(),
                key_packet(3)
            ]
            .concat()
        );
    }
}
