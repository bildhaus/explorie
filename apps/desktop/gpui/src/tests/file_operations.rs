use super::*;

#[test]
fn file_drop_validation_matches_move_copy_and_directory_safety_contract() {
    let folder = FileDrag::from_entries(vec![FileEntry {
        id: Uuid::new_v4(),
        path: PathBuf::from("root/source/folder"),
        size: 0,
        modified: SystemTime::UNIX_EPOCH,
        created: None,
        permissions: None,
        hidden: false,
        is_dir: true,
        custom: HashMap::new(),
        is_symlink: false,
        is_junction: false,
        link_target: None,
        has_xattrs: false,
        is_package: false,
        link_target_is_dir: false,
        is_cloud_placeholder: false,
        tags: Vec::new(),
    }]);
    assert!(!valid_file_drop_target(
        Path::new("root/source"),
        &folder,
        FileOperationKind::Move
    ));
    assert!(valid_file_drop_target(
        Path::new("root/source"),
        &folder,
        FileOperationKind::Copy
    ));
    assert!(!valid_file_drop_target(
        Path::new("root/source/folder"),
        &folder,
        FileOperationKind::Move
    ));
    assert!(!valid_file_drop_target(
        Path::new("root/source/folder/nested"),
        &folder,
        FileOperationKind::Move
    ));
    assert!(valid_file_drop_target(
        Path::new("root/elsewhere"),
        &folder,
        FileOperationKind::Move
    ));

    let mixed = FileDrag::from_entries(vec![
        absolute_entry(PathBuf::from("root/source/one.txt")),
        absolute_entry(PathBuf::from("root/other/two.txt")),
    ]);
    assert!(valid_file_drop_target(
        Path::new("root/source"),
        &mixed,
        FileOperationKind::Move
    ));
    assert_eq!(file_drag_scroll_delta(35.0, 500.0), 16.0);
    assert_eq!(file_drag_scroll_delta(250.0, 500.0), 0.0);
    assert_eq!(file_drag_scroll_delta(465.0, 500.0), -16.0);
}

