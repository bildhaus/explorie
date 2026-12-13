//! One-way folder comparison. A scan never writes; only explicitly selected
//! files from that scan are eligible for publication.

use crate::listing::{is_hidden_or_system, is_link_or_reparse_point};
use crate::{ErrorCode, ServiceError, ServiceResult, mutations::is_macos_system_root_alias};
use explorie_core::is_cloud_placeholder;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashSet};
use std::fs::{self, Metadata};
use std::io::{self, Read};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

type DigestBytes = [u8; 32];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FolderSyncKind {
    Copy,
    Replace,
    DestinationOnly,
    Skipped,
    Error,
}

impl FolderSyncKind {
    pub fn selectable(self) -> bool {
        matches!(self, Self::Copy | Self::Replace)
    }
}

#[derive(Clone, Debug)]
pub struct FolderSyncEntry {
    pub relative: PathBuf,
    pub kind: FolderSyncKind,
    pub bytes: u64,
    pub detail: String,
    source_hash: Option<DigestBytes>,
    destination_hash: Option<DigestBytes>,
}

#[derive(Clone, Debug)]
pub struct FolderSyncPlan {
    pub source: PathBuf,
    pub destination: PathBuf,
    pub entries: Vec<FolderSyncEntry>,
    pub identical: usize,
}

fn check_cancelled(cancelled: &AtomicBool) -> io::Result<()> {
    if cancelled.load(Ordering::Acquire) {
        return Err(io::Error::new(
            io::ErrorKind::Interrupted,
            "Folder sync cancelled",
        ));
    }
    Ok(())
}

fn unsupported(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::Unsupported, message)
}

fn check_local(metadata: &Metadata) -> io::Result<()> {
    if is_link_or_reparse_point(metadata) {
        return Err(unsupported("Symbolic link or junction"));
    }
    if is_cloud_placeholder(metadata) {
        return Err(unsupported("Cloud-only item"));
    }
    if !metadata.is_dir() && !metadata.is_file() {
        return Err(unsupported("Special filesystem entry"));
    }
    Ok(())
}

fn check_visible(metadata: &Metadata) -> io::Result<()> {
    check_local(metadata)?;
    if is_hidden_or_system(metadata) {
        return Err(unsupported("Hidden item or system item"));
    }
    Ok(())
}

fn check_root(path: &Path) -> io::Result<()> {
    if !path.is_absolute() || path.components().any(|c| c == Component::ParentDir) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Choose an absolute folder path",
        ));
    }
    for ancestor in path.ancestors().collect::<Vec<_>>().into_iter().rev() {
        let metadata = fs::symlink_metadata(ancestor)?;
        if is_link_or_reparse_point(&metadata)
            && ancestor != path
            && is_macos_system_root_alias(ancestor)
        {
            continue;
        }
        check_local(&metadata)?;
        if !metadata.is_dir() {
            return Err(unsupported("Expected a folder"));
        }
    }
    Ok(())
}

fn roots(source: &Path, destination: &Path) -> io::Result<(PathBuf, PathBuf)> {
    check_root(source)?;
    check_root(destination)?;
    let source = fs::canonicalize(source)?;
    let destination = fs::canonicalize(destination)?;
    if explorie_core::path_starts_with(&source, &destination)
        || explorie_core::path_starts_with(&destination, &source)
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Choose separate, non-nested folders",
        ));
    }
    Ok((source, destination))
}

