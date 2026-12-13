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
    recycled: trash::TrashItem,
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
        let bytes = bytes + self.recycled.id.len() + self.original.as_os_str().len();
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
            if !paths_equal(
                &canonical_location(&self.recycled.original_path())?,
                &self.original,
            ) {
                return Err(io::Error::other("Original folder now points elsewhere"));
            }
            let mut item = self.recycled.clone();
            item.name = format!(".explorie-restore-{}", Uuid::new_v4()).into();
            let staged = item.original_path();
            trash::os_limited::restore_all([item]).map_err(io::Error::other)?;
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
        }
        #[cfg(not(any(target_os = "macos", windows)))]
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "Restore from the system Trash",
        ))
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

/// Follow the exact vnode through Finder's move, including name collisions
/// and external volumes. Keep Finder's Put Back metadata and batch behavior.
#[cfg(target_os = "macos")]
pub(super) fn move_batch(
    paths: &[PathBuf],
    originals: &[PathBuf],
    receipts: &mut Vec<TrashedItem>,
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
    let result = move_to_trash(paths, TrashPurpose::UserRequest);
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
                    recycled: recycled.clone(),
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
