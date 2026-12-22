//! Session-only receipts for items moved by the native Trash. Never guess a
//! restore target from a filename, which may appear in the Trash many times.
use super::*;

#[derive(Debug, Clone)]
pub struct TrashedItem {
    original: PathBuf,
    #[cfg(target_os = "macos")]
    location: PathBuf,
    #[cfg(target_os = "macos")]
    identity: (u64, u64, i64, i64),
    #[cfg(windows)]
    recycled: Option<trash::TrashItem>,
    /// Where a displaced file was when it was recycled: a uniquely named
    /// folder that is gone by now. Looked up in the Recycle Bin on restore.
    #[cfg(windows)]
    displaced_at: Option<PathBuf>,
}

impl TrashedItem {
    pub fn original(&self) -> &Path {
        &self.original
    }

    pub fn estimated_bytes(&self) -> usize {
        let bytes = std::mem::size_of::<Self>() + self.original.as_os_str().len();
        #[cfg(target_os = "macos")]
        let bytes = bytes + self.location.as_os_str().len();
        #[cfg(windows)]
        let bytes = bytes + 2 * self.original.as_os_str().len() + 64;
        bytes
    }

    pub fn restore(&self) -> io::Result<()> {
        if canonical_location(&self.original)? != self.original {
            return Err(io::Error::other("Original folder now points elsewhere"));
        }
        match fs::symlink_metadata(&self.original) {
            Ok(_) => {
                return Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    format!("{} already exists", self.original.display()),
                ));
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        #[cfg(target_os = "macos")]
        {
            if identity(&fs::symlink_metadata(&self.location)?) != self.identity {
                return Err(io::Error::other("The item in Trash has changed"));
            }
            rename_noreplace(&self.location, &self.original)
        }
        #[cfg(windows)]
        {
            // The shell's restore checks for collisions before moving. Use a
            // fresh sibling name so the final publish is always no-replace.
            let (mut item, holder) = match (&self.recycled, &self.displaced_at) {
                (Some(item), _) => {
                    if !paths_equal(&canonical_location(&item.original_path())?, &self.original) {
                        return Err(io::Error::other("Original folder now points elsewhere"));
                    }
                    (item.clone(), None)
                }
                (None, Some(displaced_at)) => {
                    let item = find_displaced(displaced_at)?;
                    // The shell restores into the folder the item came from.
                    let holder = displaced_at.parent().map(Path::to_path_buf);
                    if let Some(holder) = &holder {
                        fs::create_dir(holder)?;
                    }
                    (item, holder)
                }
                (None, None) => {
                    return Err(io::Error::other("Restore from the Recycle Bin"));
                }
            };
            item.name = format!(".explorie-restore-{}", Uuid::new_v4()).into();
            let staged = item.original_path();
            let restored = trash::os_limited::restore_all([item])
                .map_err(io::Error::other)
                .and_then(|()| {
                    rename_noreplace(&staged, &self.original).map_err(|error| {
                        io::Error::new(
                            error.kind(),
                            format!(
                                "Could not restore {} from {}: {error}",
                                self.original.display(),
                                staged.display()
                            ),
                        )
                    })
                });
            if let Some(holder) = holder {
                let _ = fs::remove_dir(holder);
            }
            restored
        }
        #[cfg(not(any(target_os = "macos", windows)))]
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "Restore from the system Trash",
        ))
    }
}

/// Find a displaced file by its unique holder folder and name. Compare only
/// those: the Recycle Bin may spell the rest of the path differently.
#[cfg(windows)]
fn find_displaced(displaced_at: &Path) -> io::Result<trash::TrashItem> {
    let key = |path: &Path| {
        Some((
            path.parent()?.file_name()?.to_os_string(),
            path.file_name()?.to_os_string(),
        ))
    };
    let wanted = key(displaced_at);
    trash::os_limited::list()
        .map_err(io::Error::other)?
        .into_iter()
        .find(|item| wanted.is_some() && key(&item.original_path()) == wanted)
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                "The previous version is no longer in the Recycle Bin",
            )
        })
}

