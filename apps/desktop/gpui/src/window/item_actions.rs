//! `DirectoryWindow` behavior for everyday item actions: duplicate, copy
//! path, and open in terminal.

use crate::*;

impl DirectoryWindow {
    /// Duplicate the selection next to the originals ("note copy.txt"), as
    /// Finder's Duplicate does.
    pub(crate) fn duplicate_selected(&mut self, cx: &mut Context<Self>) {
        let paths = self.effective_selected_paths();
        self.duplicate_paths(paths, cx);
    }

    pub(crate) fn duplicate_paths(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        let by_parent = group_by_parent(paths);
        if by_parent.is_empty() {
            self.status_message = Some("Select an item to duplicate".to_string());
            cx.notify();
            return;
        }
        for (parent, sources) in by_parent {
            self.start_file_operation(
                FileOperationRequest {
                    kind: FileOperationKind::Copy,
                    sources,
                    destination: Some(parent),
                    conflict_policy: ConflictPolicy::Duplicate,
                },
                cx,
            );
        }
    }

    /// Copy the selected items' full paths as text, one per line. With
    /// nothing selected, the current folder's path is copied.
    pub(crate) fn copy_selected_paths_as_text(&mut self, cx: &mut Context<Self>) {
        let mut paths = self.effective_selected_paths();
        if paths.is_empty() {
            paths.push(self.browser.path().to_path_buf());
        }
        self.copy_paths_as_text(paths, cx);
    }

    pub(crate) fn copy_paths_as_text(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        if paths.is_empty() {
            return;
        }
        let text = paths_as_text(&paths);
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.status_message = Some(if paths.len() == 1 {
            format!("Copied path {}", paths[0].display())
        } else {
            format!("Copied {} paths", paths.len())
        });
        cx.notify();
    }

    /// Open the system terminal in the selected folder, or in the current
    /// folder when the selection is not exactly one folder.
    pub(crate) fn open_terminal_here(&mut self, cx: &mut Context<Self>) {
        let selected = self.effective_selected_entries();
        let directory = match selected.as_slice() {
            [entry] if is_folder_like(entry) => entry.path.clone(),
            _ => self.browser.path().to_path_buf(),
        };
        self.open_terminal_in(directory, cx);
    }

    pub(crate) fn open_terminal_in(&mut self, directory: PathBuf, cx: &mut Context<Self>) {
        let task = self.services.integration.open_terminal(directory.clone());
        let generation = self
            .begin_integration_action(format!("Opening a terminal in {}…", directory.display()));
        let task = cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |view, cx| {
                let status = Some(match result {
                    Ok(()) => format!("Opened a terminal in {}", directory.display()),
                    Err(error) => {
                        view.record_error("Open in Terminal failed", error.to_string());
                        format!(
                            "Unable to open a terminal in {}: {error}",
                            directory.display()
                        )
                    }
                });
                if view.system.integration_generation == generation {
                    view.status_message = status;
                }
                cx.notify();
            });
        });
        self.push_integration_task(task);
        cx.notify();
    }
}

/// Group paths by the folder that holds them, keeping first-seen order. A
/// column view or search selection can span several folders, and each item
/// is duplicated beside itself.
pub(crate) fn group_by_parent(paths: Vec<PathBuf>) -> Vec<(PathBuf, Vec<PathBuf>)> {
    let mut by_parent: Vec<(PathBuf, Vec<PathBuf>)> = Vec::new();
    for path in paths {
        let Some(parent) = path.parent().map(Path::to_path_buf) else {
            continue;
        };
        match by_parent.iter_mut().find(|(folder, _)| *folder == parent) {
            Some((_, sources)) => sources.push(path),
            None => by_parent.push((parent, vec![path])),
        }
    }
    by_parent
}

/// Paths as clipboard text, one per line.
pub(crate) fn paths_as_text(paths: &[PathBuf]) -> String {
    paths
        .iter()
        .map(|path| path.display().to_string())
        .collect::<Vec<_>>()
        .join("\n")
}
