//! Window tests, grouped by area. Helpers that several areas share live here.

use super::*;
use explorie_native_services::{
    AppInfo, AudioBackend, AudioPlayback, FinderTagsBackend, PlatformActionsBackend,
    RemoteControlRequest, RemoteDriveBackend, RemoteDriveProcess, RemoteMountRequest,
    RemoteProcessStatus, ResourcePaths, ServiceContext, VideoBackend, VideoPlayback,
};
use gpui::{KeyBinding, Keystroke, TestAppContext};
use std::fs;
use std::path::Path;
use std::sync::{Arc, Mutex};
use uuid::Uuid;

mod dialogs;
mod file_operations;
mod listing;
mod menus_and_shortcuts;
mod previews;
mod remote_drives;
mod settings;
mod smart_folders;
mod undo_and_recovery;
mod volumes;
mod watching;
mod window_chrome;
mod workspaces;

pub(crate) fn fixture_dir() -> PathBuf {
    let path = std::env::temp_dir().join(format!(
        "explorie-gpui-fixture-{}-{}",
        std::process::id(),
        Uuid::new_v4()
    ));
    fs::create_dir(&path).unwrap();
    #[cfg(target_os = "macos")]
    let path = path.canonicalize().unwrap();
    path
}

/// Removes a fixture directory. On Windows a file sent to the Recycle Bin or a
/// directory watch can hold a handle for a moment after an operation has
/// finished, so deletion is retried briefly there.
/// How long a test polls for background work (file operations, previews,
/// archive jobs) before giving up. Generous, because parallel test processes
/// on a loaded CI runner can make that work far slower than on a laptop.
pub(crate) const POLL_TIMEOUT: Duration = Duration::from_secs(30);

/// The empty-space context menu: create here, paste when the clipboard holds
/// files, then actions on the folder itself.
pub(crate) fn empty_space_menu(paste: bool) -> Vec<(ContextMenuAction, bool)> {
    let mut actions = vec![
        (ContextMenuAction::NewFolder, false),
        (ContextMenuAction::NewFile, false),
    ];
    if paste {
        actions.push((ContextMenuAction::Paste, true));
    }
    actions.push((ContextMenuAction::OpenTerminal, true));
    actions.push((ContextMenuAction::CopyPath, false));
    actions
}

pub(crate) fn remove_fixture(path: &Path) {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        match fs::remove_dir_all(path) {
            Ok(()) => return,
            // A background writer (a session flush, a thumbnail) can add a
            // file while the tree is being removed, and Windows keeps files
            // locked briefly after their handles close.
            Err(error)
                if Instant::now() < deadline
                    && (error.kind() == std::io::ErrorKind::DirectoryNotEmpty
                        || (cfg!(windows)
                            && error.kind() == std::io::ErrorKind::PermissionDenied)) =>
            {
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(error) => panic!("failed to remove {}: {error}", path.display()),
        }
    }
}

/// The name Keep Both gives the first copy of `name` on this platform.
pub(crate) fn kept_name(name: &str) -> PathBuf {
    PathBuf::from(explorie_core::numbered_name(
        std::ffi::OsStr::new(name),
        explorie_core::FIRST_CONFLICT_NUMBER,
        true,
    ))
}

pub(crate) fn secondary_keystroke(keys: &str) -> Keystroke {
    let modifier = if cfg!(target_os = "macos") {
        "cmd"
    } else {
        "ctrl"
    };
    Keystroke::parse(&format!("{modifier}-{keys}")).unwrap()
}

pub(crate) fn absolute_entry(path: PathBuf) -> FileEntry {
    FileEntry {
        id: Uuid::new_v4(),
        path,
        size: 0,
        modified: SystemTime::UNIX_EPOCH,
        created: None,
        permissions: None,
        hidden: false,
        is_dir: false,
        custom: std::collections::HashMap::new(),
        is_symlink: false,
        is_junction: false,
        link_target: None,
        has_xattrs: false,
        is_package: false,
        link_target_is_dir: false,
        is_cloud_placeholder: false,
        tags: Vec::new(),
    }
}