fn inspect(path: &Path) -> io::Result<Option<Metadata>> {
    match fs::symlink_metadata(path) {
        Ok(metadata) => {
            check_visible(&metadata)?;
            Ok(Some(metadata))
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

/// Check each parent before touching the next one. In particular, never use
/// create_dir_all across a path that may now contain a link.
fn check_parents(root: &Path, relative: &Path, create: bool) -> io::Result<()> {
    check_root(root)?;
    let mut path = root.to_path_buf();
    let mut components = relative.components().peekable();
    while let Some(component) = components.next() {
        let Component::Normal(name) = component else {
            return Err(unsupported("Invalid relative path"));
        };
        if name.as_encoded_bytes().starts_with(b".") {
            return Err(unsupported("Hidden item"));
        }
        if components.peek().is_some() {
            path.push(name);
            match inspect(&path)? {
                Some(metadata) if !metadata.is_dir() => {
                    return Err(unsupported("Parent is not a folder"));
                }
                None if create => fs::create_dir(&path)?,
                _ => {}
            }
        }
    }
    Ok(())
}

fn hash(path: &Path, cancelled: &AtomicBool) -> io::Result<DigestBytes> {
    check_cancelled(cancelled)?;
    let before = fs::symlink_metadata(path)?;
    check_visible(&before)?;
    if !before.is_file() {
        return Err(unsupported("Expected a local file"));
    }
    let mut file = explorie_core::open_source_file(path)?;
    check_local(&file.metadata()?)?;
    let mut hash = Sha256::new();
    let mut buffer = [0; 64 * 1024];
    let mut bytes = 0;
    loop {
        check_cancelled(cancelled)?;
        let n = file.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        hash.update(&buffer[..n]);
        bytes += n as u64;
    }
    let after = fs::symlink_metadata(path)?;
    check_visible(&after)?;
    if before.len() != bytes || after.len() != bytes || before.modified()? != after.modified()? {
        return Err(io::Error::other("File changed while hashing. Scan again."));
    }
    Ok(hash.finalize().into())
}

/// Return None for equal files and folders whose children were queued.
fn compare(
    plan: &mut FolderSyncPlan,
    relative: &Path,
    expected: [bool; 2],
    pending: &mut Vec<(PathBuf, [bool; 2])>,
    cancelled: &AtomicBool,
) -> io::Result<Option<FolderSyncEntry>> {
    check_parents(&plan.source, relative, false)?;
    check_parents(&plan.destination, relative, false)?;
    let source = plan.source.join(relative);
    let destination = plan.destination.join(relative);
    let left = inspect(&source)?;
    let right = inspect(&destination)?;
    if [left.is_some(), right.is_some()] != expected {
        return Err(io::Error::other(
            "Name changed during scan or differs in letter case",
        ));
    }
    let metadata = left
        .as_ref()
        .or(right.as_ref())
        .expect("queued on at least one side");
    if right
        .as_ref()
        .is_some_and(|m| m.is_dir() != metadata.is_dir())
    {
        return Err(unsupported("File and folder have the same name"));
    }
    if metadata.is_dir() {
        let mut names = BTreeMap::new();
        for (side, path) in [source, destination].into_iter().enumerate() {
            if expected[side] {
                for child in fs::read_dir(path)? {
                    check_cancelled(cancelled)?;
                    names.entry(child?.file_name()).or_insert([false; 2])[side] = true;
                }
            }
        }
        pending.extend(
            names
                .into_iter()
                .rev()
                .map(|(name, sides)| (relative.join(name), sides)),
        );
        return Ok(None);
    }

    let mut entry = FolderSyncEntry {
        relative: relative.to_path_buf(),
        kind: FolderSyncKind::DestinationOnly,
        bytes: metadata.len(),
        detail: String::new(),
        source_hash: None,
        destination_hash: None,
    };
    if left.is_some() {
        entry.source_hash = Some(hash(&source, cancelled)?);
        if right.is_some() {
            entry.destination_hash = Some(hash(&destination, cancelled)?);
            if entry.source_hash == entry.destination_hash {
                plan.identical += 1;
                return Ok(None);
            }
            entry.kind = FolderSyncKind::Replace;
        } else {
            entry.kind = FolderSyncKind::Copy;
        }
    }
    Ok(Some(entry))
}

pub fn scan_folder_sync(
    source: &Path,
    destination: &Path,
    cancelled: &AtomicBool,
    mut progress: impl FnMut(usize),
) -> ServiceResult<FolderSyncPlan> {
    check_cancelled(cancelled)?;
    let (source, destination) = roots(source, destination)?;
    let mut plan = FolderSyncPlan {
        source,
        destination,
        entries: Vec::new(),
        identical: 0,
    };
    let mut pending = vec![(PathBuf::new(), [true, true])];
    let mut visited = 0;
    while let Some((relative, expected)) = pending.pop() {
        check_cancelled(cancelled)?;
        match compare(&mut plan, &relative, expected, &mut pending, cancelled) {
            Ok(Some(entry)) => plan.entries.push(entry),
            Ok(None) => {}
            Err(error)
                if relative.as_os_str().is_empty()
                    || error.kind() == io::ErrorKind::Interrupted =>
            {
                return Err(error.into());
            }
            Err(error) => plan.entries.push(FolderSyncEntry {
                relative,
                kind: if error.kind() == io::ErrorKind::Unsupported {
                    FolderSyncKind::Skipped
                } else {
                    FolderSyncKind::Error
                },
                bytes: 0,
                detail: error.to_string(),
                source_hash: None,
                destination_hash: None,
            }),
        }
        visited += 1;
        progress(visited);
    }
    check_cancelled(cancelled)?;
    Ok(plan)
}

fn require_same(actual: Option<DigestBytes>, expected: Option<DigestBytes>) -> io::Result<()> {
    if actual != expected {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "File changed since comparison. Scan again.",
        ));
    }
    Ok(())
}

fn apply_one(
    plan: &FolderSyncPlan,
    entry: &FolderSyncEntry,
    cancelled: &AtomicBool,
) -> io::Result<()> {
    check_cancelled(cancelled)?;
    let (source, destination) = roots(&plan.source, &plan.destination)?;
    let relative = &entry.relative;
    check_parents(&source, relative, false)?;
    check_parents(&destination, relative, false)?;
    let from = source.join(relative);
    let to = destination.join(relative);
    require_same(Some(hash(&from, cancelled)?), entry.source_hash)?;
    let current = inspect(&to)?.map(|_| hash(&to, cancelled)).transpose()?;
    require_same(current, entry.destination_hash)?;
    check_cancelled(cancelled)?;
    check_parents(&source, relative, false)?;
    check_parents(&destination, relative, true)?;
    explorie_core::copy_file_for_sync(
        &from,
        &to,
        cancelled,
        entry.destination_hash.is_some(),
        |stage| {
            check_parents(&destination, relative, false)?;
            require_same(Some(hash(stage, cancelled)?), entry.source_hash)?;
            check_parents(&destination, relative, false)
        },
        |backup| {
            require_same(Some(hash(backup, cancelled)?), entry.destination_hash)?;
            check_parents(&destination, relative, false)
        },
    )
}

/// Apply only the requested row indices. Stop on the first error and name the
/// partial result, so a subsequent scan can review exactly what remains.
pub fn apply_folder_sync(
    plan: &FolderSyncPlan,
    selected: &[usize],
    cancelled: &AtomicBool,
    mut progress: impl FnMut(usize),
) -> ServiceResult<usize> {
    let mut seen = HashSet::new();
    if selected.is_empty()
        || selected.iter().any(|&index| {
            !seen.insert(index)
                || !plan
                    .entries
                    .get(index)
                    .is_some_and(|entry| entry.kind.selectable())
        })
    {
        return Err(ServiceError::new(
            ErrorCode::InvalidInput,
            "Choose one or more available files",
        ));
    }
    for (completed, &index) in selected.iter().enumerate() {
        let entry = &plan.entries[index];
        if let Err(error) = apply_one(plan, entry, cancelled) {
            let mut error = ServiceError::from(error);
            error.message = format!(
                "{completed} of {} completed. {}: {}",
                selected.len(),
                entry.relative.display(),
                error.message
            );
            return Err(error);
        }
        progress(completed + 1);
    }
    Ok(selected.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::{TempDir, tempdir};

    fn fixture() -> (TempDir, PathBuf, PathBuf) {
        let root = tempdir().unwrap();
        let left = root.path().join("left");
        let right = root.path().join("right");
        fs::create_dir(&left).unwrap();
        fs::create_dir(&right).unwrap();
        (root, left, right)
    }

    fn scan(left: &Path, right: &Path) -> FolderSyncPlan {
        scan_folder_sync(left, right, &AtomicBool::new(false), |_| {}).unwrap()
    }

    #[test]
    fn recursive_dry_run_compares_bytes_and_only_copies_selected_files() {
        let (_root, left, right) = fixture();
        fs::create_dir_all(left.join("a/b")).unwrap();
        fs::write(left.join("a/b/report"), "copy").unwrap();
        fs::write(left.join("other"), "skip").unwrap();
        fs::write(left.join("changed"), "abc").unwrap();
        fs::write(right.join("changed"), "def").unwrap();
        fs::write(right.join("only"), "keep").unwrap();
        for dir in [&left, &right] {
            fs::write(dir.join("same"), "identical").unwrap();
            fs::write(dir.join(".explorie.json"), "{}").unwrap();
        }
        fs::create_dir(left.join("conflict")).unwrap();
        fs::write(right.join("conflict"), "keep").unwrap();
        let plan = scan(&left, &right);
        assert!(!right.join("a").exists());
        assert_eq!(plan.identical, 1);
        let row = |path: &str| {
            plan.entries
                .iter()
                .position(|entry| entry.relative == Path::new(path))
                .unwrap()
        };
        let kind = |path| plan.entries[row(path)].kind;
        assert_eq!(kind("changed"), FolderSyncKind::Replace);
        assert_eq!(kind("only"), FolderSyncKind::DestinationOnly);
        assert_eq!(kind(".explorie.json"), FolderSyncKind::Skipped);
        assert_eq!(kind("conflict"), FolderSyncKind::Skipped);
        assert_eq!(kind("a/b/report"), FolderSyncKind::Copy);
        let selected = row("a/b/report");
        let cancelled = AtomicBool::new(false);
        for invalid in [row("only"), row("conflict"), selected, usize::MAX] {
            assert!(apply_folder_sync(&plan, &[selected, invalid], &cancelled, |_| {}).is_err());
            assert!(!right.join("a").exists());
        }
        assert_eq!(
            apply_folder_sync(&plan, &[selected], &cancelled, |_| {}).unwrap(),
            1
        );
        assert_eq!(fs::read(right.join("a/b/report")).unwrap(), b"copy");
        assert_eq!(fs::read(right.join("changed")).unwrap(), b"def");
        assert_eq!(fs::read(right.join("only")).unwrap(), b"keep");
        assert!(!right.join("other").exists());
    }

    #[test]
    fn stale_contents_block_copy_and_replacement_including_same_size_edits() {
        let (_root, left, right) = fixture();
        let source = left.join("file");
        let target = right.join("file");
        let cancelled = AtomicBool::new(false);
        fs::write(&source, "new").unwrap();
        let absent = scan(&left, &right);
        fs::write(&target, "old").unwrap();
        assert!(apply_folder_sync(&absent, &[0], &cancelled, |_| {}).is_err());
        let existing = scan(&left, &right);
        fs::write(&target, "odd").unwrap();
        assert!(apply_folder_sync(&existing, &[0], &cancelled, |_| {}).is_err());
        assert_eq!(fs::read(&target).unwrap(), b"odd");
        fs::remove_file(&target).unwrap();
        fs::write(&source, "now").unwrap();
        assert!(apply_folder_sync(&absent, &[0], &cancelled, |_| {}).is_err());
        assert!(!target.exists());
    }

    #[test]
    fn cancellation_and_nested_roots_are_safe() {
        let (_root, left, right) = fixture();
        let cancelled = AtomicBool::new(false);
        fs::write(left.join("first"), "1").unwrap();
        fs::write(left.join("second"), "2").unwrap();
        fs::create_dir(left.join("nested")).unwrap();
        assert!(scan_folder_sync(&left, &left.join("nested"), &cancelled, |_| {}).is_err());
        let err = scan_folder_sync(&left, &right, &cancelled, |_| {
            cancelled.store(true, Ordering::Release)
        })
        .unwrap_err();
        assert_eq!(err.code, ErrorCode::Cancelled);
        cancelled.store(false, Ordering::Release);
        let plan = scan(&left, &right);
        let err = apply_folder_sync(&plan, &[0, 1], &cancelled, |_| {
            cancelled.store(true, Ordering::Release)
        })
        .unwrap_err();
        assert_eq!(err.code, ErrorCode::Cancelled);
        assert!(err.message.contains("1 of 2"));
        assert!(right.join("first").exists());
        assert!(!right.join("second").exists());
    }

    #[cfg(unix)]
    #[test]
    fn skips_redirects_and_refuses_changed_parents() {
        use std::os::unix::fs::symlink;
        let (root, left, right) = fixture();
        let outside = root.path().join("outside");
        fs::create_dir(&outside).unwrap();
        symlink(&outside, left.join("link")).unwrap();
        fs::create_dir(left.join("dir")).unwrap();
        fs::write(left.join("dir/a"), "data").unwrap();
        let plan = scan(&left, &right);
        assert_eq!(plan.entries[1].kind, FolderSyncKind::Skipped);
        symlink(&outside, right.join("dir")).unwrap();
        assert!(apply_folder_sync(&plan, &[0], &AtomicBool::new(false), |_| {}).is_err());
        assert!(!outside.join("a").exists());
        assert!(
            scan_folder_sync(&left.join("link"), &right, &AtomicBool::new(false), |_| {}).is_err()
        );
    }
}
