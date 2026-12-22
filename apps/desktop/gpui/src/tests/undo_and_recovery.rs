use super::*;

fn open_runtime_window(
    cx: &mut TestAppContext,
    root: &Path,
    services: &NativeServices,
    runtime: &WindowRuntime,
    session_id: &str,
) -> gpui::WindowHandle<DirectoryWindow> {
    let root = root.to_path_buf();
    let services = services.clone();
    let runtime = runtime.clone();
    let session_id = session_id.to_string();
    cx.add_window(move |_, cx| {
        let mut view = DirectoryWindow::restore_window_session(
            root,
            true,
            services,
            Some(runtime),
            session_id,
            cx,
        );
        view.start_service_events(cx);
        view
    })
}

#[gpui::test]
fn windows_share_one_recovery_journal_and_never_recover_live_operations(cx: &mut TestAppContext) {
    let root = fixture_dir();
    let source_dir = root.join("source");
    let destination = root.join("destination");
    fs::create_dir_all(&source_dir).unwrap();
    fs::create_dir_all(&destination).unwrap();
    let interrupted_source = source_dir.join("interrupted.txt");
    let live_source = source_dir.join("live.txt");
    fs::write(&interrupted_source, b"interrupted").unwrap();
    fs::write(&live_source, b"live").unwrap();
    let resources = ResourcePaths::test(&root);
    fs::create_dir_all(&resources.config_dir).unwrap();
    let journal = resources.config_dir.join("operation-recovery-v1.json");
    let copy = |source: &Path| FileOperationRequest {
        kind: FileOperationKind::Copy,
        sources: vec![source.to_path_buf()],
        destination: Some(destination.clone()),
        conflict_policy: ConflictPolicy::Error,
    };
    // A crashed run left one copy in the journal.
    let (previous_run, _, _) = OperationRecoveryStore::open_as_other_run(&resources.config_dir);
    previous_run
        .unwrap()
        .record(&copy(&interrupted_source))
        .unwrap();

    let (runtime, _) = WindowRuntime::open(&resources.config_dir);
    let services = NativeServices::new(resources.clone());
    let first = open_runtime_window(cx, &root, &services, &runtime, "primary");
    let second = open_runtime_window(cx, &root, &services, &runtime, "second-window");
    for window in [first, second] {
        window
            .update(cx, |view, _, _| {
                assert!(view.recovery.notice);
                assert_eq!(view.recovery.interrupted.len(), 1);
            })
            .unwrap();
    }

    // An operation this run starts is journaled in the same shared store, and a
    // window opened while it runs does not mistake it for an interrupted one.
    let live_ids = first
        .update(cx, |view, _, _| {
            view.recovery
                .store
                .as_ref()
                .unwrap()
                .record(&copy(&live_source))
                .unwrap()
        })
        .unwrap();
    let third = open_runtime_window(cx, &root, &services, &runtime, "third-window");
    third
        .update(cx, |view, _, _| {
            assert_eq!(view.recovery.interrupted.len(), 1);
            assert_eq!(
                view.recovery.interrupted[0].request().sources,
                vec![interrupted_source.clone()]
            );
        })
        .unwrap();

    // Retrying in one window claims the item for every window, so a stale view
    // elsewhere cannot start a duplicate.
    first
        .update(cx, |view, _, cx| {
            view.retry_safe_interrupted_operations(cx);
            assert!(view.recovery.interrupted.is_empty());
            assert_eq!(view.recovery.jobs.len(), 1);
        })
        .unwrap();
    second
        .update(cx, |view, _, cx| {
            view.retry_safe_interrupted_operations(cx);
            assert!(view.recovery.jobs.is_empty());
            assert!(view.recovery.interrupted.is_empty());
            assert!(!view.recovery.notice);
        })
        .unwrap();
    third
        .update(cx, |view, _, _| {
            assert!(view.sync_interrupted_operations());
            assert!(view.recovery.interrupted.is_empty());
            assert!(!view.recovery.notice);
        })
        .unwrap();

    let poll_deadline = Instant::now() + POLL_TIMEOUT;
    while Instant::now() < poll_deadline {
        cx.run_until_parked();
        if first
            .update(cx, |view, _, _| view.recovery.jobs.is_empty())
            .unwrap()
        {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(
        fs::read(destination.join("interrupted.txt")).unwrap(),
        b"interrupted"
    );
    // Only the live entry remains; no window overwrote the shared journal.
    let contents = fs::read_to_string(&journal).unwrap();
    assert!(contents.contains("live.txt"));
    assert!(!contents.contains("interrupted.txt"));
    second
        .update(cx, |view, _, _| {
            view.recovery
                .store
                .as_ref()
                .unwrap()
                .remove(&live_ids)
                .unwrap();
        })
        .unwrap();
    assert!(!journal.exists());

    for window in [first, second, third] {
        window
            .update(cx, |view, _, _| {
                view.session_store.as_ref().unwrap().flush()
            })
            .unwrap();
    }
    remove_fixture(&root);
}

#[gpui::test]
fn interrupted_move_offers_to_restore_its_hidden_source(cx: &mut TestAppContext) {
    let root = fixture_dir();
    let source_dir = root.join("source");
    let destination = root.join("destination");
    fs::create_dir_all(&source_dir).unwrap();
    fs::create_dir_all(&destination).unwrap();
    let source = source_dir.join("only-copy.txt");
    let resources = ResourcePaths::test(&root);
    fs::create_dir_all(&resources.config_dir).unwrap();
    let (previous_run, _, _) = OperationRecoveryStore::open_as_other_run(&resources.config_dir);
    previous_run
        .unwrap()
        .record(&FileOperationRequest {
            kind: FileOperationKind::Move,
            sources: vec![source.clone()],
            destination: Some(destination.clone()),
            conflict_policy: ConflictPolicy::Error,
        })
        .unwrap();
    // The run died after setting the source aside for a cross-volume move.
    let set_aside = source_dir.join(format!(".explorie-source-{}", Uuid::new_v4()));
    fs::write(&set_aside, b"precious").unwrap();

    let services = NativeServices::new(resources);
    let (first_view, cx) = cx
        .add_window_view(|_, cx| DirectoryWindow::restore(source_dir.clone(), true, services, cx));
    let view = first_view.clone();
    cx.run_until_parked();
    assert!(cx.debug_bounds("restore-recovery-items").is_some());
    assert!(cx.debug_bounds("recovery-location-0").is_none());
    view.update(cx, |view, cx| {
        assert_eq!(
            view.recovery.interrupted[0].disposition(),
            RecoveryDisposition::NeedsReview
        );
        view.restore_interrupted_items(cx);
        assert_eq!(
            view.recovery.interrupted[0].disposition(),
            RecoveryDisposition::SafeToRetry
        );
        assert!(view.recovery.interrupted[0].artifacts().is_empty());
    });
    assert_eq!(fs::read(&source).unwrap(), b"precious");
    assert!(!set_aside.exists());

    // When the original name is taken the item is only located, with Reveal.
    let replaced = source_dir.join(format!(".explorie-source-{}", Uuid::new_v4()));
    fs::write(&replaced, b"second").unwrap();
    fs::remove_file(&source).unwrap();
    let services = NativeServices::new(ResourcePaths::test(&root));
    let (view, cx) = cx
        .add_window_view(|_, cx| DirectoryWindow::restore(source_dir.clone(), true, services, cx));
    fs::write(&source, b"new file with the same name").unwrap();
    view.update(cx, |view, cx| {
        view.restore_interrupted_items(cx);
        let artifact = &view.recovery.interrupted[0].artifacts()[0];
        assert_eq!(artifact.path(), replaced);
        assert!(!artifact.restorable());
        cx.notify();
    });
    cx.run_until_parked();
    assert!(cx.debug_bounds("restore-recovery-items").is_none());
    assert!(cx.debug_bounds("reveal-recovery-location-0").is_some());
    assert_eq!(fs::read(&replaced).unwrap(), b"second");
    for view in [first_view, view] {
        view.update(cx, |view, _| view.session_store.as_ref().unwrap().flush());
    }
    remove_fixture(&root);
}

#[gpui::test]
fn interrupted_copy_is_restored_retried_and_cleared_from_the_journal(cx: &mut TestAppContext) {
    let root = fixture_dir();
    let source_dir = root.join("source");
    let destination = root.join("destination");
    fs::create_dir_all(&source_dir).unwrap();
    fs::create_dir_all(&destination).unwrap();
    let source = source_dir.join("recover-me.txt");
    fs::write(&source, b"recoverable").unwrap();
    let resources = ResourcePaths::test(&root);
    fs::create_dir_all(&resources.config_dir).unwrap();
    let (store, interrupted, warning) =
        OperationRecoveryStore::open_as_other_run(&resources.config_dir);
    assert!(interrupted.is_empty());
    assert!(warning.is_none());
    let store = store.unwrap();
    let request = FileOperationRequest {
        kind: FileOperationKind::Copy,
        sources: vec![source],
        destination: Some(destination.clone()),
        conflict_policy: ConflictPolicy::Error,
    };
    store.record(&request).unwrap();
    drop(store);

    let services = NativeServices::new(resources.clone());
    let (view, cx) = cx.add_window_view(|_, cx| {
        let mut view = DirectoryWindow::restore(root.clone(), false, services, cx);
        view.start_service_events(cx);
        view
    });
    view.update(cx, |view, cx| {
        assert!(view.recovery.notice);
        assert_eq!(view.recovery.interrupted.len(), 1);
        assert_eq!(
            view.recovery.interrupted[0].disposition(),
            RecoveryDisposition::SafeToRetry
        );
        view.retry_safe_interrupted_operations(cx);
        assert!(view.recovery.interrupted.is_empty());
        assert_eq!(view.recovery.jobs.len(), 1);
    });
    let poll_deadline = Instant::now() + POLL_TIMEOUT;
    while Instant::now() < poll_deadline {
        cx.run_until_parked();
        if view.read_with(cx, |view, _| view.recovery.jobs.is_empty()) {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    view.update(cx, |view, _| {
        assert!(view.recovery.jobs.is_empty());
        assert!(!view.recovery.notice);
        assert_eq!(
            view.operations.latest().unwrap().status(),
            OperationStatus::Completed
        );
    });
    assert_eq!(
        fs::read(destination.join("recover-me.txt")).unwrap(),
        b"recoverable"
    );
    assert!(
        !resources
            .config_dir
            .join("operation-recovery-v1.json")
            .exists()
    );
    remove_fixture(&root);
}

#[test]
fn native_move_round_trips_through_undo_and_redo() {
    let directory = fixture_dir();
    let source_dir = directory.join("source");
    let destination = directory.join("destination");
    fs::create_dir(&source_dir).unwrap();
    fs::create_dir(&destination).unwrap();
    let source = source_dir.join("round-trip.txt");
    fs::write(&source, "round trip").unwrap();
    let services = NativeServices::new(explorie_native_services::ResourcePaths::test(&directory));
    let request = FileOperationRequest {
        kind: FileOperationKind::Move,
        sources: vec![source.clone()],
        destination: Some(destination.clone()),
        conflict_policy: ConflictPolicy::Error,
    };

    let final_action = pollster::block_on(async {
        let result = await_file_operation(services.clone(), request.clone(), None)
            .await
            .unwrap();
        let record = UndoRecord::from_file_operation(request, result).unwrap();
        let undone = undo_action(record.action, services.clone()).await.unwrap();
        assert!(source.is_file());
        assert!(!destination.join("round-trip.txt").exists());
        redo_action(undone, services, None).await.unwrap()
    });

    assert!(!source.exists());
    assert_eq!(
        fs::read_to_string(destination.join("round-trip.txt")).unwrap(),
        "round trip"
    );
    assert!(matches!(final_action, UndoAction::Move { .. }));
    remove_fixture(&directory);
}

#[test]
fn keep_both_move_undo_restores_the_original_name_and_redo_repeats_it() {
    let directory = fixture_dir();
    let source_dir = directory.join("source");
    let destination = directory.join("destination");
    fs::create_dir(&source_dir).unwrap();
    fs::create_dir(&destination).unwrap();
    let source = source_dir.join("report.txt");
    let existing = destination.join("report.txt");
    let kept = destination.join(kept_name("report.txt"));
    fs::write(&source, "moved").unwrap();
    fs::write(
        source_dir.join(".explorie.json"),
        r#"{"report.txt":{"status":"review"}}"#,
    )
    .unwrap();
    fs::write(&existing, "already there").unwrap();
    let services = NativeServices::new(explorie_native_services::ResourcePaths::test(&directory));
    let request = FileOperationRequest {
        kind: FileOperationKind::Move,
        sources: vec![source.clone()],
        destination: Some(destination.clone()),
        conflict_policy: ConflictPolicy::Rename,
    };

    let undone = pollster::block_on(async {
        let result = await_file_operation(services.clone(), request.clone(), None)
            .await
            .unwrap();
        assert_eq!(result.targets, vec![kept.clone()]);
        let record = UndoRecord::from_file_operation(request, result).unwrap();
        undo_action(record.action, services.clone()).await.unwrap()
    });
    assert_eq!(fs::read_to_string(&source).unwrap(), "moved");
    assert_eq!(
        explorie_core::entry_for_path(&source).unwrap().custom["status"],
        "review"
    );
    assert!(!source_dir.join(kept_name("report.txt")).exists());
    assert!(!kept.exists());
    assert_eq!(fs::read_to_string(&existing).unwrap(), "already there");
    let UndoAction::Move { request, pairs } = &undone else {
        panic!("expected a move undo action");
    };
    assert_eq!(request.sources, vec![source.clone()]);
    assert_eq!(pairs, &vec![(source.clone(), kept.clone())]);

    pollster::block_on(redo_action(undone, services, None)).unwrap();
    assert!(!source.exists());
    assert_eq!(fs::read_to_string(&kept).unwrap(), "moved");
    assert_eq!(
        explorie_core::entry_for_path(&kept).unwrap().custom["status"],
        "review"
    );
    remove_fixture(&directory);
}

#[test]
fn keep_both_move_undo_keeps_the_suffix_when_the_original_name_was_retaken() {
    let directory = fixture_dir();
    let source_dir = directory.join("source");
    let destination = directory.join("destination");
    fs::create_dir(&source_dir).unwrap();
    fs::create_dir(&destination).unwrap();
    let source = source_dir.join("report.txt");
    let kept = destination.join(kept_name("report.txt"));
    let restored = source_dir.join(kept_name("report.txt"));
    fs::write(&source, "moved").unwrap();
    fs::write(destination.join("report.txt"), "already there").unwrap();
    let services = NativeServices::new(explorie_native_services::ResourcePaths::test(&directory));
    let request = FileOperationRequest {
        kind: FileOperationKind::Move,
        sources: vec![source.clone()],
        destination: Some(destination.clone()),
        conflict_policy: ConflictPolicy::Rename,
    };

    let undone = pollster::block_on(async {
        let result = await_file_operation(services.clone(), request.clone(), None)
            .await
            .unwrap();
        fs::write(&source, "recreated").unwrap();
        let record = UndoRecord::from_file_operation(request, result).unwrap();
        undo_action(record.action, services.clone()).await.unwrap()
    });
    assert_eq!(fs::read_to_string(&source).unwrap(), "recreated");
    assert_eq!(fs::read_to_string(&restored).unwrap(), "moved");

    // Redo moves the restored item, never the unrelated file now at the
    // original name.
    pollster::block_on(redo_action(undone, services, None)).unwrap();
    assert_eq!(fs::read_to_string(&source).unwrap(), "recreated");
    assert!(!restored.exists());
    assert_eq!(fs::read_to_string(&kept).unwrap(), "moved");
    remove_fixture(&directory);
}

#[test]
fn native_move_undo_refuses_to_overwrite_a_recreated_source() {
    let directory = fixture_dir();
    let source_dir = directory.join("source");
    let destination = directory.join("destination");
    fs::create_dir(&source_dir).unwrap();
    fs::create_dir(&destination).unwrap();
    let source = source_dir.join("conflict.txt");
    let target = destination.join("conflict.txt");
    fs::write(&source, "moved value").unwrap();
    let services = NativeServices::new(explorie_native_services::ResourcePaths::test(&directory));
    let request = FileOperationRequest {
        kind: FileOperationKind::Move,
        sources: vec![source.clone()],
        destination: Some(destination),
        conflict_policy: ConflictPolicy::Error,
    };

    let error = pollster::block_on(async {
        let result = await_file_operation(services.clone(), request.clone(), None)
            .await
            .unwrap();
        fs::write(&source, "external replacement").unwrap();
        let record = UndoRecord::from_file_operation(request, result).unwrap();
        undo_action(record.action, services).await.unwrap_err()
    });

    assert_eq!(error.code, ErrorCode::Conflict);
    assert_eq!(fs::read_to_string(&source).unwrap(), "external replacement");
    assert_eq!(fs::read_to_string(&target).unwrap(), "moved value");
    remove_fixture(&directory);
}

#[test]
fn native_rename_round_trips_through_undo_and_redo() {
    let directory = fixture_dir();
    let before = directory.join("before.txt");
    fs::write(&before, "rename proof").unwrap();
    let services = NativeServices::new(explorie_native_services::ResourcePaths::test(&directory));

    let final_action = pollster::block_on(async {
        let after = PathBuf::from(
            services
                .mutations
                .rename_path(before.clone(), "after.txt".into())
                .await
                .unwrap(),
        );
        let undone = undo_action(
            UndoAction::Rename {
                before: before.clone(),
                after,
            },
            services.clone(),
        )
        .await
        .unwrap();
        assert!(before.is_file());
        assert!(!directory.join("after.txt").exists());
        redo_action(undone, services, None).await.unwrap()
    });

    assert!(!before.exists());
    assert_eq!(
        fs::read_to_string(directory.join("after.txt")).unwrap(),
        "rename proof"
    );
    assert!(matches!(final_action, UndoAction::Rename { .. }));
    remove_fixture(&directory);
}

#[gpui::test]
fn bound_undo_and_redo_actions_round_trip_a_native_rename(cx: &mut TestAppContext) {
    let directory = fixture_dir();
    let before = directory.join("before.txt");
    fs::write(&before, "bound recovery").unwrap();
    let services = NativeServices::new(explorie_native_services::ResourcePaths::test(&directory));
    let after = PathBuf::from(
        services
            .mutations
            .rename_path(before.clone(), "after.txt".into())
            .wait()
            .unwrap(),
    );
    let window = cx.update(|cx| {
        cx.bind_keys([
            KeyBinding::new("ctrl-z", Undo, Some("browser")),
            KeyBinding::new("ctrl-shift-z", Redo, Some("browser")),
        ]);
        cx.open_window(Default::default(), |window, cx| {
            let view = cx.new(|cx| {
                let mut view = DirectoryWindow::new(directory.clone(), services, cx);
                view.undo_ledger
                    .push(UndoRecord::renamed(before.clone(), after.clone()));
                view
            });
            window.focus(&view.focus_handle(cx), cx);
            view
        })
        .unwrap()
    });

    cx.dispatch_keystroke(*window, Keystroke::parse("ctrl-z").unwrap());
    window
        .update(cx, |view, _, _| {
            assert!(
                view.undo_ledger.is_processing(),
                "undo action did not start: {:?}",
                view.status_message
            );
        })
        .unwrap();
    cx.run_until_parked();
    let poll_deadline = Instant::now() + POLL_TIMEOUT;
    while Instant::now() < poll_deadline {
        cx.run_until_parked();
        let completed = window
            .update(cx, |view, _, _| !view.undo_ledger.is_processing())
            .unwrap();
        if completed {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(before.is_file());
    assert!(!after.exists());
    window
        .update(cx, |view, _, _| {
            assert!(view.undo_ledger.can_redo());
        })
        .unwrap();

    cx.dispatch_keystroke(*window, Keystroke::parse("ctrl-shift-z").unwrap());
    let poll_deadline = Instant::now() + POLL_TIMEOUT;
    while Instant::now() < poll_deadline {
        cx.run_until_parked();
        let completed = window
            .update(cx, |view, _, _| !view.undo_ledger.is_processing())
            .unwrap();
        if completed {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(!before.exists());
    assert_eq!(fs::read_to_string(&after).unwrap(), "bound recovery");
    window
        .update(cx, |view, _, _| {
            assert!(view.undo_ledger.can_undo(SystemTime::now()));
        })
        .unwrap();
    remove_fixture(&directory);
}

#[test]
fn cancelled_undo_retries_safely_after_a_completed_prefix() {
    const ITEM_COUNT: usize = 3;
    let root = fixture_dir();
    let source_dir = root.join("source");
    let target_dir = root.join("target");
    fs::create_dir(&source_dir).unwrap();
    fs::create_dir(&target_dir).unwrap();
    let mut sources = Vec::with_capacity(ITEM_COUNT);
    let mut targets = Vec::with_capacity(ITEM_COUNT);
    for index in 0..ITEM_COUNT {
        let name = format!("item-{index:04}.txt");
        sources.push(source_dir.join(&name));
        let target = target_dir.join(name);
        fs::write(&target, format!("item {index}")).unwrap();
        targets.push(target);
    }
    let action = UndoAction::Move {
        request: FileOperationRequest {
            kind: FileOperationKind::Move,
            sources: sources.clone(),
            destination: Some(target_dir.clone()),
            conflict_policy: ConflictPolicy::Error,
        },
        pairs: sources
            .iter()
            .cloned()
            .zip(targets.iter().cloned())
            .collect(),
    };
    let services = NativeServices::new(explorie_native_services::ResourcePaths::test(&root));
    let cancellation = Arc::new(AtomicBool::new(false));
    let result = pollster::block_on(undo_action_with_progress(
        action.clone(),
        services.clone(),
        None,
        Arc::clone(&cancellation),
        |update| {
            if matches!(update, UndoProgressUpdate::ItemCompleted) {
                cancellation.store(true, Ordering::Release);
            }
        },
    ));
    assert_eq!(result.unwrap_err().code, ErrorCode::Cancelled);
    assert_eq!(sources.iter().filter(|path| path.is_file()).count(), 1);
    assert_eq!(targets.iter().filter(|path| path.is_file()).count(), 2);

    pollster::block_on(undo_action_with_progress(
        action,
        services,
        None,
        Arc::new(AtomicBool::new(false)),
        |_| {},
    ))
    .unwrap();
    assert!(sources.iter().all(|path| path.is_file()));
    assert!(targets.iter().all(|path| !path.exists()));
    remove_fixture(&root);
}

#[gpui::test]
fn undo_progress_renders_and_escape_requests_cancellation(cx: &mut TestAppContext) {
    cx.update(|cx| {
        cx.bind_keys([KeyBinding::new("escape", ClearSelection, Some("browser"))]);
    });
    let root = fixture_dir();
    let services = NativeServices::new(explorie_native_services::ResourcePaths::test(&root));
    let (view, window) =
        cx.add_window_view(|_, cx| DirectoryWindow::new(root.clone(), services, cx));
    window.simulate_resize(gpui::size(px(900.0), px(650.0)));
    let cancellation = Arc::new(AtomicBool::new(false));
    view.update(window, |view, cx| {
        view.listing.state = ListingState::Ready;
        view.operation_ui.undo_progress = Some(UndoProgressState {
            description: "Move 3 item(s)".to_string(),
            completed_items: 1,
            total_items: 3,
            processed_bytes: 4,
            total_bytes: 10,
            current_job_id: None,
            cancellation: Arc::clone(&cancellation),
            cancelling: false,
        });
        cx.notify();
    });
    window.run_until_parked();

    assert!(window.debug_bounds("cancel-undo").is_some());
    assert!(window.debug_bounds("undo-progress").is_some());
    let focus = view.update(window, |view, _| view.focus_handle.clone());
    window.update(|window, cx| window.focus(&focus, cx));
    window.simulate_keystrokes("escape");
    view.update(window, |view, _| {
        assert!(view.operation_ui.undo_progress.as_ref().unwrap().cancelling);
        assert_eq!(view.status_message.as_deref(), Some("Cancelling undo…"));
    });
    assert!(cancellation.load(Ordering::Acquire));
    remove_fixture(&root);
}

#[gpui::test]
fn undo_after_untracked_trash_cannot_reverse_an_unrelated_rename(cx: &mut TestAppContext) {
    let directory = fixture_dir();
    let services = NativeServices::new(ResourcePaths::test(&directory));
    let (view, cx) =
        cx.add_window_view(|_, cx| DirectoryWindow::new(directory.clone(), services, cx));
    view.update(cx, |view, cx| {
        view.undo_ledger.push(UndoRecord::renamed(
            directory.join("old.txt"),
            directory.join("alpha.txt"),
        ));
        let label = "Undo Rename “old.txt” to “alpha.txt”";
        assert_eq!(view.menu_state().undo_label.as_deref(), Some(label));
        assert!(
            view.commands()
                .iter()
                .any(|item| item.id == CommandId::Undo && item.name == label)
        );

        view.operations.track(
            "trash".into(),
            FileOperationRequest {
                kind: FileOperationKind::Trash,
                sources: vec![directory.join("missing.txt")],
                destination: None,
                conflict_policy: ConflictPolicy::Error,
            },
        );
        view.apply_file_operation_event(
            FileOperationEvent {
                job_id: "trash".into(),
                state: explorie_native_services::FileOperationState::Completed,
                progress: None,
                result: Some(FileOperationResult {
                    processed_entries: 1,
                    processed_bytes: 0,
                    targets: Vec::new(),
                    target_snapshots: Vec::new(),
                    trashed: Vec::new(),
                }),
                retryable_sources: Vec::new(),
                error: None,
            },
            cx,
        );
        assert!(!view.undo_ledger.can_undo(SystemTime::now()));
        assert!(
            view.status_message
                .as_deref()
                .unwrap()
                .contains("system Trash")
        );
        view.undo(cx);
        assert!(!view.undo_ledger.is_processing());
    });
    remove_fixture(&directory);
}

#[gpui::test]
fn trashing_a_selection_starts_one_operation(cx: &mut TestAppContext) {
    let directory = fixture_dir();
    let services = NativeServices::new(explorie_native_services::ResourcePaths::test(&directory));
    let (view, cx) =
        cx.add_window_view(|_, cx| DirectoryWindow::new(directory.clone(), services, cx));
    // Missing items fail validation before anything reaches the real Trash.
    let sources = vec![
        directory.join("first-missing"),
        directory.join("second-missing"),
    ];
    view.update(cx, |view, cx| {
        view.start_service_events(cx);
        view.start_trash_operations(sources.clone(), cx);
        let operations = view.operations.operations();
        assert_eq!(operations.len(), 1);
        assert_eq!(operations[0].request().kind, FileOperationKind::Trash);
        assert_eq!(operations[0].request().sources, sources);
    });
    wait_for_view(&view, cx, "the trash validation to settle", |view| {
        view.operations.active_count() == 0
    });
    remove_fixture(&directory);
}
