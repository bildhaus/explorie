use super::*;

/// Found on a real machine: after a remote drive mounted under a folder that
/// had failed to load, the folder reloaded but "Watcher unavailable" stayed,
/// even after Refresh, because nothing retried the watcher.
#[gpui::test]
fn retrying_a_folder_that_now_exists_restarts_its_watcher(cx: &mut TestAppContext) {
    let directory = fixture_dir();
    let missing = directory.join("not-mounted-yet");
    let services = NativeServices::new(ResourcePaths::test(&directory));
    let (view, window) =
        cx.add_window_view(|_, cx| DirectoryWindow::new(directory.clone(), services, cx));
    window.simulate_resize(gpui::size(px(800.0), px(600.0)));
    view.update(window, |view, cx| view.navigate_to(missing.clone(), cx));
    wait_for_view(&view, window, "the missing folder to fail", |view| {
        matches!(view.listing.state, ListingState::Failed(_))
            && matches!(view.watcher.status, WatchStatus::Unavailable(_))
    });

    fs::create_dir(&missing).unwrap();
    fs::write(missing.join("arrived.txt"), "arrived").unwrap();
    window.run_until_parked();
    let retry = window.debug_bounds("retry-listing").unwrap().center();
    window.simulate_click(retry, gpui::Modifiers::default());
    wait_for_view(&view, window, "the folder and its watcher", |view| {
        matches!(view.listing.state, ListingState::Ready)
            && matches!(view.watcher.status, WatchStatus::Watching)
    });
    remove_fixture(&directory);
}