pub(crate) fn metadata_entry(path: PathBuf) -> FileEntry {
    let metadata = fs::metadata(&path).unwrap();
    let mut entry = absolute_entry(path);
    entry.size = metadata.len();
    entry.modified = metadata.modified().unwrap();
    entry
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum RecordedPlatformAction {
    Open(PathBuf),
    Reveal(PathBuf),
    OpenWith(PathBuf, String),
    AppsForFile(PathBuf),
}

#[derive(Default)]
struct FakePlatformActionsState {
    actions: Vec<RecordedPlatformAction>,
    fail_next: Option<&'static str>,
}

#[derive(Clone, Default)]
struct FakePlatformActionsBackend {
    state: Arc<Mutex<FakePlatformActionsState>>,
}

impl FakePlatformActionsBackend {
    fn record(&self, name: &'static str, action: RecordedPlatformAction) -> std::io::Result<()> {
        let mut state = self.state.lock().unwrap();
        if state.fail_next.take() == Some(name) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                format!("fake {name} denied"),
            ));
        }
        state.actions.push(action);
        Ok(())
    }
}

impl PlatformActionsBackend for FakePlatformActionsBackend {
    fn open(&self, path: &Path) -> std::io::Result<()> {
        self.record("open", RecordedPlatformAction::Open(path.to_path_buf()))
    }

    fn reveal(&self, path: &Path) -> std::io::Result<()> {
        self.record("reveal", RecordedPlatformAction::Reveal(path.to_path_buf()))
    }

    fn open_with(&self, path: &Path, app_name: &str) -> std::io::Result<()> {
        self.record(
            "open_with",
            RecordedPlatformAction::OpenWith(path.to_path_buf(), app_name.to_string()),
        )
    }

    fn apps_for_file(&self, path: &Path) -> std::io::Result<Vec<AppInfo>> {
        self.record(
            "apps_for_file",
            RecordedPlatformAction::AppsForFile(path.to_path_buf()),
        )?;
        Ok(vec![AppInfo {
            name: "Fixture App".to_string(),
            path: PathBuf::from("/Applications/Fixture.app"),
            bundle_id: Some("dev.explorie.fixture".to_string()),
            is_default: false,
        }])
    }
}

#[derive(Clone, Default)]
struct FakeGpuiRemoteBackend {
    state: Arc<Mutex<FakeGpuiRemoteState>>,
}

#[derive(Default)]
struct FakeGpuiRemoteState {
    start_attempts: usize,
    started: usize,
    stopped: usize,
    pending_uploads: u64,
    quit_requested: bool,
    fail_start: bool,
    fail_starts_remaining: usize,
}

struct FakeGpuiRemoteProcess {
    state: Arc<Mutex<FakeGpuiRemoteState>>,
    alive: bool,
}

impl RemoteDriveProcess for FakeGpuiRemoteProcess {
    fn try_wait(&mut self) -> ServiceResult<Option<RemoteProcessStatus>> {
        if self.alive && self.state.lock().unwrap().quit_requested {
            self.alive = false;
            self.state.lock().unwrap().stopped += 1;
        }
        Ok((!self.alive).then_some(RemoteProcessStatus {
            success: true,
            code: Some(0),
        }))
    }

    fn wait(&mut self) -> ServiceResult<RemoteProcessStatus> {
        if self.alive {
            self.alive = false;
            self.state.lock().unwrap().stopped += 1;
        }
        Ok(RemoteProcessStatus {
            success: true,
            code: Some(0),
        })
    }

    fn kill(&mut self) -> ServiceResult<()> {
        self.wait().map(|_| ())
    }
}

impl RemoteDriveBackend for FakeGpuiRemoteBackend {
    fn find_rclone(&self, _resources: &ResourcePaths) -> Option<PathBuf> {
        Some(PathBuf::from("fake-rclone"))
    }

    fn rclone_version(&self, _rclone: &Path) -> ServiceResult<String> {
        Ok("fake-rclone 1.0".to_string())
    }

    fn list_remotes(&self, _rclone: &Path) -> ServiceResult<Vec<String>> {
        Ok(vec!["cloud".to_string(), "backup".to_string()])
    }

    fn ensure_capabilities(&self, _rclone: &Path) -> ServiceResult<()> {
        Ok(())
    }

    fn winfsp_available(&self) -> Option<bool> {
        cfg!(windows).then_some(true)
    }

