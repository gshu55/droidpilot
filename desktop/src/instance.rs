use anyhow::{Context, Result, bail};
use async_channel::Receiver;
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File, OpenOptions, TryLockError},
    net::{Ipv4Addr, SocketAddrV4, UdpSocket},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

const SHOW: &[u8] = b"DroidPilot:show";
const ACK: &[u8] = b"DroidPilot:ok";

#[derive(Serialize, Deserialize)]
struct Endpoint {
    port: u16,
    pid: u32,
}

/// The OS releases this lock even if the application crashes. Endpoint files alone are not locks.
pub struct Instance {
    _lock: File,
    endpoint: PathBuf,
    socket: UdpSocket,
    stopped: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
    pub events: Receiver<()>,
}

impl Instance {
    pub fn acquire(directory: &Path, restarting: bool) -> Result<Option<Self>> {
        fs::create_dir_all(directory).context("无法创建应用运行目录")?;
        let lock = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(directory.join("instance.lock"))
            .context("无法打开应用实例锁")?;
        let endpoint = directory.join("instance.json");
        let deadline = Instant::now() + Duration::from_secs(if restarting { 30 } else { 5 });
        loop {
            match lock.try_lock() {
                Ok(()) => return Self::listen(lock, endpoint).map(Some),
                Err(TryLockError::WouldBlock) => {}
                Err(error) => return Err(error).context("无法锁定应用实例"),
            }
            // The updater starts its replacement before the old event loop shuts down.
            // Wait for that process to release the lock instead of waking a closing window.
            if !restarting && activate(&endpoint).is_ok() {
                return Ok(None);
            }
            if Instant::now() >= deadline {
                bail!("现有 DroidPilot 暂未响应，请稍后再试");
            }
            thread::sleep(Duration::from_millis(50));
        }
    }

    fn listen(lock: File, endpoint: PathBuf) -> Result<Self> {
        let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0))?;
        let receiver = socket.try_clone()?;
        let (send, events) = async_channel::bounded(1);
        let stopped = Arc::new(AtomicBool::new(false));
        let stopping = stopped.clone();
        let worker = thread::Builder::new()
            .name("droidpilot-instance".into())
            .spawn(move || {
                let mut buffer = [0; 32];
                loop {
                    let (length, peer) = match receiver.recv_from(&mut buffer) {
                        Ok(packet) => packet,
                        Err(error)
                            if matches!(
                                error.kind(),
                                std::io::ErrorKind::Interrupted
                                    | std::io::ErrorKind::ConnectionReset
                                    | std::io::ErrorKind::ConnectionRefused
                            ) =>
                        {
                            continue;
                        }
                        Err(_) => break,
                    };
                    if stopping.load(Ordering::Acquire) {
                        break;
                    }
                    if &buffer[..length] == SHOW {
                        // Repeated launches can share one pending UI activation.
                        if send.is_closed() {
                            break;
                        }
                        let _ = send.try_send(());
                        let _ = receiver.send_to(ACK, peer);
                    }
                }
            })?;
        let instance = Self {
            _lock: lock,
            endpoint,
            socket,
            stopped,
            worker: Some(worker),
            events,
        };
        fs::write(
            &instance.endpoint,
            serde_json::to_vec(&Endpoint {
                port: instance.socket.local_addr()?.port(),
                pid: std::process::id(),
            })?,
        )?;
        Ok(instance)
    }
}

impl Drop for Instance {
    fn drop(&mut self) {
        self.stopped.store(true, Ordering::Release);
        // Wake the blocking receiver so its socket and sender are released before the lock.
        if let Ok(address) = self.socket.local_addr()
            && self.socket.send_to(&[], address).is_ok()
            && let Some(worker) = self.worker.take()
        {
            let _ = worker.join();
        }
        let _ = fs::remove_file(&self.endpoint);
    }
}

fn activate(endpoint: &Path) -> Result<()> {
    let owner: Endpoint = serde_json::from_slice(&fs::read(endpoint)?)?;
    let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0))?;
    socket.connect(SocketAddrV4::new(Ipv4Addr::LOCALHOST, owner.port))?;
    socket.set_read_timeout(Some(Duration::from_millis(250)))?;
    #[cfg(windows)]
    unsafe {
        // Explorer grants this new process foreground rights; pass them to the existing UI.
        windows_sys::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow(owner.pid);
    }
    socket.send(SHOW)?;
    let mut reply = [0; 32];
    let length = socket.recv(&mut reply)?;
    anyhow::ensure!(&reply[..length] == ACK, "应用唤醒响应无效");
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::process::Command;

    #[test]
    #[ignore = "child process of the single-instance tests"]
    fn secondary_process() {
        let directory = std::env::var_os("DROIDPILOT_INSTANCE_TEST_DIR").unwrap();
        let restarting = std::env::var_os("DROIDPILOT_INSTANCE_TEST_RESTART").is_some();
        if restarting {
            fs::write(Path::new(&directory).join("restart-ready"), []).unwrap();
        }
        let instance = Instance::acquire(Path::new(&directory), restarting).unwrap();
        assert_eq!(instance.is_some(), restarting);
    }

    pub(crate) fn secondary(directory: &Path) -> Command {
        let mut command = Command::new(std::env::current_exe().unwrap());
        command
            .args(["--exact", "instance::tests::secondary_process", "--ignored"])
            .env("DROIDPILOT_INSTANCE_TEST_DIR", directory);
        command
    }

    #[test]
    fn repeated_launches_notify_the_owner_and_release_the_lock() {
        let directory = tempfile::tempdir().unwrap();
        let instance = Instance::acquire(directory.path(), false).unwrap().unwrap();
        for _ in 0..3 {
            assert!(secondary(directory.path()).status().unwrap().success());
            assert_eq!(instance.events.try_recv(), Ok(()));
        }
        drop(instance);
        assert!(
            Instance::acquire(directory.path(), false)
                .unwrap()
                .is_some()
        );
    }

    #[test]
    fn update_restart_waits_for_the_old_instance_to_exit() {
        let directory = tempfile::tempdir().unwrap();
        let instance = Instance::acquire(directory.path(), false).unwrap().unwrap();
        let mut next = secondary(directory.path())
            .env("DROIDPILOT_INSTANCE_TEST_RESTART", "1")
            .spawn()
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        while !directory.path().join("restart-ready").exists() {
            assert!(Instant::now() < deadline, "restart child did not start");
            thread::sleep(Duration::from_millis(10));
        }
        thread::sleep(Duration::from_millis(150));
        assert!(next.try_wait().unwrap().is_none());
        assert!(instance.events.is_empty());
        drop(instance);
        assert!(next.wait().unwrap().success());
    }

    #[test]
    fn stale_endpoint_does_not_prevent_a_new_primary() {
        let directory = tempfile::tempdir().unwrap();
        fs::write(directory.path().join("instance.json"), "stale").unwrap();
        assert!(
            Instance::acquire(directory.path(), false)
                .unwrap()
                .is_some()
        );
    }
}
