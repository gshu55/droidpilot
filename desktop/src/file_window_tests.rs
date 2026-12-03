use super::{DeviceTools, Edit, Side, Tab};
use crate::mirror::window_tests::{click_at, click_count_at, key, save_preview, type_text};
use crate::{
    Desktop, initialize_at, open_tools,
    storage::{self, Location, computer_volumes},
    transfers::{ApkChoice, Job, Preferences, State},
};
use anyhow::{Result, anyhow, ensure};
use gpui::{
    App, AppContext, AsyncApp, Bounds, Focusable, Pixels, Point, QuitMode, WindowHandle, point, px,
    size,
};
use std::{
    fs,
    time::{Duration, Instant},
};

type Files = WindowHandle<DeviceTools>;

async fn wait_for(
    files: Files,
    cx: &mut AsyncApp,
    label: &str,
    check: impl Fn(&DeviceTools, &App) -> bool,
) -> Result<()> {
    let start = Instant::now();
    while !files.read_with(cx, &check)? {
        ensure!(
            start.elapsed() < Duration::from_secs(12),
            "Timed out: {label}"
        );
        cx.background_executor()
            .timer(Duration::from_millis(50))
            .await;
    }
    Ok(())
}

fn paint(files: Files, cx: &mut AsyncApp) -> Result<()> {
    cx.update_window(files.into(), |_, w, cx| w.draw(cx).clear(cx))
}

fn type_name(files: Files, text: &str, cx: &mut AsyncApp) -> Result<()> {
    paint(files, cx)?;
    cx.update_window(files.into(), |_, w, cx| type_text(text, w, cx))
}

fn list_bounds(files: Files, side: Side, cx: &mut AsyncApp) -> Result<Bounds<Pixels>> {
    paint(files, cx)?;
    files.read_with(cx, |v, _| {
        v.pane(side).scroll.0.borrow().base_handle.bounds()
    })
}

fn row_point(files: Files, side: Side, name: &str, cx: &mut AsyncApp) -> Result<Point<Pixels>> {
    let bounds = list_bounds(files, side, cx)?;
    let ix = files
        .read_with(cx, |v, _| {
            v.pane(side)
                .items
                .iter()
                .position(|e| e.location.name() == name)
        })?
        .ok_or_else(|| anyhow!("Missing file fixture {name}"))?;
    Ok(point(
        bounds.left() + px(75.),
        bounds.top() + px(33. * ix as f32 + 16.),
    ))
}

fn click_action(files: Files, side: Side, from_right: f32, cx: &mut AsyncApp) -> Result<()> {
    let bounds = list_bounds(files, side, cx)?;
    click_at(
        files,
        point(bounds.right() - px(from_right), bounds.bottom() + px(17.)),
        cx,
    )
}

