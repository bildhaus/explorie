//! Duplicate, Copy Path, Open in Terminal and New File.

use std::fs;
use std::sync::{Arc, Mutex};

use explorie_native_services::{
    AppInfo, FileOperationState, PlatformActionsBackend, ResourcePaths, ServiceEvent,
};
use gpui::TestAppContext;

use super::tests::{POLL_TIMEOUT, fixture_dir, metadata_entry, remove_fixture};
use super::*;
use crate::file_clipboard::MemoryFileClipboard;

/// Records terminal launches instead of opening a real terminal.
#[derive(Clone, Default)]
struct TerminalRecorder {
    opened: Arc<Mutex<Vec<PathBuf>>>,
}

impl PlatformActionsBackend for TerminalRecorder {
    fn open(&self, _: &Path) -> std::io::Result<()> {
        Ok(())
    }

    fn reveal(&self, _: &Path) -> std::io::Result<()> {
        Ok(())
    }

    fn open_with(&self, _: &Path, _: &str) -> std::io::Result<()> {
        Ok(())
    }

    fn apps_for_file(&self, _: &Path) -> std::io::Result<Vec<AppInfo>> {
        Ok(Vec::new())
    }

    fn open_terminal(&self, directory: &Path) -> std::io::Result<()> {
        self.opened.lock().unwrap().push(directory.to_path_buf());
        Ok(())
    }
}

/// A window on `folder` with a private in-memory file clipboard.
fn open_window<'a>(
    cx: &'a mut TestAppContext,
    services: NativeServices,
    folder: &Path,
) -> (Entity<DirectoryWindow>, &'a mut gpui::VisualTestContext) {
    let folder = folder.to_path_buf();
    cx.add_window_view(move |_, cx| {
        let mut view = DirectoryWindow::new(folder, services, cx);
        view.clipboard.files = Rc::new(MemoryFileClipboard::default());
        view
    })
}

fn folder_entry(path: PathBuf) -> FileEntry {
    let mut entry = metadata_entry(path);
    entry.is_dir = true;
    entry
}

/// Names in `directory` that start with `prefix`, sorted.
fn names_starting_with(directory: &Path, prefix: &str) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(directory)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with(prefix))
        .collect();
    names.sort();
    names
}

#[gpui::test]
fn duplicate_copies_the_selection_beside_itself(cx: &mut TestAppContext) {
    let directory = fixture_dir();
    let file = directory.join("report.txt");
    fs::write(&file, "report").unwrap();
    let services = NativeServices::new(ResourcePaths::test(&directory));
    let events = services.subscribe_async();
    let (view, cx) = open_window(cx, services, &directory);

    view.update(cx, |view, cx| {
        view.browser
            .replace_entries(vec![metadata_entry(file.clone())]);
        view.execute_command(CommandId::Duplicate, cx);
        assert!(view.operations.latest().is_none(), "nothing is selected");
        assert_eq!(
            view.status_message.as_deref(),
            Some("Select an item to duplicate")
        );

        view.browser.select(file.clone());
        view.execute_command(CommandId::Duplicate, cx);
        let request = view.operations.latest().unwrap().request().clone();
        assert_eq!(request.kind, FileOperationKind::Copy);
        assert_eq!(request.sources, vec![file.clone()]);
        assert_eq!(request.destination.as_deref(), Some(directory.as_path()));
        assert_eq!(request.conflict_policy, ConflictPolicy::Duplicate);
    });
    let mut completed = false;
    for _ in 0..50 {
        let ServiceEvent::FileOperation(event) = pollster::block_on(events.next()) else {
            continue;
        };
        let state = event.state;
        view.update(cx, |view, cx| view.apply_file_operation_event(event, cx));
        if !matches!(state, FileOperationState::Running) {
            completed = matches!(state, FileOperationState::Completed);
            break;
        }
    }
    assert!(completed, "the duplicate finished");

    let names = names_starting_with(&directory, "report");
    assert_eq!(names.len(), 2, "the original and one copy: {names:?}");
    assert_eq!(fs::read_to_string(&file).unwrap(), "report");
    let copy = names.iter().find(|name| *name != "report.txt").unwrap();
    assert_eq!(fs::read_to_string(directory.join(copy)).unwrap(), "report");
    remove_fixture(&directory);
}

#[test]
fn duplicate_groups_a_selection_that_spans_folders() {
    let paths = vec![
        PathBuf::from("/a/one.txt"),
        PathBuf::from("/b/two.txt"),
        PathBuf::from("/a/three.txt"),
    ];
    assert_eq!(
        crate::window::item_actions::group_by_parent(paths),
        vec![
            (
                PathBuf::from("/a"),
                vec![PathBuf::from("/a/one.txt"), PathBuf::from("/a/three.txt")]
            ),
            (PathBuf::from("/b"), vec![PathBuf::from("/b/two.txt")]),
        ]
    );
}

#[gpui::test]
fn copy_path_puts_the_selection_or_the_folder_on_the_clipboard(cx: &mut TestAppContext) {
    let directory = fixture_dir();
    let file = directory.join("report.txt");
    fs::write(&file, "report").unwrap();
    let services = NativeServices::new(ResourcePaths::test(&directory));
    let (view, cx) = open_window(cx, services, &directory);
    let clipboard_text =
        |cx: &mut gpui::VisualTestContext| cx.read_from_clipboard().and_then(|item| item.text());

    view.update(cx, |view, cx| {
        view.browser
            .replace_entries(vec![metadata_entry(file.clone())]);
        view.browser.select(file.clone());
        view.execute_command(CommandId::CopyPath, cx);
    });
    assert_eq!(clipboard_text(cx), Some(file.display().to_string()));

    // With nothing selected the path is the folder being shown.
    view.update(cx, |view, cx| {
        view.browser.clear_selection();
        view.execute_command(CommandId::CopyPath, cx);
    });
    assert_eq!(clipboard_text(cx), Some(directory.display().to_string()));

    assert_eq!(
        crate::window::item_actions::paths_as_text(&[
            PathBuf::from("first.txt"),
            PathBuf::from("second.txt")
        ]),
        "first.txt\nsecond.txt"
    );
    remove_fixture(&directory);
}