    fn occupied_mount_targets(&self) -> Vec<String> {
        Vec::new()
    }

    fn helper_status(&self) -> Option<String> {
        cfg!(target_os = "macos").then(|| "enabled".to_string())
    }

    fn configure(&self, _rclone: &Path, _resources: &ResourcePaths) -> ServiceResult<()> {
        Ok(())
    }

    fn start_mount(
        &self,
        _request: &RemoteMountRequest,
    ) -> ServiceResult<Box<dyn RemoteDriveProcess>> {
        let mut state = self.state.lock().unwrap();
        state.start_attempts += 1;
        if state.fail_start || state.fail_starts_remaining > 0 {
            state.fail_starts_remaining = state.fail_starts_remaining.saturating_sub(1);
            return Err(
                ServiceError::new(ErrorCode::RemoteUnavailable, "fake remote is offline")
                    .retryable(true),
            );
        }
        state.started += 1;
        state.quit_requested = false;
        drop(state);
        Ok(Box::new(FakeGpuiRemoteProcess {
            state: Arc::clone(&self.state),
            alive: true,
        }))
    }

    fn remote_control(&self, request: &RemoteControlRequest) -> ServiceResult<serde_json::Value> {
        match request.endpoint.as_str() {
            "rc/noopauth" => Ok(serde_json::json!({})),
            "vfs/stats" => Ok(serde_json::json!({
                "diskCache": {
                    "uploadsQueued": self.state.lock().unwrap().pending_uploads,
                    "uploadsInProgress": 0,
                    "erroredFiles": 0
                }
            })),
            "core/quit" => {
                self.state.lock().unwrap().quit_requested = true;
                Ok(serde_json::json!({}))
            }
            endpoint => Err(ServiceError::new(
                ErrorCode::Unsupported,
                format!("unexpected fake endpoint: {endpoint}"),
            )),
        }
    }

    fn mount_helper(&self, _id: &str, _volume_name: &str, _port: u16) -> ServiceResult<()> {
        Ok(())
    }

    fn unmount_helper(&self, _id: &str, _volume_name: &str, _force: bool) -> ServiceResult<()> {
        Ok(())
    }

    fn install_winfsp(&self, _context: &ServiceContext) -> ServiceResult<()> {
        Ok(())
    }

    fn register_helper(&self) -> ServiceResult<String> {
        Ok("enabled".to_string())
    }

    fn unregister_helper(&self) -> ServiceResult<()> {
        Ok(())
    }

    fn open_helper_settings(&self) -> ServiceResult<()> {
        Ok(())
    }
}

fn unused_remote_mount_target() -> String {
    if cfg!(windows) {
        (b'D'..=b'Z')
            .map(|letter| format!("{}:", char::from(letter)))
            .find(|target| !Path::new(&format!("{target}\\")).exists())
            .unwrap_or_else(|| "Z:".to_string())
    } else {
        format!("Explorie Test {}", std::process::id())
    }
}

fn remote_profile(id: &str) -> RemoteDriveProfile {
    RemoteDriveProfile {
        id: id.to_string(),
        name: "Projects".to_string(),
        remote: "cloud".to_string(),
        remote_path: "work".to_string(),
        mount_target: unused_remote_mount_target(),
    }
}

/// Run the test executor until `done` holds, letting native blocking tasks
/// (listings) finish on their own threads.
fn wait_for_view(
    view: &Entity<DirectoryWindow>,
    cx: &mut gpui::VisualTestContext,
    what: &str,
    mut done: impl FnMut(&DirectoryWindow) -> bool,
) {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        cx.run_until_parked();
        if view.update(cx, |view, _| done(view)) {
            return;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn fixture_entry(name: &str) -> FileEntry {
    FileEntry {
        id: Uuid::new_v4(),
        path: PathBuf::from("sample").join(name),
        size: 0,
        modified: SystemTime::UNIX_EPOCH,
        created: None,
        permissions: None,
        hidden: false,
        is_dir: false,
        custom: std::collections::HashMap::new(),
        is_symlink: false,
        is_junction: false,
        link_target: None,
        has_xattrs: false,
        is_package: false,
        link_target_is_dir: false,
        is_cloud_placeholder: false,
        tags: Vec::new(),
    }
}