async fn scenario(
    files: Files,
    local: Location,
    remote: Location,
    peer: Option<Location>,
    cx: &mut AsyncApp,
) -> Result<()> {
    wait_for(files, cx, "both fixture directories", |v, _| {
        !v.local.loading
            && !v.remote.loading
            && v.local.items.len() == 2
            && v.remote.items.len() == 2
    })
    .await?;
    for (side, parent, original, occupied, saved) in [
        (
            Side::Computer,
            &local,
            "original.txt",
            "taken.txt",
            "新 名.txt",
        ),
        (Side::Device, &remote, "original", "taken", "设备 相册"),
    ] {
        paint(files, cx)?;
        let bounds = files.read_with(cx, |v, _| {
            v.pane(side).scroll.0.borrow().base_handle.bounds()
        })?;
        let row_y = bounds.top() + px(16.);
        let rename_button = point(bounds.right() - px(68.), bounds.bottom() + px(17.));
        let original_path = parent.child(original).map_err(anyhow::Error::msg)?;
        let row = point(bounds.left() + px(75.), row_y);
        click_at(files, row, cx)?;
        ensure!(files.read_with(cx, |v, _| v.pane(side).selected.as_ref()
            == Some(&original_path))?);
        click_at(files, row, cx)?;
        ensure!(files.read_with(cx, |v, _| v.pane(side).selected.is_none())?);
        click_at(files, rename_button, cx)?;
        ensure!(files.read_with(cx, |v, _| v.editor.is_none())?);
        click_at(files, row, cx)?;
        click_at(files, rename_button, cx)?;
        paint(files, cx)?;
        ensure!(
            files.update(cx, |v, w, cx| v
                .editor
                .as_ref()
                .is_some_and(|e| e.edit == Edit::Rename(original_path.clone())
                    && e.field.focus_handle(cx).is_focused(w)
                    && e.field.read(cx).selected_value().as_ref() == original))?,
            "Name was not focused and selected: {original}"
        );
        save_preview(
            files,
            if side == Side::Computer {
                "rename-computer.png"
            } else {
                "rename-android.png"
            },
            cx,
        )?;
        type_name(files, "cancelled", cx)?;
        key(files, "escape", cx)?;
        ensure!(
            files.read_with(cx, |v, _| v.editor.is_none())?,
            "Escape did not cancel"
        );
        ensure!(
            parent
                .list()
                .map_err(anyhow::Error::msg)?
                .iter()
                .any(|e| e.location == original_path)
        );

        click_at(files, rename_button, cx)?;
        type_name(files, occupied, cx)?;
        key(files, "enter", cx)?;
        wait_for(files, cx, "collision preserves the editor", |v, cx| {
            v.editor
                .as_ref()
                .is_some_and(|e| !e.saving && e.field.read(cx).value().as_ref() == occupied)
                && v.toasts.message(cx).is_some_and(|m| m.contains("同名"))
        })
        .await?;
        // Click the field itself, then edit again. The enclosing pane must not take keyboard focus.
        click_at(files, point(bounds.left() + px(75.), row_y), cx)?;
        key(files, "ctrl-a", cx)?;
        type_name(files, saved, cx)?;
        if side == Side::Computer {
            click_at(files, point(bounds.right() - px(75.), row_y), cx)?;
        } else {
            key(files, "enter", cx)?;
        }
        let target = parent.child(saved).map_err(anyhow::Error::msg)?;
        wait_for(files, cx, "saved row selected after sorting", |v, _| {
            v.editor.is_none()
                && !v.pane(side).loading
                && v.pane(side)
                    .selected_entry()
                    .is_some_and(|e| e.location == target)
        })
        .await?;
        let entries = parent.list().map_err(anyhow::Error::msg)?;
        ensure!(
            entries.len() == 2
                && entries.iter().any(|e| e.location == target)
                && entries.iter().all(|e| e.location != original_path)
        );
    }
    save_preview(files, "file-notice.png", cx)?;
    let Location::Computer(path) = &local else {
        unreachable!()
    };
    ensure!(fs::read(path.join("新 名.txt"))? == b"original");
    ensure!(fs::read(path.join("taken.txt"))? == b"occupied");
    files.update(cx, |_, w, _| w.resize(size(px(650.), px(510.))))?;
    wait_for(files, cx, "minimum width layout", |v, _| {
        v.local.scroll.0.borrow().base_handle.bounds().size.width < px(320.)
    })
    .await?;
    save_preview(files, "file-actions.png", cx)?;
    let filename = "新 名.txt";
    let on_device = remote.child(filename).map_err(anyhow::Error::msg)?;
    click_action(files, Side::Computer, 165., cx)?;
    wait_for(files, cx, "upload from computer toolbar", |v, _| {
        !v.remote.loading && v.remote.items.iter().any(|e| e.location == on_device)
    })
    .await?;
    let folder = row_point(files, Side::Device, "设备 相册", cx)?;
    click_at(files, folder, cx)?;
    click_count_at(files, folder, 2, cx)?;
    let subdir = remote.child("设备 相册").map_err(anyhow::Error::msg)?;
    wait_for(files, cx, "double click opens directory", |v, _| {
        !v.remote.loading && v.remote.dir.as_ref() == Some(&subdir)
    })
    .await?;
    let local_bounds = list_bounds(files, Side::Computer, cx)?;
    let remote_up = point(local_bounds.right() + px(33.), local_bounds.top() - px(16.));
    click_at(files, remote_up, cx)?;
    wait_for(files, cx, "return to transfer source", |v, _| {
        !v.remote.loading && v.remote.dir.as_ref() == Some(&remote)
    })
    .await?;
    let delete = point(
        local_bounds.right() - px(24.),
        local_bounds.bottom() + px(17.),
    );
    click_at(files, delete, cx)?;
    paint(files, cx)?;
    ensure!(files.update(cx, |_, w, _| w.has_active_prompt())?);
    save_preview(files, "file-confirm.png", cx)?;
    key(files, "escape", cx)?;
    ensure!(path.join("新 名.txt").is_file());
    click_at(files, delete, cx)?;
    key(files, "tab", cx)?;
    key(files, "enter", cx)?;
    wait_for(files, cx, "confirmed deletion", |v, _| {
        !v.local.loading && v.local.items.len() == 1
    })
    .await?;
    ensure!(!path.join("新 名.txt").exists() && path.join("taken.txt").is_file());
    wait_for(files, cx, "toast auto dismissal", |v, cx| {
        v.toasts.message(cx).is_none()
    })
    .await?;

    let source_row = row_point(files, Side::Device, filename, cx)?;
    click_at(files, source_row, cx)?;
    click_action(files, Side::Device, 242., cx)?;
    wait_for(files, cx, "download from device toolbar", |v, _| {
        !v.local.loading && v.local.items.len() == 2
    })
    .await?;
    ensure!(fs::read(path.join(filename))? == b"original");

    click_action(files, Side::Device, 188., cx)?;
    click_at(files, source_row, cx)?;
    ensure!(files.read_with(cx, |v, _| v.peers.is_none() && v.remote.selected.is_none())?);
    click_at(files, source_row, cx)?;
    if let Some(peer) = peer {
        let Location::Device { serial, .. } = &peer else {
            unreachable!()
        };
        files.update(cx, |_, w, cx| open_tools(serial, Tab::Files, w, cx))??;
        let receiver = cx.update(|cx| cx.global::<Desktop>().tools[serial]);
        wait_for(receiver, cx, "open receiving directory", |v, _| {
            !v.local.loading && !v.remote.loading && v.remote.dir.as_ref() == Some(&peer)
        })
        .await?;
        let before = receiver.read_with(cx, |v, _| (v.local.generation, v.remote.generation))?;
        files.update(cx, |_, w, _| w.activate_window())?;
        click_action(files, Side::Device, 188., cx)?;
        wait_for(files, cx, "second emulator in picker", |v, _| {
            v.peers
                .as_ref()
                .and_then(|p| p.devices.as_ref())
                .is_some_and(|list| list.iter().any(|d| &d.serial == serial))
        })
        .await?;
        // Restrict automated pointer input to the disposable peer even if personal devices are connected.
        files.update(cx, |v, _, cx| {
            v.peers
                .as_mut()
                .unwrap()
                .devices
                .as_mut()
                .unwrap()
                .retain(|d| &d.serial == serial);
            cx.notify();
        })?;
        save_preview(files, "file-peer.png", cx)?;
        let bounds = list_bounds(files, Side::Device, cx)?;
        click_at(
            files,
            point(bounds.left() + px(76.), bounds.bottom() + px(77.)),
            cx,
        )?;
        wait_for(files, cx, "peer transfer finished", |v, cx| {
            v.peers.is_none()
                && v.queue.read(cx).records.back().is_some_and(
                    |r| matches!(&r.state, State::Finished(Ok(target)) if target.contains(serial)),
                )
        })
        .await?;
        wait_for(
            receiver,
            cx,
            "incoming file in the receiving window",
            |v, _| {
                !v.remote.loading && v.remote.items.iter().any(|e| e.location.name() == filename)
            },
        )
        .await?;
        ensure!(
            receiver.read_with(cx, |v, _| (v.local.generation, v.remote.generation))?
                == (before.0, before.1 + 1)
        );
        let verify = tempfile::tempdir()?;
        storage::copy(
            &peer.child(filename).map_err(anyhow::Error::msg)?,
            &Location::Computer(verify.path().into()),
        )
        .map_err(anyhow::Error::msg)?;
        ensure!(fs::read(verify.path().join(filename))? == b"original");
    }

    fs::write(path.join("choice.apk"), b"transfer choice fixture")?;
    files.update(cx, |v, _, cx| v.reload(cx))?;
    wait_for(files, cx, "APK listing", |v, _| {
        v.local
            .items
            .iter()
            .any(|e| e.location.name() == "choice.apk")
    })
    .await?;
    let apk = row_point(files, Side::Computer, "choice.apk", cx)?;
    click_at(files, apk, cx)?;
    click_action(files, Side::Computer, 165., cx)?;
    let choice = files
        .read_with(cx, |v, cx| {
            v.queue
                .read(cx)
                .records
                .back()
                .filter(|r| {
                    v.tab == Tab::Activity
                        && matches!(&r.state, State::ChooseApk(Job::Copy { source, directory })
                if source.name() == "choice.apk" && directory == &remote)
                })
                .map(|r| r.id)
        })?
        .ok_or_else(|| anyhow!("APK transfer did not offer the choice of sending or installing"))?;
    files.update(cx, |v, w, cx| {
        v.queue
            .update(cx, |q, cx| q.decide(choice, ApkChoice::Cancel, cx));
        v.select_tab(Tab::Files, w, cx);
    })?;
    wait_for(files, cx, "files after cancelling APK", |v, _| {
        !v.local.loading && !v.remote.loading
    })
    .await?;

    let up = point(local_bounds.left() + px(23.), local_bounds.top() - px(16.));
    for _ in 0..=path.ancestors().count() {
        if files.read_with(cx, |v, _| v.local.dir.is_none())? {
            break;
        }
        click_at(files, up, cx)?;
        wait_for(files, cx, "parent directory", |v, _| !v.local.loading).await?;
    }
    let volumes = computer_volumes().map_err(anyhow::Error::msg)?;
    ensure!(files.read_with(cx, |v, _| {
        v.local.dir.is_none()
            && v.local
                .items
                .iter()
                .map(|e| &e.location)
                .eq(volumes.iter().map(|e| &e.location))
    })?);
    let before = files.read_with(cx, |v, cx| v.queue.read(cx).records.len())?;
    click_action(files, Side::Device, 242., cx)?;
    ensure!(files.read_with(cx, |v, cx| v.remote.selected.is_some()
        && v.queue.read(cx).records.len() == before)?);
    save_preview(files, "file-drives.png", cx)?;
    // Pick the drive containing this checkout so its contents can also be verified.
    let checkout = std::env::current_dir()?;
    let ix = volumes
        .iter()
        .position(|e| matches!(&e.location, Location::Computer(p) if checkout.starts_with(p)))
        .ok_or_else(|| anyhow!("checkout drive missing"))?;
    click_at(
        files,
        point(
            local_bounds.right() - px(45.),
            local_bounds.top() + px(33. * ix as f32 + 16.),
        ),
        cx,
    )?;
    wait_for(files, cx, "open disk item", |v, _| {
        v.local.dir.as_ref() == Some(&volumes[ix].location)
            && !v.local.loading
            && v.local.error.is_none()
    })
    .await?;
    click_at(files, up, cx)?;
    wait_for(files, cx, "back to disks", |v, _| {
        v.local.dir.is_none() && !v.local.loading
    })
    .await?;
    Ok(())
}