#[gpui::test]
fn file_drag_pointer_moves_copies_and_pins_through_native_targets(cx: &mut TestAppContext) {
    let directory = fixture_dir();
    let destination = directory.join("destination");
    let pinned = directory.join("pinned-folder");
    let move_source = directory.join("move.txt");
    let copy_source = directory.join("copy.txt");
    fs::create_dir(&destination).unwrap();
    fs::create_dir(&pinned).unwrap();
    fs::write(&move_source, "move").unwrap();
    fs::write(&copy_source, "copy").unwrap();

    let mut destination_entry = metadata_entry(destination.clone());
    destination_entry.is_dir = true;
    let mut pinned_entry = metadata_entry(pinned.clone());
    pinned_entry.is_dir = true;
    let entries = vec![
        destination_entry,
        pinned_entry,
        metadata_entry(copy_source.clone()),
        metadata_entry(move_source.clone()),
    ];
    let services = NativeServices::new(ResourcePaths::test(&directory));
    let (view, window) =
        cx.add_window_view(|_, cx| DirectoryWindow::new(directory.clone(), services, cx));
    view.update(window, |view, cx| {
        view.browser.replace_entries(entries);
        view.listing.state = ListingState::Ready;
        cx.notify();
    });
    window.simulate_resize(gpui::size(px(800.0), px(600.0)));
    window.run_until_parked();

    let destination_point = window
        .debug_bounds("entry-0")
        .expect("destination row")
        .center();
    let copy_point = window
        .debug_bounds("entry-2")
        .expect("copy source row")
        .center();
    let move_point = window
        .debug_bounds("entry-3")
        .expect("move source row")
        .center();

    window.simulate_mouse_down(move_point, MouseButton::Left, gpui::Modifiers::default());
    window.simulate_mouse_move(
        gpui::point(move_point.x + px(12.0), move_point.y),
        Some(MouseButton::Left),
        gpui::Modifiers::default(),
    );
    window.simulate_mouse_move(
        destination_point,
        Some(MouseButton::Left),
        gpui::Modifiers::default(),
    );
    view.update(window, |view, _| {
        assert_eq!(
            view.pointer.file_drag_sources,
            BTreeSet::from([move_source.clone()])
        );
    });
    window.simulate_mouse_up(
        destination_point,
        MouseButton::Left,
        gpui::Modifiers::default(),
    );
    view.update(window, |view, _| {
        let request = view.operations.latest().unwrap().request();
        assert_eq!(request.kind, FileOperationKind::Move);
        assert_eq!(request.sources, vec![move_source.clone()]);
        assert_eq!(request.destination.as_deref(), Some(destination.as_path()));
        assert!(view.pointer.file_drag_sources.is_empty());
    });

    let copy_modifiers = gpui::Modifiers {
        control: true,
        ..gpui::Modifiers::default()
    };
    window.simulate_mouse_down(copy_point, MouseButton::Left, gpui::Modifiers::default());
    window.simulate_mouse_move(
        gpui::point(copy_point.x + px(12.0), copy_point.y),
        Some(MouseButton::Left),
        gpui::Modifiers::default(),
    );
    window.simulate_mouse_move(destination_point, Some(MouseButton::Left), copy_modifiers);
    window.simulate_mouse_up(destination_point, MouseButton::Left, copy_modifiers);
    view.update(window, |view, _| {
        let request = view.operations.latest().unwrap().request();
        assert_eq!(request.kind, FileOperationKind::Copy);
        assert_eq!(request.sources, vec![copy_source.clone()]);
        assert_eq!(request.destination.as_deref(), Some(destination.as_path()));
    });

    // The onboarding invitation moves rows down; keep the next source visible
    // by minimizing floating operation history before starting another drag.
    let minimize = window.debug_bounds("minimize-operations").unwrap().center();
    window.simulate_click(minimize, gpui::Modifiers::default());
    window.run_until_parked();
    let pinned_point = window
        .debug_bounds("entry-1")
        .expect("pinned folder row")
        .center();
    let favorites_point = window
        .debug_bounds("favorites-file-drop-target")
        .expect("favorites drop target")
        .center();
    window.simulate_mouse_down(pinned_point, MouseButton::Left, gpui::Modifiers::default());
    window.simulate_mouse_move(
        gpui::point(pinned_point.x + px(12.0), pinned_point.y),
        Some(MouseButton::Left),
        gpui::Modifiers::default(),
    );
    window.simulate_mouse_move(
        favorites_point,
        Some(MouseButton::Left),
        gpui::Modifiers::default(),
    );
    window.simulate_mouse_up(
        favorites_point,
        MouseButton::Left,
        gpui::Modifiers::default(),
    );
    view.update(window, |view, _| {
        assert!(view.browser.is_favorite(&pinned));
        assert_eq!(
            view.toasts.current.as_ref().map(|toast| toast.kind),
            Some(ToastKind::Success)
        );
    });

    let poll_deadline = Instant::now() + POLL_TIMEOUT;
    while Instant::now() < poll_deadline {
        if destination.join("move.txt").exists() && destination.join("copy.txt").exists() {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(destination.join("move.txt").is_file());
    assert!(destination.join("copy.txt").is_file());
    assert!(!move_source.exists());
    assert!(copy_source.is_file());
    remove_fixture(&directory);
}

#[gpui::test]
fn deferred_file_drag_preserves_mouse_down_selection_across_redraws(cx: &mut TestAppContext) {
    for mode in [ViewMode::List, ViewMode::Grid] {
        for copy in [false, true] {
            for selected_source in [false, true] {
                let directory = fixture_dir();
                let destination = directory.join("destination");
                fs::create_dir(&destination).unwrap();
                let alpha = directory.join("alpha.txt");
                let beta = directory.join("beta.txt");
                let solo = directory.join("solo.txt");
                for path in [&alpha, &beta, &solo] {
                    fs::write(path, "drag fixture").unwrap();
                }
                let mut folder = metadata_entry(destination.clone());
                folder.is_dir = true;
                let services = NativeServices::new(ResourcePaths::test(&directory));
                let (view, window) = cx
                    .add_window_view(|_, cx| DirectoryWindow::new(directory.clone(), services, cx));
                view.update(window, |view, cx| {
                    view.browser.replace_entries(vec![
                        folder,
                        metadata_entry(alpha.clone()),
                        metadata_entry(beta.clone()),
                        metadata_entry(solo.clone()),
                    ]);
                    view.browser.set_view_mode(mode);
                    view.browser
                        .replace_selection([alpha.clone(), beta.clone()]);
                    view.listing.state = ListingState::Ready;
                    cx.notify();
                });
                MULTI_FILE_DRAG_BUILDS.with(|count| count.set(0));
                window.simulate_resize(gpui::size(px(800.0), px(600.0)));
                window.run_until_parked();
                assert_eq!(MULTI_FILE_DRAG_BUILDS.with(Cell::get), 0);

                let (source_selector, target_selector) = if mode == ViewMode::List {
                    (
                        if selected_source {
                            "entry-1"
                        } else {
                            "entry-3"
                        },
                        "entry-0",
                    )
                } else {
                    (
                        if selected_source {
                            "grid-entry-1"
                        } else {
                            "grid-entry-3"
                        },
                        "grid-entry-0",
                    )
                };
                let source = window.debug_bounds(source_selector).unwrap().center();
                let target = window.debug_bounds(target_selector).unwrap().center();
                window.simulate_mouse_down(source, MouseButton::Left, gpui::Modifiers::default());
                // A normal click still collapses selection; the drag must keep the pre-click set.
                view.update(window, |view, _| {
                    assert_eq!(view.browser.selection_count(), 1)
                });
                window.run_until_parked();
                assert_eq!(MULTI_FILE_DRAG_BUILDS.with(Cell::get), 0);
                let modifiers = gpui::Modifiers {
                    control: copy,
                    ..gpui::Modifiers::default()
                };
                window.simulate_mouse_move(
                    point(source.x + px(12.0), source.y),
                    Some(MouseButton::Left),
                    modifiers,
                );
                window.simulate_mouse_move(target, Some(MouseButton::Left), modifiers);
                assert_eq!(
                    MULTI_FILE_DRAG_BUILDS.with(Cell::get),
                    usize::from(selected_source)
                );
                window.simulate_mouse_up(target, MouseButton::Left, modifiers);
                let expected = if selected_source {
                    vec![alpha.clone(), beta.clone()]
                } else {
                    vec![solo.clone()]
                };
                view.update(window, |view, _| {
                    let request = view
                        .operations
                        .latest()
                        .expect("queued file drop")
                        .request();
                    assert_eq!(
                        request.kind,
                        if copy {
                            FileOperationKind::Copy
                        } else {
                            FileOperationKind::Move
                        }
                    );
                    assert_eq!(request.sources, expected);
                    assert_eq!(request.destination.as_deref(), Some(destination.as_path()));
                    assert!(view.pointer.file_drag_selection.is_none());
                });
                let poll_deadline = Instant::now() + POLL_TIMEOUT;
                while Instant::now() < poll_deadline {
                    window.run_until_parked();
                    if expected
                        .iter()
                        .all(|path| destination.join(path.file_name().unwrap()).exists())
                    {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
                for path in &expected {
                    assert_eq!(
                        fs::read_to_string(destination.join(path.file_name().unwrap())).unwrap(),
                        "drag fixture"
                    );
                    assert_eq!(path.exists(), copy);
                }
                remove_fixture(&directory);
            }
        }
    }
}

#[gpui::test]
fn file_drag_hover_spring_loads_folder_only_after_legacy_delay(cx: &mut TestAppContext) {
    let directory = fixture_dir();
    let destination = directory.join("destination");
    let source = directory.join("source.txt");
    fs::create_dir(&destination).unwrap();
    fs::write(&source, "hover").unwrap();
    let mut destination_entry = metadata_entry(destination.clone());
    destination_entry.is_dir = true;
    let services = NativeServices::new(ResourcePaths::test(&directory));
    let (view, window) =
        cx.add_window_view(|_, cx| DirectoryWindow::new(directory.clone(), services, cx));
    view.update(window, |view, cx| {
        view.browser
            .replace_entries(vec![destination_entry, metadata_entry(source.clone())]);
        view.listing.state = ListingState::Ready;
        cx.notify();
    });
    window.simulate_resize(gpui::size(px(800.0), px(600.0)));
    window.run_until_parked();
    let target = window.debug_bounds("entry-0").unwrap().center();
    let source_point = window.debug_bounds("entry-1").unwrap().center();
    window.simulate_mouse_down(source_point, MouseButton::Left, gpui::Modifiers::default());
    window.simulate_mouse_move(
        gpui::point(source_point.x + px(12.0), source_point.y),
        Some(MouseButton::Left),
        gpui::Modifiers::default(),
    );
    window.simulate_mouse_move(target, Some(MouseButton::Left), gpui::Modifiers::default());
    view.update(window, |view, _| {
        assert_eq!(
            view.pointer.file_drag_hover_target,
            Some(FileDragHoverTarget::Folder(destination.clone()))
        );
    });

    window.executor().advance_clock(Duration::from_millis(699));
    window.run_until_parked();
    view.update(window, |view, _| {
        assert_eq!(view.browser.path(), directory.as_path())
    });
    window.executor().advance_clock(Duration::from_millis(1));
    window.run_until_parked();
    view.update(window, |view, _| {
        assert_eq!(view.browser.path(), destination.as_path())
    });
    window.simulate_mouse_up(target, MouseButton::Left, gpui::Modifiers::default());

    remove_fixture(&directory);
}

#[gpui::test]
fn file_drag_pointer_drops_into_a_managed_remote_root(cx: &mut TestAppContext) {
    let directory = fixture_dir();
    let source = directory.join("source.txt");
    fs::write(&source, "remote safety").unwrap();
    let resources = ResourcePaths::test(&directory);
    let backend = Arc::new(FakeGpuiRemoteBackend::default());
    let services = NativeServices::with_remote_backend(
        resources,
        Arc::clone(&backend) as Arc<dyn RemoteDriveBackend>,
    );
    let profile = remote_profile(&Uuid::new_v4().to_string());
    let connected = services.remotes.connect_blocking(profile).unwrap();
    let remote_root = connected.mount_path.expect("managed mount path");
    let remotes = services.remotes.clone();
    let remote_id = connected.id;
    let (view, window) =
        cx.add_window_view(|_, cx| DirectoryWindow::new(directory.clone(), services, cx));
    view.update(window, |view, cx| {
        assert!(view.browser.navigate(remote_root.clone()));
        view.browser
            .replace_entries(vec![metadata_entry(source.clone())]);
        view.listing.state = ListingState::Ready;
        cx.notify();
    });
    window.simulate_resize(gpui::size(px(800.0), px(600.0)));
    window.run_until_parked();

    let source_point = window.debug_bounds("entry-0").unwrap().center();
    let listing = window.debug_bounds("listing-drop-surface").unwrap();
    let drop_point = listing.center();
    window.simulate_mouse_down(source_point, MouseButton::Left, gpui::Modifiers::default());
    window.simulate_mouse_move(
        gpui::point(source_point.x + px(12.0), source_point.y),
        Some(MouseButton::Left),
        gpui::Modifiers::default(),
    );
    window.simulate_mouse_move(
        drop_point,
        Some(MouseButton::Left),
        gpui::Modifiers::default(),
    );
    window.simulate_mouse_up(drop_point, MouseButton::Left, gpui::Modifiers::default());
    // A connected drive's top level takes files like any folder.
    view.update(window, |view, _| {
        let request = view.operations.latest().expect("a queued drop").request();
        assert_eq!(request.destination.as_deref(), Some(remote_root.as_path()));
        assert_eq!(request.sources, vec![source.clone()]);
        assert!(
            !view
                .status_message
                .as_deref()
                .is_some_and(|message| message.contains("managed remote-drive root"))
        );
    });
    assert!(source.is_file());
    remotes.disconnect_blocking(&remote_id, true).unwrap();
    remove_fixture(&directory);
}

#[gpui::test]
fn native_clipboard_copy_reaches_the_filesystem_and_operation_queue(cx: &mut TestAppContext) {
    let directory = fixture_dir();
    let source_dir = directory.join("source");
    let destination = directory.join("destination");
    fs::create_dir(&source_dir).unwrap();
    fs::create_dir(&destination).unwrap();
    let source = source_dir.join("proof.txt");
    fs::write(&source, "native operation proof").unwrap();
    let services = NativeServices::new(explorie_native_services::ResourcePaths::test(&directory));
    let subscription = services.subscribe_async();
    let (view, cx) =
        cx.add_window_view(|_, cx| DirectoryWindow::new(destination.clone(), services, cx));

    view.update(cx, |view, cx| {
        view.browser.replace_entries(vec![FileEntry {
            id: Uuid::new_v4(),
            path: source.clone(),
            size: 22,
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
        }]);
        view.browser.select(source.clone());
        view.copy_selected(cx);
        view.paste(cx);
    });

    let mut completed = None;
    for _ in 0..20 {
        let event = pollster::block_on(subscription.next());
        if let ServiceEvent::FileOperation(event) = event {
            let is_completed = matches!(
                event.state,
                explorie_native_services::FileOperationState::Completed
            );
            view.update(cx, |view, cx| {
                view.apply_file_operation_event(event, cx);
            });
            if is_completed {
                completed = Some(());
                break;
            }
        }
    }

    assert_eq!(completed, Some(()));
    assert_eq!(
        fs::read_to_string(destination.join("proof.txt")).unwrap(),
        "native operation proof"
    );
    view.update(cx, |view, _| {
        assert_eq!(view.operations.active_count(), 0);
        assert_eq!(
            view.operations.latest().unwrap().status(),
            OperationStatus::Completed
        );
    });
    remove_fixture(&directory);
}

#[gpui::test]
fn retry_control_copies_only_the_unresolved_batch_suffix(cx: &mut TestAppContext) {
    let directory = fixture_dir();
    let source_dir = directory.join("source");
    let destination = directory.join("destination");
    fs::create_dir(&source_dir).unwrap();
    fs::create_dir(&destination).unwrap();
    let first = source_dir.join("first.txt");
    let second = source_dir.join("second.txt");
    fs::write(&first, "first").unwrap();
    fs::write(&second, "second").unwrap();
    fs::write(destination.join("second.txt"), "existing").unwrap();
    let services = NativeServices::new(explorie_native_services::ResourcePaths::test(&directory));
    let subscription = services.subscribe_async();
    let (view, cx) =
        cx.add_window_view(|_, cx| DirectoryWindow::new(destination.clone(), services, cx));
    let entry = |path: PathBuf| FileEntry {
        id: Uuid::new_v4(),
        path,
        size: 6,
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
    };

    view.update(cx, |view, cx| {
        view.browser
            .replace_entries(vec![entry(first.clone()), entry(second.clone())]);
        view.browser.select_all();
        view.copy_selected(cx);
        view.paste(cx);
    });
    for _ in 0..30 {
        let ServiceEvent::FileOperation(event) = pollster::block_on(subscription.next()) else {
            continue;
        };
        let failed = matches!(
            event.state,
            explorie_native_services::FileOperationState::Failed
        );
        view.update(cx, |view, cx| view.apply_file_operation_event(event, cx));
        if failed {
            break;
        }
    }

    assert_eq!(
        fs::read_to_string(destination.join("first.txt")).unwrap(),
        "first"
    );
    assert_eq!(
        fs::read_to_string(destination.join("second.txt")).unwrap(),
        "existing"
    );
    view.update(cx, |view, _| {
        assert!(view.operations.latest_retryable_id().is_some());
        assert!(view.undo_ledger.can_undo(SystemTime::now()));
    });

    fs::remove_file(destination.join("second.txt")).unwrap();
    view.update(cx, |view, cx| view.retry_latest_operation(cx));
    for _ in 0..30 {
        let ServiceEvent::FileOperation(event) = pollster::block_on(subscription.next()) else {
            continue;
        };
        let completed = matches!(
            event.state,
            explorie_native_services::FileOperationState::Completed
        );
        view.update(cx, |view, cx| view.apply_file_operation_event(event, cx));
        if completed {
            break;
        }
    }

    assert_eq!(
        fs::read_to_string(destination.join("second.txt")).unwrap(),
        "second"
    );
    assert!(!destination.join(kept_name("first.txt")).exists());
    view.update(cx, |view, _| {
        assert!(view.operations.latest_retryable_id().is_none());
        assert_eq!(
            view.operations.latest().unwrap().status(),
            OperationStatus::Completed
        );
    });
    remove_fixture(&directory);
}

#[gpui::test]
fn saving_the_transfer_queue_preserves_only_unfinished_sources(cx: &mut TestAppContext) {
    use explorie_native_services::FileOperationState;
    let root = fixture_dir();
    let destination = root.join("destination");
    fs::create_dir(&destination).unwrap();
    let small = root.join("first");
    let large = root.join("second");
    fs::write(&small, "done").unwrap();
    fs::write(&large, vec![7u8; 8 * 1024 * 1024]).unwrap();
    let resources = ResourcePaths::test(&root);
    let services = NativeServices::new(resources.clone());
    let events = services.subscribe();
    services.mutations.set_transfer_limit_mib(1);
    let (view, window) = cx.add_window_view(|_, cx| {
        DirectoryWindow::restore(root.clone(), true, services.clone(), cx)
    });
    window.simulate_resize(gpui::size(px(960.), px(720.)));
    view.update(window, |v, cx| {
        v.start_file_operation(
            FileOperationRequest {
                kind: FileOperationKind::Copy,
                sources: vec![small, large.clone()],
                destination: Some(destination.clone()),
                conflict_policy: ConflictPolicy::Error,
            },
            cx,
        )
    });
    loop {
        let ServiceEvent::FileOperation(event) = events.recv_timeout(POLL_TIMEOUT).unwrap() else {
            continue;
        };
        assert_eq!(event.state, FileOperationState::Running);
        if event
            .progress
            .is_some_and(|p| p.processed_bytes >= 1024 * 1024)
        {
            break;
        }
    }
    assert_eq!(fs::read(destination.join("first")).unwrap(), b"done");
    window.run_until_parked();
    let limit = window.debug_bounds("transfer-limit").unwrap();
    window.simulate_click(limit.center(), gpui::Modifiers::default());
    assert_eq!(services.mutations.transfer_limit_mib(), 5);
    view.update(window, |v, cx| v.request_app_exit(cx));
    window.run_until_parked();
    let save = window.debug_bounds("defer-transfers").unwrap();
    window.simulate_click(save.center(), gpui::Modifiers::default());
    loop {
        let ServiceEvent::FileOperation(event) = events.recv_timeout(POLL_TIMEOUT).unwrap() else {
            continue;
        };
        if event.state == FileOperationState::Running {
            continue;
        }
        assert_eq!(event.state, FileOperationState::Deferred);
        view.update(window, |v, cx| v.apply_file_operation_event(event, cx));
        break;
    }
    assert!(!destination.join("second").exists());
    let (_, interrupted, warning) =
        OperationRecoveryStore::open_as_other_run(&resources.config_dir);
    assert!(warning.is_none());
    assert_eq!(interrupted.len(), 1);
    assert_eq!(interrupted[0].request().sources, vec![large]);
    remove_fixture(&root);
}

#[gpui::test]
fn cancelled_copy_removes_stage_and_retry_completes_once(cx: &mut TestAppContext) {
    const FILE_SIZE: u64 = 32 * 1024 * 1024;
    let directory = fixture_dir();
    let source_dir = directory.join("source");
    let destination = directory.join("destination");
    fs::create_dir(&source_dir).unwrap();
    fs::create_dir(&destination).unwrap();
    let source = source_dir.join("large.bin");
    fs::write(&source, vec![0x5a; FILE_SIZE as usize]).unwrap();
    let services = NativeServices::new(ResourcePaths::test(&directory));
    let subscription = services.subscribe_async();
    let (view, cx) =
        cx.add_window_view(|_, cx| DirectoryWindow::new(destination.clone(), services, cx));
    view.update(cx, |view, cx| {
        view.start_file_operation(
            FileOperationRequest {
                kind: FileOperationKind::Copy,
                sources: vec![source.clone()],
                destination: Some(destination.clone()),
                conflict_policy: ConflictPolicy::Error,
            },
            cx,
        );
        // Core owns deterministic mid-copy cleanup coverage. Cancel immediately here so this
        // integration test exercises the service/UI cancellation and retry path without
        // depending on filesystem throughput.
        view.cancel_latest_operation(cx);
    });

    let cancelled = loop {
        let ServiceEvent::FileOperation(event) = pollster::block_on(subscription.next()) else {
            continue;
        };
        let is_cancelled = matches!(
            event.state,
            explorie_native_services::FileOperationState::Cancelled
        );
        let is_terminal = !matches!(
            event.state,
            explorie_native_services::FileOperationState::Running
        );
        if is_terminal {
            view.update(cx, |view, cx| view.apply_file_operation_event(event, cx));
            break is_cancelled;
        }
    };
    assert!(cancelled, "copy did not reach the cancelled terminal state");
    assert_eq!(fs::metadata(&source).unwrap().len(), FILE_SIZE);
    assert!(!destination.join("large.bin").exists());
    assert!(fs::read_dir(&destination).unwrap().all(|entry| {
        !entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .contains("explorie-copy")
    }));
    view.update(cx, |view, _| {
        assert_eq!(
            view.operations.latest().unwrap().status(),
            OperationStatus::Cancelled
        );
        assert!(view.operations.latest_retryable_id().is_some());
    });

    view.update(cx, |view, cx| view.retry_latest_operation(cx));
    let mut completed = false;
    loop {
        let ServiceEvent::FileOperation(event) = pollster::block_on(subscription.next()) else {
            continue;
        };
        let is_completed = matches!(
            event.state,
            explorie_native_services::FileOperationState::Completed
        );
        let is_terminal = !matches!(
            event.state,
            explorie_native_services::FileOperationState::Running
        );
        if is_terminal {
            view.update(cx, |view, cx| view.apply_file_operation_event(event, cx));
        }
        if is_completed {
            completed = true;
            break;
        }
        if is_terminal {
            break;
        }
    }
    view.update(cx, |view, _| {
        assert!(
            completed,
            "retry ended as {:?}: {:?}",
            view.operations.latest().map(|operation| operation.status()),
            view.operations
                .latest()
                .and_then(|operation| operation.error())
        );
    });
    assert_eq!(
        fs::metadata(destination.join("large.bin")).unwrap().len(),
        FILE_SIZE
    );
    assert!(!destination.join(kept_name("large.bin")).exists());
    view.update(cx, |view, _| {
        assert!(view.operations.latest_retryable_id().is_none());
        assert_eq!(
            view.operations.latest().unwrap().status(),
            OperationStatus::Completed
        );
    });
    remove_fixture(&directory);
}

#[gpui::test]
fn conflict_prompt_skips_one_then_keeps_both_for_the_next_unresolved_item(cx: &mut TestAppContext) {
    let directory = fixture_dir();
    let source_dir = directory.join("source");
    let destination = directory.join("destination");
    fs::create_dir(&source_dir).unwrap();
    fs::create_dir(&destination).unwrap();
    let first = source_dir.join("first.txt");
    let second = source_dir.join("second.txt");
    let third = source_dir.join("third.txt");
    fs::write(&first, "first-new").unwrap();
    fs::write(&second, "second-new").unwrap();
    fs::write(&third, "third-new").unwrap();
    fs::write(destination.join("second.txt"), "second-existing").unwrap();
    fs::write(destination.join("third.txt"), "third-existing").unwrap();
    let services = NativeServices::new(ResourcePaths::test(&directory));
    let (view, window) =
        cx.add_window_view(|_, cx| DirectoryWindow::new(destination.clone(), services, cx));
    view.update(window, |view, cx| {
        view.start_service_events(cx);
        view.start_file_operation(
            FileOperationRequest {
                kind: FileOperationKind::Copy,
                sources: vec![first.clone(), second.clone(), third.clone()],
                destination: Some(destination.clone()),
                conflict_policy: ConflictPolicy::Error,
            },
            cx,
        );
    });
    let poll_deadline = Instant::now() + POLL_TIMEOUT;
    while Instant::now() < poll_deadline {
        window.run_until_parked();
        if view.update(window, |view, _| {
            !view.operation_ui.conflict_prompts.is_empty()
        }) {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    view.update(window, |view, _| {
        let prompt = view.operation_ui.conflict_prompts.front().unwrap();
        assert_eq!(prompt.request.sources, vec![second.clone(), third.clone()]);
        assert_eq!(prompt.current_source(), Some(second.as_path()));
    });
    window.simulate_resize(gpui::size(px(800.0), px(600.0)));
    window.run_until_parked();
    let backdrop = window.debug_bounds("file-conflict-backdrop").unwrap();
    let dialog = window.debug_bounds("file-conflict-dialog").unwrap();
    let header = window.debug_bounds("file-conflict-header").unwrap();
    let content = window.debug_bounds("file-conflict-content").unwrap();
    let footer = window.debug_bounds("file-conflict-footer").unwrap();
    assert_eq!(f32::from(backdrop.size.width), 800.0);
    assert_eq!(f32::from(backdrop.size.height), 600.0);
    assert_eq!(f32::from(dialog.size.width), 560.0);
    assert_eq!(dialog.center().x, backdrop.center().x);
    assert!((f32::from(dialog.center().y) - f32::from(backdrop.center().y)).abs() <= 0.5);
    assert_eq!(f32::from(header.size.height), 46.0);
    assert_eq!(f32::from(footer.size.height), 46.0);
    assert_eq!(header.top(), dialog.top() + px(1.0));
    assert_eq!(header.bottom(), content.top());
    assert_eq!(content.bottom(), footer.top());
    assert_eq!(footer.bottom() + px(1.0), dialog.bottom());
    let skip = window.debug_bounds("conflict-skip").unwrap().center();
    window.simulate_click(skip, gpui::Modifiers::default());

    let poll_deadline = Instant::now() + POLL_TIMEOUT;
    while Instant::now() < poll_deadline {
        window.run_until_parked();
        let third_is_current = view.update(window, |view, _| {
            view.operation_ui
                .conflict_prompts
                .front()
                .and_then(FileConflictPrompt::current_source)
                == Some(third.as_path())
        });
        if third_is_current {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    view.update(window, |view, _| {
        assert_eq!(
            view.operation_ui
                .conflict_prompts
                .front()
                .and_then(FileConflictPrompt::current_source),
            Some(third.as_path())
        );
    });
    window.run_until_parked();
    let keep_both = window.debug_bounds("conflict-keep-both").unwrap().center();
    window.simulate_click(keep_both, gpui::Modifiers::default());
    let poll_deadline = Instant::now() + POLL_TIMEOUT;
    while Instant::now() < poll_deadline {
        window.run_until_parked();
        if destination.join(kept_name("third.txt")).is_file()
            && view.update(window, |view, _| {
                view.operation_ui.conflict_prompts.is_empty()
            })
        {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }

    assert_eq!(
        fs::read_to_string(destination.join("first.txt")).unwrap(),
        "first-new"
    );
    assert_eq!(
        fs::read_to_string(destination.join("second.txt")).unwrap(),
        "second-existing"
    );
    assert!(!destination.join(kept_name("second.txt")).exists());
    assert_eq!(
        fs::read_to_string(destination.join("third.txt")).unwrap(),
        "third-existing"
    );
    assert_eq!(
        fs::read_to_string(destination.join(kept_name("third.txt"))).unwrap(),
        "third-new"
    );
    view.update(window, |view, _| {
        assert!(view.operation_ui.conflict_prompts.is_empty());
        assert!(view.operation_ui.conflict_continuations.is_empty());
        assert!(view.operations.latest_retryable_id().is_none());
    });
    remove_fixture(&directory);
}

#[gpui::test]
fn conflict_prompt_apply_to_all_replaces_every_unresolved_item(cx: &mut TestAppContext) {
    let directory = fixture_dir();
    let source_dir = directory.join("source");
    let destination = directory.join("destination");
    fs::create_dir(&source_dir).unwrap();
    fs::create_dir(&destination).unwrap();
    let first = source_dir.join("first.txt");
    let second = source_dir.join("second.txt");
    fs::write(&first, "first-new").unwrap();
    fs::write(&second, "second-new").unwrap();
    fs::write(destination.join("first.txt"), "first-existing").unwrap();
    fs::write(destination.join("second.txt"), "second-existing").unwrap();
    let services = NativeServices::new(ResourcePaths::test(&directory));
    let (view, window) =
        cx.add_window_view(|_, cx| DirectoryWindow::new(destination.clone(), services, cx));
    view.update(window, |view, cx| {
        view.start_service_events(cx);
        view.start_file_operation(
            FileOperationRequest {
                kind: FileOperationKind::Copy,
                sources: vec![first.clone(), second.clone()],
                destination: Some(destination.clone()),
                conflict_policy: ConflictPolicy::Error,
            },
            cx,
        );
    });
    let poll_deadline = Instant::now() + POLL_TIMEOUT;
    while Instant::now() < poll_deadline {
        window.run_until_parked();
        if view.update(window, |view, _| {
            !view.operation_ui.conflict_prompts.is_empty()
        }) {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    window.simulate_resize(gpui::size(px(800.0), px(600.0)));
    window.run_until_parked();
    window.update(|window, cx| {
        window.dispatch_event(
            gpui::PlatformInput::KeyDown(KeyDownEvent {
                keystroke: Keystroke::parse("a").unwrap(),
                is_held: true,
                prefer_character_input: false,
            }),
            cx,
        );
    });
    view.update(window, |view, _| {
        assert!(
            !view
                .operation_ui
                .conflict_prompts
                .front()
                .unwrap()
                .apply_to_all
        )
    });
    let apply_all = window.debug_bounds("conflict-apply-all").unwrap().center();
    window.simulate_click(apply_all, gpui::Modifiers::default());
    view.update(window, |view, _| {
        assert!(
            view.operation_ui
                .conflict_prompts
                .front()
                .unwrap()
                .apply_to_all
        )
    });
    let replace = window.debug_bounds("conflict-replace").unwrap().center();
    window.simulate_click(replace, gpui::Modifiers::default());
    let poll_deadline = Instant::now() + POLL_TIMEOUT;
    while Instant::now() < poll_deadline {
        window.run_until_parked();
        if fs::read_to_string(destination.join("first.txt"))
            .is_ok_and(|contents| contents == "first-new")
            && fs::read_to_string(destination.join("second.txt"))
                .is_ok_and(|contents| contents == "second-new")
        {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(
        fs::read_to_string(destination.join("first.txt")).unwrap(),
        "first-new"
    );
    assert_eq!(
        fs::read_to_string(destination.join("second.txt")).unwrap(),
        "second-new"
    );
    view.update(window, |view, _| {
        assert!(view.operation_ui.conflict_prompts.is_empty());
        assert!(view.operations.latest_retryable_id().is_none());
        assert!(!view.undo_ledger.can_undo(SystemTime::now()));
    });
    // Replaced files go to the Recycle Bin, whose shell handles can linger.
    remove_fixture(&directory);
}

#[gpui::test]
fn native_new_folder_prompt_applies_a_safe_filesystem_mutation(cx: &mut TestAppContext) {
    let directory = fixture_dir();
    let services = NativeServices::new(explorie_native_services::ResourcePaths::test(&directory));
    let (view, cx) =
        cx.add_window_view(|_, cx| DirectoryWindow::new(directory.clone(), services, cx));

    view.update(cx, |view, cx| {
        view.prompt_new_folder(cx);
        view.mutation.prompt.as_mut().unwrap().input = "GPUI proof".to_string();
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

    assert!(directory.join("GPUI proof").is_dir());
    view.update(cx, |view, _| {
        assert!(view.mutation.prompt.is_none());
        assert!(
            view.status_message
                .as_deref()
                .is_some_and(|message| message.contains("Created or renamed"))
        );
    });
    remove_fixture(&directory);
}

#[gpui::test]
fn permanent_delete_requires_exact_confirmation_and_never_records_undo_or_retry(
    cx: &mut TestAppContext,
) {
    let directory = fixture_dir();
    let file = directory.join("doomed.txt");
    let folder = directory.join("doomed-folder");
    fs::write(&file, "delete me").unwrap();
    fs::create_dir(&folder).unwrap();
    fs::write(folder.join("nested.txt"), "delete me too").unwrap();
    let services = NativeServices::new(explorie_native_services::ResourcePaths::test(&directory));
    let (view, cx) =
        cx.add_window_view(|_, cx| DirectoryWindow::new(directory.clone(), services, cx));
    let entry = |path: PathBuf, is_dir| FileEntry {
        id: Uuid::new_v4(),
        path,
        size: 9,
        modified: SystemTime::UNIX_EPOCH,
        created: None,
        permissions: None,
        hidden: false,
        is_dir,
        custom: std::collections::HashMap::new(),
        is_symlink: false,
        is_junction: false,
        link_target: None,
        has_xattrs: false,
        is_package: false,
        link_target_is_dir: false,
        is_cloud_placeholder: false,
        tags: Vec::new(),
    };

    view.update(cx, |view, cx| view.start_preview_helpers(cx));
    let poll_deadline = Instant::now() + POLL_TIMEOUT;
    while Instant::now() < poll_deadline {
        cx.run_until_parked();
        if view.update(cx, |view, _| !view.preview.helpers_loading) {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    view.update(cx, |view, _| {
        assert_eq!(
            view.preview
                .helpers
                .iter()
                .map(|helper| helper.name.as_str())
                .collect::<Vec<_>>(),
            vec!["FFmpeg", "LibreOffice", "ImageMagick"]
        );
        assert!(view.preview.helpers.iter().all(|helper| {
            helper.available == helper.error.is_none() && !helper.extensions.is_empty()
        }));
    });

    view.update(cx, |view, cx| {
        view.browser.replace_entries(vec![
            entry(file.clone(), false),
            entry(folder.clone(), true),
        ]);
        view.browser.select_all();
        view.prompt_permanent_delete_selected(cx);
        view.mutation.prompt.as_mut().unwrap().input = "delete".to_string();
        view.submit_mutation_prompt(cx);
    });

    assert!(file.is_file());
    assert!(folder.is_dir());
    view.update(cx, |view, _| {
        assert!(matches!(
            view.mutation.prompt.as_ref().map(|prompt| &prompt.kind),
            Some(MutationPromptKind::PermanentDelete { .. })
        ));
        assert!(
            view.status_message
                .as_deref()
                .is_some_and(|message| message.contains("DELETE exactly"))
        );
    });

    view.update(cx, |view, cx| {
        view.mutation.prompt.as_mut().unwrap().input = "DELETE".to_string();
        view.submit_mutation_prompt(cx);
    });
    let poll_deadline = Instant::now() + POLL_TIMEOUT;
    while Instant::now() < poll_deadline {
        cx.run_until_parked();
        let finished = view.update(cx, |view, _| {
            !view.mutation.in_progress
                && view.mutation.prompt.is_none()
                && view
                    .status_message
                    .as_deref()
                    .is_some_and(|message| message.contains("cannot be undone"))
        });
        if finished && !file.exists() && !folder.exists() {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }

    let status = view.update(cx, |view, _| view.status_message.clone());
    assert!(!file.exists(), "file remained after deletion: {status:?}");
    assert!(
        !folder.exists(),
        "folder remained after deletion: {status:?}"
    );
    view.update(cx, |view, _| {
        assert!(view.mutation.prompt.is_none());
        assert!(!view.mutation.in_progress);
        assert!(!view.undo_ledger.can_undo(SystemTime::now()));
        assert!(view.operations.latest_retryable_id().is_none());
        assert!(view.operations.latest().is_none());
        assert!(
            view.status_message
                .as_deref()
                .is_some_and(|message| message.contains("cannot be undone"))
        );
    });
    remove_fixture(&directory);
}

#[gpui::test]
fn native_archive_prompts_create_and_extract_a_real_zip(cx: &mut TestAppContext) {
    let directory = fixture_dir();
    let source = directory.join("source.txt");
    fs::write(&source, "archive proof").unwrap();
    let services = NativeServices::new(explorie_native_services::ResourcePaths::test(&directory));
    let (view, cx) =
        cx.add_window_view(|_, cx| DirectoryWindow::new(directory.clone(), services.clone(), cx));
    let entry = |path: PathBuf| FileEntry {
        id: Uuid::new_v4(),
        path,
        size: 13,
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
    };

    view.update(cx, |view, cx| {
        view.apply_service_event(
            ServiceEvent::ArchiveProgress(ArchiveProgressEvent {
                operation_id: "proof".to_string(),
                processed_bytes: 5,
                total_bytes: 10,
                current_path: source.to_string_lossy().into_owned(),
            }),
            cx,
        );
        assert_eq!(
            view.operation_ui
                .archive_progress
                .as_ref()
                .map(|progress| progress.processed_bytes),
            Some(5)
        );
        view.browser.replace_entries(vec![entry(source.clone())]);
        view.browser.select(source.clone());
        view.prompt_create_archive(cx);
        view.cycle_archive_format(cx);
        view.cycle_archive_format(cx);
        view.cycle_archive_format(cx);
        view.cycle_archive_format(cx);
        view.cycle_archive_compression(cx);
        assert!(matches!(
            view.mutation.prompt.as_ref().map(|prompt| &prompt.kind),
            Some(MutationPromptKind::ArchiveName {
                format: ArchiveFormat::Zip,
                compression_level: CompressionLevel::Best,
                ..
            })
        ));
        view.mutation.prompt.as_mut().unwrap().input = "bundle".to_string();
        view.submit_mutation_prompt(cx);
        assert!(matches!(
            view.mutation.prompt.as_ref().map(|prompt| &prompt.kind),
            Some(MutationPromptKind::ArchivePassword { .. })
        ));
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

    let archive = directory.join("bundle.zip");
    assert!(archive.is_file());
    view.update(cx, |view, cx| {
        view.browser.replace_entries(vec![entry(archive.clone())]);
        view.browser.select(archive.clone());
        view.inspect_selected_archive(cx);
    });
    let poll_deadline = Instant::now() + POLL_TIMEOUT;
    while Instant::now() < poll_deadline {
        cx.run_until_parked();
        if view.update(cx, |view, _| !view.preview.archive_inspection_loading) {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    view.update(cx, |view, _| {
        let (_, info) = view
            .preview
            .archive_inspection
            .as_ref()
            .expect("archive inspection");
        assert_eq!(info.entry_count, 1);
        assert_eq!(info.entries[0].path, "source.txt");
    });
    view.update(cx, |view, cx| {
        view.prompt_extract_archive(cx);
        view.mutation.prompt.as_mut().unwrap().input = "unpacked".to_string();
        view.submit_mutation_prompt(cx);
        assert!(matches!(
            view.mutation.prompt.as_ref().map(|prompt| &prompt.kind),
            Some(MutationPromptKind::ExtractPassword { .. })
        ));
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

    let extracted = directory.join("unpacked").join("source.txt");
    let extraction_state = view.update(cx, |view, _| {
        (
            view.status_message.clone(),
            view.mutation
                .prompt
                .as_ref()
                .and_then(|prompt| prompt.error.clone()),
        )
    });
    assert!(
        extracted.is_file(),
        "extraction did not produce {}: {:?}",
        extracted.display(),
        extraction_state
    );
    assert_eq!(fs::read_to_string(extracted).unwrap(), "archive proof");
    view.update(cx, |view, _| {
        assert!(view.mutation.prompt.is_none());
        assert!(!view.undo_ledger.can_undo(SystemTime::now()));
        assert!(
            view.status_message
                .as_deref()
                .is_some_and(|message| message.contains("Extracted"))
        );
    });
    remove_fixture(&directory);
}

#[gpui::test]
fn native_sevenzip_fallback_inspection_and_extraction(cx: &mut TestAppContext) {
    let directory = fixture_dir();
    let source = directory.join("source.txt");
    fs::write(&source, "7-Zip native proof").unwrap();
    // The fallback suffix selects the full engine; 7-Zip identifies the
    // actual ZIP contents itself. Core fixtures separately exercise XZ/WIM.
    let archive = directory.join("bundle.cab");
    explorie_core::archive::create_zip_archive(&[source], &archive, CompressionLevel::Normal)
        .unwrap();
    assert_eq!(preview_panel::route(&archive, false), PreviewRoute::Archive);
    assert_eq!(archive_base_name(&archive), "bundle");
    let services = NativeServices::new(explorie_native_services::ResourcePaths::test(&directory));
    let (view, cx) =
        cx.add_window_view(|_, cx| DirectoryWindow::new(directory.clone(), services, cx));
    view.update(cx, |view, cx| view.inspect_archive(archive.clone(), cx));
    let poll_deadline = Instant::now() + POLL_TIMEOUT;
    while Instant::now() < poll_deadline {
        cx.run_until_parked();
        if view.update(cx, |view, _| !view.preview.archive_inspection_loading) {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    view.update(cx, |view, cx| {
        let (_, info) = view
            .preview
            .archive_inspection
            .as_ref()
            .expect("7-Zip archive inspection");
        assert_eq!(info.entries[0].path, "source.txt");
        view.prompt_extract_archive_path(archive.clone(), cx);
        view.submit_mutation_prompt(cx);
        assert!(matches!(
            view.mutation.prompt.as_ref().map(|prompt| &prompt.kind),
            Some(MutationPromptKind::ExtractPassword { .. })
        ));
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
    assert_eq!(
        fs::read_to_string(directory.join("bundle/source.txt")).unwrap(),
        "7-Zip native proof"
    );
    view.update(cx, |view, _| {
        assert!(view.mutation.prompt.is_none());
        assert!(
            view.status_message
                .as_deref()
                .is_some_and(|message| message.contains("Extracted"))
        );
    });
    remove_fixture(&directory);
}

#[gpui::test]
fn file_operation_progress_redraws_are_throttled_but_completion_is_immediate(
    cx: &mut TestAppContext,
) {
    let directory = fixture_dir();
    let services = NativeServices::new(ResourcePaths::test(&directory));
    let (view, cx) =
        cx.add_window_view(|_, cx| DirectoryWindow::new(directory.clone(), services, cx));
    cx.run_until_parked();
    let job_id = "throttled-progress-job".to_string();
    view.update(cx, |view, _| {
        view.operations.track(
            job_id.clone(),
            FileOperationRequest {
                kind: FileOperationKind::Copy,
                sources: vec![directory.join("large.bin")],
                destination: Some(directory.join("copy")),
                conflict_policy: ConflictPolicy::Error,
            },
        );
    });
    let notifications = Rc::new(Cell::new(0_usize));
    let counter = Rc::clone(&notifications);
    let _subscription =
        cx.update(|_, cx| cx.observe(&view, move |_, _| counter.set(counter.get() + 1)));
    let event = |state, processed_bytes| FileOperationEvent {
        job_id: job_id.clone(),
        state,
        progress: Some(FileOperationProgress {
            processed_entries: 0,
            total_entries: 1,
            processed_bytes,
            total_bytes: 100,
            current_path: None,
        }),
        result: None,
        retryable_sources: Vec::new(),
        error: None,
    };

    for processed_bytes in 1..=50 {
        let progress = event(
            explorie_native_services::FileOperationState::Running,
            processed_bytes,
        );
        view.update(cx, |view, cx| view.apply_file_operation_event(progress, cx));
    }
    assert!(
        notifications.get() <= 2,
        "50 progress events caused {} redraws",
        notifications.get()
    );
    view.update(cx, |view, _| {
        let progress = view.operations.latest().unwrap().progress().unwrap();
        assert_eq!(progress.processed_bytes, 50);
    });
    // The coalesced updates are drawn by one trailing redraw.
    let before_catch_up = notifications.get();
    cx.executor().advance_clock(Duration::from_millis(150));
    cx.run_until_parked();
    assert_eq!(notifications.get(), before_catch_up + 1);

    let before_completion = notifications.get();
    let mut completed = event(explorie_native_services::FileOperationState::Completed, 100);
    completed.result = Some(FileOperationResult {
        processed_entries: 1,
        processed_bytes: 100,
        targets: Vec::new(),
        target_snapshots: Vec::new(),
        trashed: Vec::new(),
    });
    view.update(cx, |view, cx| {
        view.apply_file_operation_event(completed, cx)
    });
    assert!(notifications.get() > before_completion);
    view.update(cx, |view, _| {
        assert_eq!(
            view.operations.latest().unwrap().status(),
            OperationStatus::Completed
        );
        assert_eq!(
            view.status_message.as_deref(),
            Some("File operation completed")
        );
    });
    remove_fixture(&directory);
}

#[gpui::test]
fn active_native_mutations_block_close_and_render_wait_controls(cx: &mut TestAppContext) {
    let root = fixture_dir();
    let destination = root.join("destination");
    fs::create_dir(&destination).unwrap();
    let mut sources = Vec::new();
    for index in 0..500 {
        let path = root.join(format!("source-{index:03}.txt"));
        fs::write(&path, vec![b'x'; 4096]).unwrap();
        sources.push(path);
    }
    let services = NativeServices::new(ResourcePaths::test(&root));
    let operation_services = services.clone();
    let (view, cx) = cx.add_window_view(|_, cx| DirectoryWindow::new(root.clone(), services, cx));

    let job_id = operation_services
        .mutations
        .start_file_operation(FileOperationRequest {
            kind: FileOperationKind::Copy,
            sources,
            destination: Some(destination),
            conflict_policy: ConflictPolicy::Error,
        })
        .unwrap();
    view.update(cx, |view, cx| {
        assert!(!view.request_window_close(cx));
        assert!(view.mutation.exit_waiting);
    });
    cx.draw(
        gpui::point(px(0.0), px(0.0)),
        gpui::size(px(800.0), px(600.0)),
        |_, _| view.clone().into_element(),
    );
    view.update(cx, |view, cx| {
        view.cancel_operations_and_close(cx);
        assert!(view.mutation.exit_waiting);
        view.keep_app_open(cx);
        assert!(!view.mutation.exit_waiting);
    });
    operation_services.mutations.cancel_file_operation(&job_id);
    let poll_deadline = Instant::now() + POLL_TIMEOUT;
    while Instant::now() < poll_deadline {
        if operation_services.mutations.active_count() == 0 {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(operation_services.mutations.active_count(), 0);
    remove_fixture(&root);
}
