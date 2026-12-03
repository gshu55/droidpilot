use droidpilot_device::{adb_command, adb_failure_message};
use std::{
    ffi::OsStr,
    fs, io,
    path::{Path, PathBuf},
    process::Output,
};

pub const DEFAULT_REMOTE: &str = "/sdcard/Download";
pub type Result<T> = std::result::Result<T, String>;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Location {
    Computer(PathBuf),
    Device { serial: String, path: String },
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub location: Location,
    pub directory: bool,
    pub bytes: Option<u64>,
}

pub fn computer_volumes() -> Result<Vec<Entry>> {
    Ok(droidpilot_device::host_files::volumes()
        .map_err(describe)?
        .into_iter()
        .map(|path| Entry {
            location: Location::Computer(path),
            directory: true,
            bytes: None,
        })
        .collect())
}

impl Location {
    pub fn device(serial: &str, path: &str) -> Self {
        Self::Device {
            serial: serial.into(),
            path: path.into(),
        }
    }

    pub fn label(&self) -> String {
        match self {
            Self::Computer(path) => path.display().to_string(),
            Self::Device { path, .. } => path.clone(),
        }
    }

    pub fn name(&self) -> String {
        match self {
            Self::Computer(path) => path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into(),
            Self::Device { path, .. } => path.rsplit('/').next().unwrap_or("").into(),
        }
    }

    pub fn parent(&self) -> Option<Self> {
        match self {
            Self::Computer(path) => path.parent().map(|p| Self::Computer(p.into())),
            Self::Device { path, serial } if path != "/sdcard" && path != "/" => {
                let (parent, _) = path.rsplit_once('/')?;
                Some(Self::device(
                    serial,
                    if parent.is_empty() { "/" } else { parent },
                ))
            }
            _ => None,
        }
    }

    pub fn child(&self, name: &str) -> Result<Self> {
        validate_name(name, cfg!(windows) && matches!(self, Self::Computer(_)))?;
        Ok(match self {
            Self::Computer(path) => Self::Computer(path.join(name)),
            Self::Device { serial, path } => {
                Self::device(serial, &format!("{}/{name}", path.trim_end_matches('/')))
            }
        })
    }