#[test]
#[ignore = "requires a Windows desktop and DROIDPILOT_TEST_FILE_SERIAL pointing to an emulator"]
fn live_file_manager() -> Result<()> {
    let serial = std::env::var("DROIDPILOT_TEST_FILE_SERIAL")?;
    let peer_serial = std::env::var("DROIDPILOT_TEST_FILE_PEER").ok();
    for id in std::iter::once(&serial).chain(peer_serial.iter()) {
        ensure!(
            id.strip_prefix("emulator-")
                .is_some_and(|p| p.parse::<u16>().is_ok()),
            "Use a disposable emulator"
        );
    }
    ensure!(
        peer_serial.as_ref() != Some(&serial),
        "Peer must be a different emulator"
    );
    let temp = tempfile::Builder::new()
        .prefix("droidpilot-files-")
        .tempdir()?;
    let local_path = temp.path().join("files");
    fs::create_dir(&local_path)?;
    fs::write(local_path.join("original.txt"), b"original")?;
    fs::write(local_path.join("taken.txt"), b"occupied")?;
    let local = Location::Computer(local_path);
    let remote = Location::device(&serial, "/data/local/tmp")
        .child(temp.path().file_name().unwrap().to_str().unwrap())
        .map_err(anyhow::Error::msg)?;
    remote.mkdir().map_err(anyhow::Error::msg)?;
    for name in ["original", "taken"] {
        remote
            .child(name)
            .unwrap()
            .mkdir()
            .map_err(anyhow::Error::msg)?;
    }
    let config = temp.path().join("preferences.json");
    let mut prefs = Preferences::default();
    prefs.set_directory(&local);
    prefs.set_directory(&remote);
    let peer = peer_serial.map(|id| Location::device(&id, &remote.label()));
    if let Some(peer) = &peer {
        peer.mkdir().map_err(anyhow::Error::msg)?;
        prefs.set_directory(peer);
    }
    prefs.save(&config).map_err(anyhow::Error::msg)?;
    let (sender, verdict) = std::sync::mpsc::channel();
    let fixture = remote.clone();
    let peer_fixture = peer.clone();
    gpui_platform::application()
        .with_quit_mode(QuitMode::LastWindowClosed)
        .run(move |cx| {
            initialize_at(cx, Default::default(), config);
            crate::show_manager(cx).unwrap();
            let manager = cx.global::<Desktop>().manager.unwrap();
            manager
                .update(cx, |_, w, cx| open_tools(&serial, Tab::Files, w, cx))
                .unwrap()
                .unwrap();
            let files = cx.global::<Desktop>().tools[&serial];
            cx.spawn(async move |cx| {
                let result = scenario(files, local, fixture, peer_fixture, cx).await;
                sender.send(result).unwrap();
                cx.update(|cx| {
                    for window in cx.windows() {
                        window.update(cx, |_, w, _| w.remove_window()).unwrap();
                    }
                });
            })
            .detach();
        });
    for name in ["original", "taken", "设备 相册"] {
        let _ = remote.child(name).unwrap().remove(true);
    }
    let _ = remote.child("新 名.txt").unwrap().remove(false);
    if let Some(peer) = peer {
        let _ = peer.child("新 名.txt").unwrap().remove(false);
        peer.remove(true).map_err(anyhow::Error::msg)?;
    }
    let cleanup = remote.remove(true).map_err(anyhow::Error::msg);
    verdict.recv()?.and(cleanup)
}
