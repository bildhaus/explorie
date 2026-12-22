//! One-way folder comparison. A scan never writes; only explicitly selected
//! files from that scan are eligible for publication.

use crate::listing::{is_hidden_or_system, is_link_or_reparse_point};
use crate::{ErrorCode, ServiceError, ServiceResult, mutations::is_macos_system_root_alias};
use explorie_core::{SyncedCopy, is_cloud_placeholder};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashSet};
use std::fs::{self, Metadata};
use std::io::{self, Read};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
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

/// One file a sync wrote.
#[derive(Clone, Debug)]
struct SyncedFile {
    /// Its row in the plan.
    index: usize,
    copy: SyncedCopy,
}

/// What a sync changed, so it can be undone, and redone from the same plan.
#[derive(Clone, Debug)]
pub struct FolderSyncReceipt {
    plan: Arc<FolderSyncPlan>,
    files: Vec<SyncedFile>,
    created_folders: Vec<PathBuf>,
}

impl FolderSyncReceipt {
    pub fn len(&self) -> usize {
        self.files.len()
    }

    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

    /// Whether every replaced file can be found in the Trash again.
    pub fn undoable(&self) -> bool {
        self.files.iter().all(|file| file.copy.undoable())
    }

    pub fn plan(&self) -> &Arc<FolderSyncPlan> {
        &self.plan
    }

    /// The plan rows this sync wrote.
    pub fn selected(&self) -> Vec<usize> {
        self.files.iter().map(|file| file.index).collect()
    }

    pub fn first_target(&self) -> Option<PathBuf> {
        self.files.first().map(|file| self.target(file))
    }

    /// Forget files that were already undone.
    pub fn forget_first(&mut self, count: usize) {
        self.files.drain(..count.min(self.files.len()));
    }

    pub fn estimated_bytes(&self) -> usize {
        let plan = self.plan.entries.iter().map(|entry| {
            std::mem::size_of::<FolderSyncEntry>()
                + entry.relative.as_os_str().len()
                + entry.detail.len()
        });
        let files = self.files.iter().map(|file| file.copy.estimated_bytes());
        plan.chain(files).sum()
    }

    fn target(&self, file: &SyncedFile) -> PathBuf {
        let relative = &self.plan.entries[file.index].relative;
        self.plan.destination.join(relative)
    }

    fn with_target<T>(
        &self,
        index: usize,
        action: impl FnOnce(&SyncedCopy, &Path) -> io::Result<T>,
    ) -> ServiceResult<T> {
        let file = &self.files[index];
        let relative = &self.plan.entries[file.index].relative;
        check_parents(&self.plan.destination, relative, false)
            .and_then(|()| action(&file.copy, &self.target(file)))
            .map_err(|error| {
                let mut error = ServiceError::from(error);
                error.message = format!("{}: {}", relative.display(), error.message);
                error
            })
    }

    /// Check every file before undo moves the first one.
    pub(crate) fn check_undo(&self) -> ServiceResult<()> {
        (0..self.files.len()).try_for_each(|index| self.with_target(index, SyncedCopy::check))
    }

    pub(crate) fn undo_file(&self, index: usize) -> ServiceResult<()> {
        self.with_target(index, SyncedCopy::undo)
    }

    /// Remove the folders this sync created, unless something else is in them.
    pub(crate) fn remove_created_folders(&self) {
        for folder in self.created_folders.iter().rev() {
            let _ = fs::remove_dir(folder);
        }
    }
}

/// How far a sync got. Files before an error stay written and are in the
/// receipt.
#[derive(Clone, Debug)]
pub struct FolderSyncOutcome {
    pub receipt: FolderSyncReceipt,
    pub error: Option<ServiceError>,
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
    walk_parents(root, relative, create.then_some(&mut Vec::new()))
}