    pub fn list(&self) -> Result<Vec<Entry>> {
        let mut entries = match self {
            Self::Computer(dir) => fs::read_dir(dir)
                .map_err(describe)?
                .map(|item| {
                    let item = item.map_err(describe)?;
                    let meta = item.metadata().map_err(describe)?;
                    Ok(Entry {
                        location: Self::Computer(item.path()),
                        directory: meta.is_dir() || (meta.is_symlink() && item.path().is_dir()),
                        bytes: meta.is_file().then_some(meta.len()),
                    })
                })
                .collect::<Result<Vec<_>>>()?,
            Self::Device { serial, path } => {
                // NUL delimiters preserve whitespace, quotes, and line breaks in Android names.
                let script = format!(
                    r#"cd {} || exit 1
for f in ./* ./.[!.]* ./..?*; do
    [ -e "$f" ] || [ -L "$f" ] || continue
    if [ -d "$f" ]; then kind=d; else kind=f; fi
    printf '%s\0%s\0' "$kind" "$f"
done"#,
                    quote(path)
                );
                let bytes = shell(serial, &script)?.stdout;
                let mut fields = bytes.split(|c| *c == 0);
                let mut list = Vec::new();
                while let (Some(kind), Some(name)) = (fields.next(), fields.next()) {
                    let name = std::str::from_utf8(name.strip_prefix(b"./").unwrap_or(name))
                        .map_err(|_| "设备目录中存在非 UTF-8 文件名")?;
                    list.push(Entry {
                        location: self.child(name)?,
                        directory: kind == b"d",
                        bytes: None,
                    });
                }
                list
            }
        };
        entries.sort_by_cached_key(|e| (!e.directory, e.location.name().to_lowercase()));
        Ok(entries)
    }

    pub fn mkdir(&self) -> Result<()> {
        match self {
            Self::Computer(p) => fs::create_dir(p).map_err(describe),
            Self::Device { serial, path } => {
                shell(serial, &format!("mkdir -- {}", quote(path))).map(drop)
            }
        }
    }

    pub fn rename(&self, name: &str) -> Result<Self> {
        let parent = self.parent().ok_or("无法重命名根目录")?;
        let dest = parent.child(name)?;
        if dest == *self {
            return Ok(dest);
        }
        match (self, &dest) {
            (Self::Computer(src), Self::Computer(dst)) => no_replace(src, dst).map_err(describe),
            (Self::Device { serial, path }, Self::Device { path: dst, .. }) => {
                remote_move(serial, path, dst)
            }
            _ => unreachable!(),
        }?;
        Ok(dest)
    }

    pub fn remove(&self, directory: bool) -> Result<()> {
        if self.parent().is_none() {
            return Err("无法删除根目录".into());
        }
        match self {
            #[cfg(unix)]
            Self::Computer(p) if p.is_symlink() => fs::remove_file(p).map_err(describe),
            Self::Computer(p) if directory => fs::remove_dir(p).map_err(describe),
            Self::Computer(p) => fs::remove_file(p).map_err(describe),
            Self::Device { serial, path } => {
                let command = if directory { "rmdir" } else { "rm" };
                shell(serial, &format!("{command} -- {}", quote(path))).map(drop)
            }
        }
    }
}

pub(crate) fn validate_name(name: &str, windows: bool) -> Result<()> {
    if name.is_empty() || matches!(name, "." | "..") || name.contains(['/', '\0']) {
        return Err("文件名无效".into());
    }
    if windows {
        let stem = name
            .split('.')
            .next()
            .unwrap_or("")
            .trim_end()
            .to_ascii_uppercase();
        let reserved = matches!(
            stem.as_str(),
            "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
        ) || ["COM", "LPT"].iter().any(|prefix| {
            stem.strip_prefix(prefix).is_some_and(|n| {
                matches!(
                    n,
                    "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
                )
            })
        });
        if reserved
            || name.ends_with([' ', '.'])
            || name.contains(['\\', ':', '"', '<', '>', '|', '*', '?'])
            || name.chars().any(|c| c < ' ')
        {
            return Err(format!("Windows 无法保存此名称 · {name}"));
        }
    }
    Ok(())
}

fn describe(e: io::Error) -> String {
    if e.kind() == io::ErrorKind::AlreadyExists {
        "目标已有同名项目".into()
    } else {
        e.to_string()
    }
}

fn quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

fn adb(serial: &str, args: impl IntoIterator<Item = impl AsRef<OsStr>>) -> Result<Output> {
    if serial.is_empty() {
        return Err("缺少目标设备".into());
    }
    let out = adb_command()
        .args(["-s", serial])
        .args(args)
        .output()
        .map_err(describe)?;
    if out.status.success() {
        Ok(out)
    } else {
        Err(adb_failure_message(&out, "ADB 操作失败"))
    }
}

fn shell(serial: &str, script: &str) -> Result<Output> {
    adb(serial, ["shell", "-T", script])
}

fn remote_move(serial: &str, source: &str, dest: &str) -> Result<()> {
    let (source, dest) = (quote(source), quote(dest));
    // Toybox rejects existing directories but may silently skip an existing file with -n.
    let script = format!(
        r#"occupied() {{ echo '目标已有同名项目' >&2; exit 1; }}
if [ -e {dest} ] || [ -L {dest} ]; then occupied; fi
mv -nT -- {source} {dest} || exit 1
if [ -e {source} ] || [ -L {source} ]; then occupied; fi"#
    );
    shell(serial, &script).map(drop)
}

#[cfg(windows)]
fn no_replace(from: &Path, to: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    let wide = |p: &Path| {
        p.as_os_str()
            .encode_wide()
            .chain(Some(0))
            .collect::<Vec<_>>()
    };
    let (from, to) = (wide(from), wide(to));
    // Both strings are NUL terminated and live until MoveFileW returns. MoveFileW never overwrites.
    if unsafe { windows_sys::Win32::Storage::FileSystem::MoveFileW(from.as_ptr(), to.as_ptr()) }
        == 0
    {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

#[cfg(unix)]
fn no_replace(from: &Path, to: &Path) -> io::Result<()> {
    use rustix::fs::{CWD, RenameFlags, renameat_with};
    renameat_with(CWD, from, CWD, to, RenameFlags::NOREPLACE).map_err(Into::into)
}

pub fn is_apk(path: &Path) -> bool {
    path.extension()
        .is_some_and(|s| s.eq_ignore_ascii_case("apk"))
        && !path.is_dir()
}

pub fn install(serial: &str, path: &Path) -> Result<String> {
    if !path.is_file() || !is_apk(path) {
        return Err("请选择 APK 文件".into());
    }
    adb(
        serial,
        [OsStr::new("install"), OsStr::new("-r"), path.as_os_str()],
    )?;
    Ok(format!("已安装到 {serial}"))
}

fn pull(serial: &str, source: &str, dest: &Path) -> Result<()> {
    adb(
        serial,
        [OsStr::new("pull"), OsStr::new(source), dest.as_os_str()],
    )
    .map(drop)
}

fn push(source: &Path, serial: &str, directory: &str, dest: &str) -> Result<()> {
    stage_remote(serial, directory, dest, |payload| {
        adb(
            serial,
            [OsStr::new("push"), source.as_os_str(), OsStr::new(payload)],
        )
        .map(drop)
    })
}

fn stage_remote(
    serial: &str,
    directory: &str,
    dest: &str,
    fill: impl FnOnce(&str) -> Result<()>,
) -> Result<()> {
    let template = format!("{}/.droidpilot-XXXXXXXX", directory.trim_end_matches('/'));
    let stage = shell(
        serial,
        &format!(
            "mkdir -p -- {} && mktemp -d {}",
            quote(directory),
            quote(&template)
        ),
    )?;
    let stage = String::from_utf8(stage.stdout).map_err(|_| "临时目录名称无效")?;
    let stage = stage.trim_end_matches(['\r', '\n']);
    let prefix = template.trim_end_matches('X');
    if !stage
        .strip_prefix(prefix)
        .is_some_and(|s| s.len() == 8 && s.bytes().all(|b| b.is_ascii_alphanumeric()))
    {
        return Err("无法建立设备临时目录".into());
    }
    let payload = format!("{stage}/payload");
    let result = fill(&payload).and_then(|_| remote_move(serial, &payload, dest));
    let _ = shell(serial, &format!("rm -rf -- {}", quote(stage)));
    result
}

fn copy_tree(source: &Path, target: &Path) -> io::Result<()> {
    let meta = fs::symlink_metadata(source)?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return Err(io::Error::other(format!(
                "无法复制链接或重解析点 · {}",
                source.display()
            )));
        }
    }
    if meta.is_file() {
        fs::copy(source, target)?;
    } else if meta.is_dir() {
        fs::create_dir(target)?;
        for entry in fs::read_dir(source)? {
            let entry = entry?;
            copy_tree(&entry.path(), &target.join(entry.file_name()))?;
        }
    } else {
        return Err(io::Error::other(format!(
            "无法复制链接或特殊文件 · {}",
            source.display()
        )));
    }
    Ok(())
}

pub fn copy(source: &Location, directory: &Location) -> Result<String> {
    let dest = directory.child(&source.name())?;
    match (source, directory, &dest) {
        (Location::Computer(src), Location::Computer(dir), Location::Computer(dst)) => {
            if dir
                .canonicalize()
                .map_err(describe)?
                .starts_with(src.canonicalize().map_err(describe)?)
            {
                return Err("不能把文件夹复制到自身或其子目录".into());
            }
            if dst.symlink_metadata().is_ok() {
                return Err("目标已有同名项目".into());
            }
            let stage = tempfile::Builder::new()
                .prefix(".droidpilot-")
                .tempdir_in(dir)
                .map_err(describe)?;
            let payload = stage.path().join("payload");
            copy_tree(src, &payload).map_err(describe)?;
            no_replace(&payload, dst).map_err(describe)?;
        }
        (
            Location::Computer(src),
            Location::Device { serial, path: dir },
            Location::Device { path, .. },
        ) => push(src, serial, dir, path)?,
        (
            Location::Device { serial, path },
            Location::Computer(dir),
            Location::Computer(target),
        ) => {
            fs::create_dir_all(dir).map_err(describe)?;
            let stage = tempfile::Builder::new()
                .prefix(".droidpilot-")
                .tempdir_in(dir)
                .map_err(describe)?;
            let payload = stage.path().join("payload");
            pull(serial, path, &payload)?;
            no_replace(&payload, target).map_err(describe)?;
        }
        (
            Location::Device {
                serial: from,
                path: src,
            },
            Location::Device {
                serial: to,
                path: dir,
            },
            Location::Device { path: target, .. },
        ) => {
            if from == to {
                let src = quote(src);
                let parent = quote(dir);
                shell(
                    to,
                    &format!(
                        "src=$(realpath -- {src}) && dir=$(realpath -- {parent}) || exit 1; case \"$dir/\" in \"$src/\"*) echo '不能把文件夹复制到自身或其子目录' >&2; exit 1;; esac"
                    ),
                )?;
                stage_remote(to, dir, target, |payload| {
                    shell(to, &format!("cp -RP -- {src} {}", quote(payload))).map(drop)
                })?;
            } else {
                let stage = tempfile::tempdir().map_err(describe)?;
                let payload = stage.path().join("payload");
                pull(from, src, &payload)?;
                push(&payload, to, dir, target)?;
            }
        }
        _ => return Err("请选择另一台设备或电脑作为目标".into()),
    }
    let target = match &dest {
        Location::Computer(_) => dest.label(),
        Location::Device { serial, path } => format!("{serial} · {path}"),
    };
    Ok(target)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn computer_volumes_are_unique_absolute_directories() {
        let volumes = computer_volumes().unwrap();
        let mut paths = std::collections::HashSet::new();
        for entry in &volumes {
            let Location::Computer(path) = &entry.location else {
                panic!("invalid volume")
            };
            assert!(entry.directory && path.is_absolute() && paths.insert(path.as_path()));
        }
        assert!(!paths.is_empty());
        #[cfg(unix)]
        assert!(paths.contains(Path::new("/")));
    }

    #[cfg(unix)]
    #[test]
    fn directory_link_is_browseable_and_removing_it_keeps_its_target() {
        let temp = tempfile::tempdir().unwrap();
        let root = Location::Computer(temp.path().into());
        let target = root.child("磁盘 数据").unwrap();
        target.mkdir().unwrap();
        fs::write(temp.path().join("磁盘 数据/file"), b"contents").unwrap();
        let link = root.child("shortcut").unwrap();
        std::os::unix::fs::symlink(temp.path().join("磁盘 数据"), temp.path().join("shortcut"))
            .unwrap();
        assert!(
            root.list()
                .unwrap()
                .iter()
                .any(|entry| entry.location == link && entry.directory)
        );
        assert_eq!(link.list().unwrap()[0].location.name(), "file");
        link.remove(true).unwrap();
        assert_eq!(
            fs::read(temp.path().join("磁盘 数据/file")).unwrap(),
            b"contents"
        );
    }

    #[test]
    #[ignore = "requires two disposable emulators in DROIDPILOT_TEST_SERIALS"]
    fn live_file_copy_between_device_windows() {
        let ids = std::env::var("DROIDPILOT_TEST_SERIALS").unwrap();
        let ids: Vec<_> = ids.split(',').map(str::trim).collect();
        assert!(
            ids.len() == 2 && ids[0] != ids[1] && ids.iter().all(|id| id.starts_with("emulator-"))
        );
        let local = tempfile::tempdir().unwrap();
        let base = Location::Computer(local.path().to_owned());
        let name = "文 件 ' #.txt";
        let content = "文件复制\n📋";
        let source = base.child(name).unwrap();
        fs::write(local.path().join(name), content).unwrap();
        let out = base.child("received").unwrap();
        out.mkdir().unwrap();
        let path = format!(
            "/sdcard/Download/DroidPilot-{}",
            local.path().file_name().unwrap().to_string_lossy()
        );
        let a = Location::device(ids[0], &path);
        let b = Location::device(ids[1], &path);
        a.mkdir().unwrap();
        b.mkdir().unwrap();
        let folder = a.child("sub").unwrap();
        folder.mkdir().unwrap();
        copy(&source, &a).unwrap();
        let first = a.child(name).unwrap();
        copy(&first, &folder).unwrap();
        assert!(copy(&first, &folder).is_err());
        assert!(copy(&a, &folder).is_err());
        copy(&folder, &b).unwrap();
        let peer = b.child("sub").unwrap();
        copy(&peer, &out).unwrap();
        assert_eq!(
            fs::read_to_string(local.path().join("received/sub").join(name)).unwrap(),
            content
        );
        for dir in [peer, folder] {
            dir.child(name).unwrap().remove(false).unwrap();
            dir.remove(true).unwrap();
        }
        first.remove(false).unwrap();
        a.remove(true).unwrap();
        b.remove(true).unwrap();
    }
    #[test]
    fn local_folder_copy_is_complete_and_preserves_existing_destinations() {
        let temp = tempfile::tempdir().unwrap();
        let root = Location::Computer(temp.path().to_owned());
        let source = root.child("带 空格").unwrap();
        let target = root.child("target").unwrap();
        source.mkdir().unwrap();
        target.mkdir().unwrap();
        let name = "clipboard ' 💡.txt";
        fs::write(temp.path().join("带 空格").join(name), "第一行\n第二行").unwrap();
        copy(&source, &target).unwrap();
        assert!(copy(&source, &source).is_err());
        assert!(copy(&source, &target).is_err());
        let file = temp.path().join("target/带 空格").join(name);
        assert_eq!(fs::read_to_string(file).unwrap(), "第一行\n第二行");
        assert_eq!(target.list().unwrap().len(), 1);
        let subdir = source.child("inner").unwrap();
        subdir.mkdir().unwrap();
        assert!(copy(&source, &subdir).is_err());
        assert!(subdir.list().unwrap().is_empty());
    }
    #[test]
    fn keeps_existing_content_and_treats_apk_folders_as_folders() {
        let temp = tempfile::tempdir().unwrap();
        let root = Location::Computer(temp.path().into());
        let folder = root.child("folder.APK").unwrap();
        folder.mkdir().unwrap();
        assert!(!is_apk(&temp.path().join("folder.APK")));
        fs::write(temp.path().join("setup.ApK"), b"first").unwrap();
        assert!(is_apk(&temp.path().join("setup.ApK")));
        assert!(folder.rename("setup.ApK").is_err());
        assert_eq!(fs::read(temp.path().join("setup.ApK")).unwrap(), b"first");
        assert!(validate_name("..", true).is_err());
        assert!(validate_name(r"..\outside", true).is_err());
        assert!(validate_name("CON.txt", true).is_err());
        assert!(root.list().unwrap()[0].directory);
    }
}
