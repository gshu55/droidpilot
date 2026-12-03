use std::{io, path::PathBuf};

/// Browseable roots for both desktop file managers.
#[cfg(windows)]
pub fn volumes() -> io::Result<Vec<PathBuf>> {
    // Includes mapped drives without probing or waking removable media.
    let mask = unsafe { windows_sys::Win32::Storage::FileSystem::GetLogicalDrives() };
    if mask == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok((b'A'..=b'Z')
        .filter(|letter| mask & (1 << (letter - b'A')) != 0)
        .map(|letter| PathBuf::from(format!("{}:\\", char::from(letter))))
        .collect())
}

#[cfg(unix)]
pub fn volumes() -> io::Result<Vec<PathBuf>> {
    let disks = sysinfo::Disks::new_with_refreshed_list();
    let mut paths = vec![PathBuf::from("/")];
    paths.extend(
        disks
            .list()
            .iter()
            .map(|disk| disk.mount_point().to_owned()),
    );
    paths.sort();
    paths.dedup();
    Ok(paths)
}