#[gpui::test]
fn open_in_terminal_targets_the_selected_folder_else_the_current_one(cx: &mut TestAppContext) {
    let directory = fixture_dir();
    let folder = directory.join("project");
    fs::create_dir(&folder).unwrap();
    let file = directory.join("report.txt");
    fs::write(&file, "report").unwrap();
    let recorder = TerminalRecorder::default();
    let services = NativeServices::with_platform_actions_backend(
        ResourcePaths::test(&directory),
        Arc::new(recorder.clone()),
    );
    let (view, cx) = open_window(cx, services, &directory);
    view.update(cx, |view, _| {
        view.browser.replace_entries(vec![
            folder_entry(folder.clone()),
            metadata_entry(file.clone()),
        ]);
    });

    let mut expected = Vec::new();
    for (selection, target) in [
        (Some(folder.clone()), folder.clone()),
        (Some(file.clone()), directory.clone()),
        (None, directory.clone()),
    ] {
        expected.push(target);
        view.update(cx, |view, cx| {
            match selection {
                Some(path) => view.browser.select(path),
                None => view.browser.clear_selection(),
            }
            view.execute_command(CommandId::OpenTerminal, cx);
        });
        let poll_deadline = Instant::now() + POLL_TIMEOUT;
        while Instant::now() < poll_deadline {
            cx.run_until_parked();
            if recorder.opened.lock().unwrap().len() >= expected.len() {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(*recorder.opened.lock().unwrap(), expected);
    }
    remove_fixture(&directory);
}

#[gpui::test]
fn new_file_creates_an_empty_file_with_the_typed_name(cx: &mut TestAppContext) {
    let directory = fixture_dir();
    let services = NativeServices::new(ResourcePaths::test(&directory));
    let (view, cx) = open_window(cx, services, &directory);

    view.update(cx, |view, cx| {
        view.execute_command(CommandId::NewFile, cx);
        let prompt = view.mutation.prompt.as_mut().unwrap();
        assert_eq!(prompt.kind, MutationPromptKind::NewFile);
        assert_eq!(prompt.title(), "New File");
        prompt.input = "data.csv".to_string();
        view.submit_mutation_prompt(cx);
    });
    let poll_deadline = Instant::now() + POLL_TIMEOUT;
    while Instant::now() < poll_deadline {
        cx.run_until_parked();
        if view.update(cx, |view, _| !view.mutation.in_progress) {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }

    assert_eq!(fs::read(directory.join("data.csv")).unwrap(), b"");
    view.update(cx, |view, _| {
        assert!(view.mutation.prompt.is_none());
        assert!(
            view.status_message
                .as_deref()
                .is_some_and(|message| message.contains("Undo available"))
        );
    });
    remove_fixture(&directory);
}

#[gpui::test]
fn item_context_menus_offer_the_everyday_actions(cx: &mut TestAppContext) {
    let directory = fixture_dir();
    let folder = directory.join("project");
    fs::create_dir(&folder).unwrap();
    let file = directory.join("report.txt");
    fs::write(&file, "report").unwrap();
    let services = NativeServices::new(ResourcePaths::test(&directory));
    let (view, cx) = open_window(cx, services, &directory);
    let position = gpui::point(px(10.0), px(10.0));

    view.update(cx, |view, cx| {
        view.browser.replace_entries(vec![
            folder_entry(folder.clone()),
            metadata_entry(file.clone()),
        ]);
        let has = |view: &DirectoryWindow, action: ContextMenuAction| {
            view.context_menu_actions()
                .iter()
                .any(|(candidate, _)| *candidate == action)
        };

        view.open_file_context_menu(file.clone(), false, position, cx);
        assert!(has(view, ContextMenuAction::Duplicate));
        assert!(has(view, ContextMenuAction::CopyPath));
        assert!(
            !has(view, ContextMenuAction::OpenTerminal),
            "a file is not a place to open a terminal"
        );
        view.close_context_menu(cx);

        view.open_file_context_menu(folder.clone(), true, position, cx);
        assert!(has(view, ContextMenuAction::Duplicate));
        assert!(has(view, ContextMenuAction::CopyPath));
        assert!(has(view, ContextMenuAction::OpenTerminal));
        view.close_context_menu(cx);
    });
    remove_fixture(&directory);
}

#[gpui::test]
fn pausing_reports_when_there_is_nothing_to_pause(cx: &mut TestAppContext) {
    let directory = fixture_dir();
    let services = NativeServices::new(ResourcePaths::test(&directory));
    let (view, cx) = open_window(cx, services, &directory);
    view.update(cx, |view, cx| {
        view.execute_command(CommandId::TogglePauseOperation, cx);
        assert_eq!(
            view.status_message.as_deref(),
            Some("No file operation is running")
        );

        // A record whose native job has already ended cannot be paused.
        view.operations.track(
            "finished-job".to_string(),
            FileOperationRequest {
                kind: FileOperationKind::Copy,
                sources: vec![directory.join("missing.txt")],
                destination: Some(directory.clone()),
                conflict_policy: ConflictPolicy::Error,
            },
        );
        view.execute_command(CommandId::TogglePauseOperation, cx);
        assert_eq!(
            view.status_message.as_deref(),
            Some("The operation already finished")
        );
        assert!(!view.operations.operations()[0].is_paused());
    });
    remove_fixture(&directory);
}