#[gpui::test]
fn folder_load_failure_restores_retry_picker_and_recovery_geometry(cx: &mut TestAppContext) {
    let directory = fixture_dir();
    let alternate = directory.join("alternate");
    fs::create_dir(&alternate).unwrap();
    fs::write(alternate.join("recovered.txt"), "recovered").unwrap();
    let services = NativeServices::new(ResourcePaths::test(&directory));
    let (view, window) =
        cx.add_window_view(|_, cx| DirectoryWindow::new(directory.clone(), services, cx));
    window.simulate_resize(gpui::size(px(800.0), px(600.0)));
    view.update(window, |view, cx| {
        view.listing.state = ListingState::Failed("Access denied".to_string());
        cx.notify();
    });
    window.run_until_parked();

    let surface = window.debug_bounds("listing-drop-surface").unwrap();
    let recovery = window.debug_bounds("listing-error").unwrap();
    assert_eq!(recovery, surface);
    assert!(f32::from(recovery.size.height) >= 240.0);
    assert!(window.debug_bounds("retry-listing").is_some());
    assert!(window.debug_bounds("choose-another-folder").is_some());

    view.update(window, |view, cx| {
        view.complete_folder_picker(Err("Dialog unavailable".to_string()), cx);
    });
    window.run_until_parked();
    assert!(window.debug_bounds("folder-picker-error").is_some());
    view.update(window, |view, _| {
        assert_eq!(
            view.navigation_ui.folder_picker_error.as_deref(),
            Some("Dialog unavailable")
        );
        assert!(!view.navigation_ui.folder_picker_active);
    });

    let retry = window.debug_bounds("retry-listing").unwrap().center();
    window.simulate_click(retry, gpui::Modifiers::default());
    let poll_deadline = Instant::now() + POLL_TIMEOUT;
    while Instant::now() < poll_deadline {
        window.run_until_parked();
        if view.update(window, |view, _| {
            matches!(view.listing.state, ListingState::Ready)
        }) {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    view.update(window, |view, cx| {
        assert!(matches!(view.listing.state, ListingState::Ready));
        view.listing.state = ListingState::Failed("Folder disappeared".to_string());
        view.navigation_ui.folder_picker_active = true;
        view.navigation_ui.folder_picker_error = None;
        cx.notify();
    });
    window.run_until_parked();
    assert!(window.debug_bounds("choose-another-folder").is_some());

    view.update(window, |view, cx| {
        view.complete_folder_picker(Ok(Some(alternate.clone())), cx);
    });
    let poll_deadline = Instant::now() + POLL_TIMEOUT;
    while Instant::now() < poll_deadline {
        window.run_until_parked();
        if view.update(window, |view, _| {
            matches!(view.listing.state, ListingState::Ready)
        }) {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    view.update(window, |view, _| {
        assert_eq!(view.browser.path(), alternate);
        assert!(matches!(view.listing.state, ListingState::Ready));
        assert_eq!(view.browser.visible_entries().len(), 1);
        assert_eq!(
            view.browser.visible_entries()[0]
                .path
                .file_name()
                .and_then(|name| name.to_str()),
            Some("recovered.txt")
        );
        assert!(!view.navigation_ui.folder_picker_active);
        assert!(view.navigation_ui.folder_picker_error.is_none());
    });
    remove_fixture(&directory);
}

#[test]
fn watcher_events_are_scoped_and_fail_recoverably() {
    let path = PathBuf::from("current");
    let paths = vec![path.clone()];
    let old_paths = vec![PathBuf::from("old")];
    let changed = WatcherEvent {
        registration_id: 4,
        state: WatcherState::Changed,
        paths: vec![path.join("changed.txt")],
        error: None,
    };
    assert_eq!(
        watcher_disposition(7, &paths, 6, &paths, &changed),
        WatcherDisposition::Ignore
    );
    assert_eq!(
        watcher_disposition(7, &paths, 7, &old_paths, &changed),
        WatcherDisposition::Ignore
    );
    assert_eq!(
        watcher_disposition(7, &paths, 7, &paths, &changed),
        WatcherDisposition::Refresh
    );

    let failed = WatcherEvent {
        registration_id: 4,
        state: WatcherState::Failed,
        paths: vec![path.clone()],
        error: Some(ServiceError::new(
            explorie_native_services::ErrorCode::Io,
            "watch access denied",
        )),
    };
    assert_eq!(
        watcher_disposition(7, &paths, 7, &paths, &failed),
        WatcherDisposition::Stop("watch access denied".to_string())
    );
}

#[gpui::test]
fn watcher_bursts_allow_in_flight_listings_to_finish(cx: &mut TestAppContext) {
    let directory = fixture_dir();
    let services = NativeServices::new(ResourcePaths::test(&directory));
    let (view, window) =
        cx.add_window_view(|_, cx| DirectoryWindow::new(directory.clone(), services, cx));
    view.update(window, |view, cx| {
        for mode in [ViewMode::List, ViewMode::Grid, ViewMode::Column] {
            view.browser.set_view_mode(mode);
            view.start_listing(cx);
            let generation = if mode == ViewMode::Column {
                view.column_view.generation
            } else {
                view.listing.generation
            };
            let paths = view.watched_paths();
            for _ in 0..20 {
                assert!(view.apply_watcher_event(
                    view.watcher.generation,
                    &paths,
                    WatcherEvent {
                        registration_id: 1,
                        state: WatcherState::Changed,
                        paths: vec![directory.join("changed.txt")],
                        error: None,
                    },
                    cx,
                ));
            }
            let current = if mode == ViewMode::Column {
                view.column_view.generation
            } else {
                view.listing.generation
            };
            assert_eq!(current, generation, "watcher canceled {mode:?} listing");
            assert!(view.watcher.refresh_pending);

            let stale = DirectoryEvent::Failed {
                generation: generation.wrapping_sub(1),
                request: ListRequest {
                    path: directory.clone(),
                    calc_dir_size: false,
                },
                error: ServiceError::new(ErrorCode::Io, "stale failure"),
            };
            if mode == ViewMode::Column {
                view.apply_column_event(stale, cx);
            } else {
                view.apply_event(stale, cx);
            }
            assert!(view.watcher.refresh_pending);
            assert!(view.listing_in_flight());

            // Deliver a held listing result after the burst, without relying on
            // filesystem speed or test-executor scheduling to produce the race.
            let listing_paths = if mode == ViewMode::Column {
                view.column_view.columns.paths()
            } else {
                vec![directory.clone()]
            };
            for path in &listing_paths {
                if mode == ViewMode::Column && path != &directory {
                    view.apply_column_event(
                        DirectoryEvent::Failed {
                            generation,
                            request: ListRequest {
                                path: path.clone(),
                                calc_dir_size: false,
                            },
                            error: ServiceError::new(ErrorCode::Io, "ancestor unavailable"),
                        },
                        cx,
                    );
                    continue;
                }
                let event = DirectoryEvent::Listed {
                    generation,
                    request: ListRequest {
                        path: path.clone(),
                        calc_dir_size: false,
                    },
                    entries: vec![absolute_entry(path.join("before-refresh.txt"))],
                    warning: None,
                };
                if mode == ViewMode::Column {
                    view.apply_column_event(event, cx);
                } else {
                    view.apply_event(event, cx);
                }
            }
            assert_eq!(
                view.browser.entries()[0].path,
                directory.join("before-refresh.txt")
            );
            assert!(!view.watcher.refresh_pending);
            let refreshed = if mode == ViewMode::Column {
                view.column_view.generation
            } else {
                view.listing.generation
            };
            assert_eq!(refreshed, generation + 1, "burst must schedule one refresh");
            for path in listing_paths {
                let event = DirectoryEvent::Listed {
                    generation: refreshed,
                    request: ListRequest {
                        path: path.clone(),
                        calc_dir_size: false,
                    },
                    entries: vec![absolute_entry(path.join("after-refresh.txt"))],
                    warning: None,
                };
                if mode == ViewMode::Column {
                    view.apply_column_event(event, cx);
                } else {
                    view.apply_event(event, cx);
                }
            }
            assert!(!view.listing_in_flight());
            assert!(matches!(view.listing.state, ListingState::Ready));
            assert_eq!(
                view.browser.entries()[0].path,
                directory.join("after-refresh.txt")
            );
            view.watcher.refresh_pending = true;
            view.start_listing(cx);
            assert!(
                !view.watcher.refresh_pending,
                "new navigation clears old refresh"
            );
            view.listing.task = None;
            view.column_view.tasks.clear();
        }
    });
    remove_fixture(&directory);
}

#[gpui::test]
fn listing_warnings_reach_the_status_line_and_toast_once(cx: &mut TestAppContext) {
    let directory = fixture_dir();
    fs::write(directory.join("notes.txt"), "notes").unwrap();
    fs::write(directory.join(".explorie.json"), "{ not json").unwrap();
    let services = NativeServices::new(ResourcePaths::test(&directory));
    let (view, cx) =
        cx.add_window_view(|_, cx| DirectoryWindow::new(directory.clone(), services, cx));
    view.update(cx, |view, cx| view.start_listing(cx));
    wait_for_view(&view, cx, "the first listing", |view| {
        matches!(view.listing.state, ListingState::Ready) && view.listing.warning.is_some()
    });
    view.update(cx, |view, cx| {
        assert_eq!(view.browser.entries().len(), 1);
        let warning = view.current_listing_warning().unwrap().to_string();
        assert!(warning.contains(".explorie.json"), "{warning}");
        let toast = view
            .toasts
            .current
            .as_ref()
            .expect("the warning is announced");
        assert_eq!(toast.kind, ToastKind::Warning);
        assert_eq!(toast.message, warning);
        view.dismiss_toast(cx);
        view.refresh(cx);
    });
    wait_for_view(&view, cx, "the refresh", |view| {
        matches!(view.listing.state, ListingState::Ready)
    });
    view.update(cx, |view, _| {
        assert!(
            view.toasts.current.is_none(),
            "a refresh must not repeat the toast"
        );
        assert!(view.toasts.queue.is_empty());
        assert!(
            view.current_listing_warning()
                .is_some_and(|warning| warning.contains(".explorie.json")),
            "the status line keeps the warning"
        );
    });

    fs::remove_file(directory.join(".explorie.json")).unwrap();
    view.update(cx, |view, cx| view.refresh(cx));
    wait_for_view(&view, cx, "the clean listing", |view| {
        matches!(view.listing.state, ListingState::Ready) && view.listing.warning.is_none()
    });
    view.update(cx, |view, _| {
        assert_eq!(view.current_listing_warning(), None);
        assert!(view.listing.announced_warnings.is_empty());
    });
    remove_fixture(&directory);
}

fn changed_event(paths: Vec<PathBuf>) -> WatcherEvent {
    WatcherEvent {
        registration_id: 1,
        state: WatcherState::Changed,
        paths,
        error: None,
    }
}

#[gpui::test]
fn watcher_changes_patch_listed_entries_without_relisting(cx: &mut TestAppContext) {
    let directory = fixture_dir();
    for (name, contents) in [
        ("keep.txt", "keep"),
        ("delete.txt", "delete"),
        ("modify.txt", "1"),
        ("rename-me.txt", "rename"),
    ] {
        fs::write(directory.join(name), contents).unwrap();
    }
    let resources = fixture_dir();
    let services = NativeServices::new(ResourcePaths::test(&resources));
    let (view, cx) =
        cx.add_window_view(|_, cx| DirectoryWindow::new(directory.clone(), services, cx));
    view.update(cx, |view, cx| view.start_listing(cx));
    wait_for_view(&view, cx, "the initial listing", |view| {
        matches!(view.listing.state, ListingState::Ready) && view.browser.entries().len() == 4
    });
    let generation = view.update(cx, |view, _| {
        // Deliver events by hand; the native watcher's timing is not under test.
        view.watcher.task = None;
        view.browser.select(directory.join("keep.txt"));
        view.listing.generation
    });

    fs::write(directory.join("created.txt"), "new").unwrap();
    fs::remove_file(directory.join("delete.txt")).unwrap();
    fs::write(directory.join("modify.txt"), "12345").unwrap();
    fs::rename(
        directory.join("rename-me.txt"),
        directory.join("renamed.txt"),
    )
    .unwrap();
    view.update(cx, |view, cx| {
        let changed = ["created.txt", "delete.txt", "modify.txt", "rename-me.txt"]
            .into_iter()
            .map(|name| directory.join(name))
            .collect();
        assert!(view.apply_watcher_event(
            view.watcher.generation,
            &view.watched_paths(),
            changed_event(changed),
            cx,
        ));
        // A burst while the first patch is in flight is applied after it.
        assert!(view.apply_watcher_event(
            view.watcher.generation,
            &view.watched_paths(),
            changed_event(vec![directory.join("renamed.txt")]),
            cx,
        ));
        assert!(view.watcher.patch_task.is_some());
    });
    wait_for_view(&view, cx, "the watcher patch", |view| {
        view.watcher.patch_task.is_none()
    });
    view.update(cx, |view, _| {
        let names: Vec<_> = view
            .browser
            .visible_entries()
            .iter()
            .map(|entry| file_name(entry))
            .collect();
        assert_eq!(
            names,
            ["created.txt", "keep.txt", "modify.txt", "renamed.txt"]
        );
        let modified = view
            .browser
            .visible_entries()
            .iter()
            .find(|entry| entry.path.ends_with("modify.txt"))
            .unwrap();
        assert_eq!(modified.size, 5);
        assert_eq!(view.listing.generation, generation, "patches never re-list");
        assert!(matches!(view.listing.state, ListingState::Ready));
        assert_eq!(
            view.browser.selected_path(),
            Some(directory.join("keep.txt").as_path())
        );
    });

    // A folder that failed to list is re-listed rather than patched.
    view.update(cx, |view, cx| {
        view.listing.state = ListingState::Failed("unreadable".to_string());
        assert!(view.apply_watcher_event(
            view.watcher.generation,
            &view.watched_paths(),
            changed_event(vec![directory.join("keep.txt")]),
            cx,
        ));
        assert_eq!(view.listing.generation, generation + 1);
        assert!(view.watcher.patch_task.is_none());
    });
    wait_for_view(&view, cx, "the re-listing", |view| {
        matches!(view.listing.state, ListingState::Ready)
    });

    // Overflow arrives as the watched root: fall back to a full refresh.
    view.update(cx, |view, cx| {
        assert!(view.apply_watcher_event(
            view.watcher.generation,
            &view.watched_paths(),
            changed_event(vec![directory.clone()]),
            cx,
        ));
        assert_eq!(view.listing.generation, generation + 2);
        assert!(view.watcher.patch_task.is_none());
    });
    wait_for_view(&view, cx, "the fallback listing", |view| {
        matches!(view.listing.state, ListingState::Ready)
    });
    remove_fixture(&directory);
    remove_fixture(&resources);
}

#[gpui::test]
fn column_watcher_changes_patch_only_the_affected_columns(cx: &mut TestAppContext) {
    let directory = fixture_dir();
    let leaf = directory.join("leaf");
    fs::create_dir(&leaf).unwrap();
    fs::write(leaf.join("inside.txt"), "inside").unwrap();
    let resources = fixture_dir();
    let services = NativeServices::new(ResourcePaths::test(&resources));
    let (view, cx) = cx.add_window_view(|_, cx| DirectoryWindow::new(leaf.clone(), services, cx));
    view.update(cx, |view, cx| view.set_view_mode(ViewMode::Column, cx));
    wait_for_view(&view, cx, "the column listings", |view| {
        !view.listing_in_flight() && view.browser.entries().len() == 1
    });
    let generation = view.update(cx, |view, _| {
        view.watcher.task = None;
        view.column_view.generation
    });

    fs::write(leaf.join("created.txt"), "new").unwrap();
    fs::write(directory.join("sibling.txt"), "sibling").unwrap();
    view.update(cx, |view, cx| {
        assert!(view.apply_watcher_event(
            view.watcher.generation,
            &view.watched_paths(),
            changed_event(vec![
                leaf.join("created.txt"),
                directory.join("sibling.txt")
            ]),
            cx,
        ));
    });
    wait_for_view(&view, cx, "the column patch", |view| {
        view.watcher.patch_task.is_none()
    });
    view.update(cx, |view, _| {
        assert_eq!(
            view.column_view.generation, generation,
            "patches never re-list"
        );
        let column_names = |path: &Path| -> Vec<String> {
            view.column_view
                .columns
                .columns()
                .iter()
                .find(|column| column.path() == path)
                .unwrap()
                .visible_entries(&view.browser)
                .iter()
                .map(|entry| file_name(entry))
                .collect()
        };
        assert_eq!(column_names(&leaf), ["created.txt", "inside.txt"]);
        assert_eq!(column_names(&directory), ["leaf", "sibling.txt"]);
        assert_eq!(view.browser.entries().len(), 2);
    });
    remove_fixture(&directory);
    remove_fixture(&resources);
}

#[gpui::test]
fn watcher_invalidated_smart_search_restarts_but_user_cancel_stays_stopped(
    cx: &mut TestAppContext,
) {
    let directory = fixture_dir();
    let services = NativeServices::new(ResourcePaths::test(&directory));
    let (view, window) =
        cx.add_window_view(|_, cx| DirectoryWindow::new(directory.clone(), services, cx));
    view.update(window, |view, cx| {
        let id = view.browser.save_smart_folder(
            "Text".into(),
            SearchCriteria {
                search_paths: vec![directory.clone()],
                ..SearchCriteria::default()
            },
        );
        assert!(view.browser.activate_smart_folder(id));
        view.start_listing(cx);
        let generation = view.search.generation;
        assert!(view.apply_watcher_event(
            view.watcher.generation,
            &view.watched_paths(),
            WatcherEvent {
                registration_id: 1,
                state: WatcherState::Changed,
                paths: vec![directory.join("new.txt")],
                error: None,
            },
            cx
        ));
        assert_eq!(view.search.generation, generation + 1);
        view.apply_search_event(
            SearchEvent::Failed {
                generation,
                error: ServiceError::new(ErrorCode::Cancelled, "invalidated search"),
            },
            cx,
        );
        assert!(view.search.task.is_some());
        view.cancel_smart_search(cx);
        assert!(view.search.task.is_none());
        assert!(!view.watcher.refresh_pending);
    });
    remove_fixture(&directory);
}