/// [`check_parents`], creating missing folders and recording them in `created`
/// when it is given.
fn walk_parents(
    root: &Path,
    relative: &Path,
    mut created: Option<&mut Vec<PathBuf>>,
) -> io::Result<()> {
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
                None => {
                    if let Some(created) = created.as_deref_mut() {
                        fs::create_dir(&path)?;
                        created.push(path.clone());
                    }
                }
                Some(_) => {}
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
    created_folders: &mut Vec<PathBuf>,
) -> io::Result<SyncedCopy> {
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
    walk_parents(&destination, relative, Some(created_folders))?;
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
    plan: &Arc<FolderSyncPlan>,
    selected: &[usize],
    cancelled: &AtomicBool,
    mut progress: impl FnMut(usize),
) -> FolderSyncOutcome {
    let mut receipt = FolderSyncReceipt {
        plan: Arc::clone(plan),
        files: Vec::new(),
        created_folders: Vec::new(),
    };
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
        let error = ServiceError::new(
            ErrorCode::InvalidInput,
            "Choose one or more available files",
        );
        return FolderSyncOutcome {
            receipt,
            error: Some(error),
        };
    }
    for (completed, &index) in selected.iter().enumerate() {
        let entry = &plan.entries[index];
        match apply_one(plan, entry, cancelled, &mut receipt.created_folders) {
            Ok(copy) => receipt.files.push(SyncedFile { index, copy }),
            Err(error) => {
                let mut error = ServiceError::from(error);
                error.message = format!(
                    "{completed} of {} completed. {}: {}",
                    selected.len(),
                    entry.relative.display(),
                    error.message
                );
                return FolderSyncOutcome {
                    receipt,
                    error: Some(error),
                };
            }
        }
        progress(completed + 1);
    }
    FolderSyncOutcome {
        receipt,
        error: None,
    }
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

    fn scan(left: &Path, right: &Path) -> Arc<FolderSyncPlan> {
        Arc::new(scan_folder_sync(left, right, &AtomicBool::new(false), |_| {}).unwrap())
    }

    fn apply(
        plan: &Arc<FolderSyncPlan>,
        selected: &[usize],
        cancelled: &AtomicBool,
    ) -> ServiceResult<usize> {
        let outcome = apply_folder_sync(plan, selected, cancelled, |_| {});
        outcome.error.map_or(Ok(outcome.receipt.len()), Err)
    }

    #[test]
    fn undo_checks_every_file_before_it_moves_any() {
        let (_root, left, right) = fixture();
        fs::create_dir_all(left.join("a/b")).unwrap();
        fs::write(left.join("a/b/one"), "1").unwrap();
        fs::write(left.join("two"), "2").unwrap();
        let plan = scan(&left, &right);
        let outcome = apply_folder_sync(&plan, &[0, 1], &AtomicBool::new(false), |_| {});
        assert!(outcome.error.is_none());
        let receipt = outcome.receipt;
        assert_eq!(receipt.selected(), [0, 1]);
        assert!(receipt.undoable());
        let destination = fs::canonicalize(&right).unwrap();
        assert_eq!(
            receipt.created_folders,
            [destination.join("a"), destination.join("a/b")]
        );
        receipt.check_undo().unwrap();

        fs::write(right.join("two"), "edited").unwrap();
        let error = receipt.check_undo().unwrap_err();
        assert_eq!(error.code, ErrorCode::Conflict);
        assert!(error.message.starts_with("two: "), "{error}");
        assert!(right.join("a/b/one").exists());

        // Created folders go only when nothing is left in them.
        receipt.remove_created_folders();
        assert!(right.join("a/b/one").exists());
        fs::remove_file(right.join("a/b/one")).unwrap();
        receipt.remove_created_folders();
        assert!(!right.join("a").exists());
    }

    /// Uses the real Trash, and removes what it put there.
    #[cfg(target_os = "macos")]
    #[test]
    #[ignore = "moves files through the user's Trash"]
    fn sync_undo_and_redo_round_trip_through_the_system_trash() {
        let (_root, left, right) = fixture();
        let name = format!("explorie-sync-undo-{}.txt", uuid::Uuid::new_v4());
        fs::write(left.join(&name), "new").unwrap();
        fs::write(right.join(&name), "previous").unwrap();
        let plan = scan(&left, &right);
        for _ in 0..2 {
            let outcome = apply_folder_sync(&plan, &[0], &AtomicBool::new(false), |_| {});
            assert!(outcome.error.is_none(), "{:?}", outcome.error);
            assert!(outcome.receipt.undoable());
            assert_eq!(fs::read(right.join(&name)).unwrap(), b"new");
            outcome.receipt.check_undo().unwrap();
            outcome.receipt.undo_file(0).unwrap();
            assert_eq!(fs::read(right.join(&name)).unwrap(), b"previous");
        }
        let trash = dirs::home_dir().unwrap().join(".Trash");
        let stem = name.trim_end_matches(".txt");
        for entry in fs::read_dir(trash).into_iter().flatten().flatten() {
            if entry.file_name().to_string_lossy().starts_with(stem) {
                fs::remove_file(entry.path()).unwrap();
            }
        }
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
            assert!(apply(&plan, &[selected, invalid], &cancelled).is_err());
            assert!(!right.join("a").exists());
        }
        assert_eq!(apply(&plan, &[selected], &cancelled).unwrap(), 1);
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
        assert!(apply(&absent, &[0], &cancelled).is_err());
        let existing = scan(&left, &right);
        fs::write(&target, "odd").unwrap();
        assert!(apply(&existing, &[0], &cancelled).is_err());
        assert_eq!(fs::read(&target).unwrap(), b"odd");
        fs::remove_file(&target).unwrap();
        fs::write(&source, "now").unwrap();
        assert!(apply(&absent, &[0], &cancelled).is_err());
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
        let outcome = apply_folder_sync(&plan, &[0, 1], &cancelled, |_| {
            cancelled.store(true, Ordering::Release)
        });
        // The finished file can still be undone.
        assert_eq!(outcome.receipt.selected(), [0]);
        let err = outcome.error.unwrap();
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
        assert!(apply(&plan, &[0], &AtomicBool::new(false)).is_err());
        assert!(!outside.join("a").exists());
        assert!(
            scan_folder_sync(&left.join("link"), &right, &AtomicBool::new(false), |_| {}).is_err()
        );
    }
}