/// Trash the file folder sync displaced from `target`, which is waiting at
/// `backup`. The receipt restores it to `target`; `None` when the system Trash
/// can't say where the file went.
pub(super) fn move_displaced(backup: &Path, target: &Path) -> io::Result<Option<TrashedItem>> {
    let paths = [backup.to_path_buf()];
    #[cfg(target_os = "macos")]
    {
        let mut receipts = Vec::new();
        move_tracked(&paths, &paths, &mut receipts, TrashPurpose::ReplacedItem)?;
        let receipt = receipts.pop().zip(canonical_location(target).ok());
        Ok(receipt.map(|(receipt, original)| TrashedItem {
            original,
            ..receipt
        }))
    }
    #[cfg(windows)]
    {
        move_to_trash(&paths, TrashPurpose::ReplacedItem)?;
        Ok(canonical_location(target).ok().map(|original| TrashedItem {
            original,
            recycled: None,
            displaced_at: Some(backup.to_path_buf()),
        }))
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        let _ = target;
        move_to_trash(&paths, TrashPurpose::ReplacedItem)?;
        Ok(None)
    }
}

#[cfg(target_os = "macos")]
fn identity(metadata: &fs::Metadata) -> (u64, u64, i64, i64) {
    use std::os::macos::fs::MetadataExt;
    (
        metadata.st_dev(),
        metadata.st_ino(),
        metadata.st_birthtime(),
        metadata.st_birthtime_nsec(),
    )
}

/// Keep Finder's Put Back metadata and batch behavior.
#[cfg(target_os = "macos")]
pub(super) fn move_batch(
    paths: &[PathBuf],
    originals: &[PathBuf],
    receipts: &mut Vec<TrashedItem>,
) -> io::Result<()> {
    move_tracked(paths, originals, receipts, TrashPurpose::UserRequest)
}

/// Follow the exact vnode through the system's move, including name
/// collisions and external volumes.
#[cfg(target_os = "macos")]
fn move_tracked(
    paths: &[PathBuf],
    originals: &[PathBuf],
    receipts: &mut Vec<TrashedItem>,
    purpose: TrashPurpose,
) -> io::Result<()> {
    use std::os::fd::AsRawFd;
    use std::os::unix::ffi::OsStringExt;
    use std::os::unix::fs::OpenOptionsExt;
    let handles: Vec<_> = originals
        .iter()
        .map(|path| {
            OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_EVTONLY | libc::O_SYMLINK)
                .open(path)
        })
        .collect();
    let result = move_to_trash(paths, purpose);
    for (original, handle) in originals.iter().zip(handles) {
        let Ok(handle) = handle else { continue };
        let mut buffer = vec![0_u8; libc::PATH_MAX as usize];
        // SAFETY: the live descriptor and writable PATH_MAX buffer satisfy F_GETPATH.
        if unsafe { libc::fcntl(handle.as_raw_fd(), libc::F_GETPATH, buffer.as_mut_ptr()) } < 0 {
            continue;
        }
        buffer.truncate(buffer.iter().position(|&b| b == 0).unwrap_or(buffer.len()));
        let location = PathBuf::from(OsString::from_vec(buffer));
        let Some(parent) = location.parent() else {
            continue;
        };
        if location == *original
            || !(parent.ends_with(".Trash")
                || parent.parent().is_some_and(|p| p.ends_with(".Trashes")))
        {
            continue;
        }
        if let Ok(metadata) = handle.metadata() {
            receipts.push(TrashedItem {
                original: original.clone(),
                location,
                identity: identity(&metadata),
            });
        }
    }
    result
}

#[cfg(all(windows, not(test)))]
pub(super) fn move_batch(
    paths: &[PathBuf],
    originals: &[PathBuf],
    receipts: &mut Vec<TrashedItem>,
) -> io::Result<()> {
    use std::collections::HashSet;
    let before = trash::os_limited::list().map(|items| {
        items
            .into_iter()
            .map(|item| item.id)
            .collect::<HashSet<_>>()
    });
    let result = move_to_trash(paths, TrashPurpose::UserRequest);
    if let (Ok(before), Ok(after)) = (before, trash::os_limited::list()) {
        let added: Vec<_> = after
            .into_iter()
            .filter(|item| !before.contains(&item.id))
            .filter_map(|item| Some((canonical_location(&item.original_path()).ok()?, item)))
            .collect();
        for original in originals {
            let mut matches = added.iter().filter(|(path, _)| paths_equal(path, original));
            if let Some((_, recycled)) = matches.next()
                && matches.next().is_none()
            {
                receipts.push(TrashedItem {
                    original: original.clone(),
                    recycled: Some(recycled.clone()),
                    displaced_at: None,
                });
            }
        }
    }
    result
}

#[cfg(not(any(target_os = "macos", all(windows, not(test)))))]
pub(super) fn move_batch(
    paths: &[PathBuf],
    _: &[PathBuf],
    _: &mut Vec<TrashedItem>,
) -> io::Result<()> {
    move_to_trash(paths, TrashPurpose::UserRequest)
}
