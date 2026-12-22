use super::*;

#[test]
fn remote_retry_policy_is_bounded_and_exposes_actionable_details() {
    assert_eq!(remote_retry_delay(1), REMOTE_RETRY_BASE_DELAY);
    assert_eq!(remote_retry_delay(2), REMOTE_RETRY_BASE_DELAY * 2);
    let profile = remote_profile("retry-policy");
    let error =
        ServiceError::new(ErrorCode::RemoteUnavailable, "remote is offline").retryable(true);
    let status = remote_status(&profile.id, RemoteDriveState::Error, None, Some(error));
    let waiting = RemoteRetryState {
        attempt: 1,
        max_attempts: REMOTE_CONNECT_MAX_ATTEMPTS,
        phase: RemoteRetryPhase::Waiting,
        delay: Some(REMOTE_RETRY_BASE_DELAY),
    };
    let waiting_detail = remote_profile_detail(&profile, &status, Some(&waiting));
    assert!(waiting_detail.contains("Retrying in"));
    assert!(waiting_detail.contains("attempt 1 of 3"));

    let exhausted = RemoteRetryState {
        attempt: REMOTE_CONNECT_MAX_ATTEMPTS,
        max_attempts: REMOTE_CONNECT_MAX_ATTEMPTS,
        phase: RemoteRetryPhase::Exhausted,
        delay: None,
    };
    let terminal_detail = remote_profile_detail(&profile, &status, Some(&exhausted));
    assert!(terminal_detail.contains("Gave up after 3 attempts"));
    assert!(terminal_detail.contains("Check the connection and rclone configuration"));
}

#[gpui::test]
fn remote_connect_retries_with_bounded_backoff_and_recovers(cx: &mut TestAppContext) {
    let root = fixture_dir();
    let resources = ResourcePaths::test(&root);
    let backend = Arc::new(FakeGpuiRemoteBackend::default());
    backend.state.lock().unwrap().fail_starts_remaining = 2;
    let services = NativeServices::with_remote_backend(
        resources,
        Arc::clone(&backend) as Arc<dyn RemoteDriveBackend>,
    );
    let id = Uuid::new_v4().to_string();
    let profile = remote_profile(&id);
    let (view, cx) = cx.add_window_view(|_, cx| DirectoryWindow::new(root.clone(), services, cx));

    view.update(cx, |view, cx| {
        view.settings.remote_profiles = vec![profile];
        view.connect_remote_profile(id.clone(), cx);
    });
    let poll_deadline = Instant::now() + POLL_TIMEOUT;
    while Instant::now() < poll_deadline {
        cx.run_until_parked();
        if view.read_with(cx, |view, _| {
            view.remote
                .statuses
                .get(&id)
                .is_some_and(|status| status.state == RemoteDriveState::Connected)
        }) {
            break;
        }
        if let Some(delay) = view.read_with(cx, |view, _| {
            view.remote.retries.get(&id).and_then(|retry| retry.delay)
        }) {
            cx.executor().advance_clock(delay);
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    view.update(cx, |view, _| {
        assert_eq!(backend.state.lock().unwrap().start_attempts, 3);
        assert_eq!(
            view.remote.statuses.get(&id).unwrap().state,
            RemoteDriveState::Connected
        );
        assert!(!view.remote.retries.contains_key(&id));
    });
    remove_fixture(&root);
}

#[gpui::test]
fn remote_connect_gives_up_and_scheduled_retry_can_be_cancelled(cx: &mut TestAppContext) {
    let root = fixture_dir();
    let resources = ResourcePaths::test(&root);
    let backend = Arc::new(FakeGpuiRemoteBackend::default());
    backend.state.lock().unwrap().fail_start = true;
    let services = NativeServices::with_remote_backend(
        resources,
        Arc::clone(&backend) as Arc<dyn RemoteDriveBackend>,
    );
    let terminal_id = Uuid::new_v4().to_string();
    let cancelled_id = Uuid::new_v4().to_string();
    let terminal_profile = remote_profile(&terminal_id);
    let cancelled_profile = remote_profile(&cancelled_id);
    let (view, cx) = cx.add_window_view(|_, cx| DirectoryWindow::new(root.clone(), services, cx));

    view.update(cx, |view, cx| {
        view.settings.remote_profiles = vec![terminal_profile, cancelled_profile];
        view.connect_remote_profile(terminal_id.clone(), cx);
    });
    let poll_deadline = Instant::now() + POLL_TIMEOUT;
    while Instant::now() < poll_deadline {
        cx.run_until_parked();
        if view.read_with(cx, |view, _| {
            view.remote
                .retries
                .get(&terminal_id)
                .is_some_and(|retry| retry.phase == RemoteRetryPhase::Exhausted)
        }) {
            break;
        }
        if let Some(delay) = view.read_with(cx, |view, _| {
            view.remote
                .retries
                .get(&terminal_id)
                .and_then(|retry| retry.delay)
        }) {
            cx.executor().advance_clock(delay);
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    view.update(cx, |view, cx| {
        assert_eq!(backend.state.lock().unwrap().start_attempts, 3);
        let retry = view.remote.retries.get(&terminal_id).unwrap();
        assert_eq!(retry.attempt, REMOTE_CONNECT_MAX_ATTEMPTS);
        assert_eq!(retry.phase, RemoteRetryPhase::Exhausted);
        let detail = remote_profile_detail(
            &view.settings.remote_profiles[0],
            view.remote.statuses.get(&terminal_id).unwrap(),
            Some(retry),
        );
        assert!(detail.contains("Gave up after 3 attempts"));

        view.connect_remote_profile(cancelled_id.clone(), cx);
    });
    let poll_deadline = Instant::now() + POLL_TIMEOUT;
    while Instant::now() < poll_deadline {
        cx.run_until_parked();
        if view.read_with(cx, |view, _| {
            view.remote
                .retries
                .get(&cancelled_id)
                .is_some_and(|retry| retry.phase == RemoteRetryPhase::Waiting)
        }) {
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    view.update(cx, |view, _| {
        assert_eq!(backend.state.lock().unwrap().start_attempts, 4);
        view.cancel_remote_connect_attempt(&cancelled_id);
        assert!(!view.remote.retries.contains_key(&cancelled_id));
        assert_eq!(
            view.remote.statuses.get(&cancelled_id).unwrap().state,
            RemoteDriveState::Disconnected
        );
    });
    cx.executor().advance_clock(REMOTE_RETRY_BASE_DELAY * 2);
    cx.run_until_parked();
    assert_eq!(backend.state.lock().unwrap().start_attempts, 4);
    remove_fixture(&root);
}

#[gpui::test]
fn remote_status_polling_detects_degradation_reconnects_and_stops_when_disabled(
    cx: &mut TestAppContext,
) {
    let root = fixture_dir();
    let resources = ResourcePaths::test(&root);
    let backend = Arc::new(FakeGpuiRemoteBackend::default());
    let services = NativeServices::with_remote_backend(
        resources,
        Arc::clone(&backend) as Arc<dyn RemoteDriveBackend>,
    );
    let id = Uuid::new_v4().to_string();
    let profile = remote_profile(&id);
    let (view, cx) = cx.add_window_view(|_, cx| DirectoryWindow::new(root.clone(), services, cx));

    view.update(cx, |view, cx| {
        view.settings.behavior.remote_drives_enabled = true;
        view.settings.remote_profiles = vec![profile];
        view.connect_remote_profile(id.clone(), cx);
    });
    let poll_deadline = Instant::now() + POLL_TIMEOUT;
    while Instant::now() < poll_deadline {
        cx.run_until_parked();
        if view.read_with(cx, |view, _| {
            view.remote
                .statuses
                .get(&id)
                .is_some_and(|status| status.state == RemoteDriveState::Connected)
        }) {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    view.update(cx, |view, cx| {
        assert_eq!(backend.state.lock().unwrap().start_attempts, 1);
        view.start_remote_status_polling(cx);
        let mut state = backend.state.lock().unwrap();
        state.quit_requested = true;
        state.fail_starts_remaining = 1;
    });
    cx.executor().advance_clock(REMOTE_STATUS_POLL_INTERVAL);
    let poll_deadline = Instant::now() + POLL_TIMEOUT;
    while Instant::now() < poll_deadline {
        cx.run_until_parked();
        if view.read_with(cx, |view, _| {
            view.remote
                .retries
                .get(&id)
                .is_some_and(|retry| retry.phase == RemoteRetryPhase::Waiting)
        }) {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    view.update(cx, |view, _| {
        assert_eq!(backend.state.lock().unwrap().start_attempts, 2);
        assert!(
            view.toasts
                .current
                .as_ref()
                .is_some_and(|toast| toast.message.contains("disconnected; reconnecting"))
        );
        assert_eq!(
            view.remote.retries.get(&id).unwrap().phase,
            RemoteRetryPhase::Waiting
        );
    });
    cx.executor().advance_clock(REMOTE_RETRY_BASE_DELAY);
    let poll_deadline = Instant::now() + POLL_TIMEOUT;
    while Instant::now() < poll_deadline {
        cx.run_until_parked();
        if view.read_with(cx, |view, _| {
            view.remote
                .statuses
                .get(&id)
                .is_some_and(|status| status.state == RemoteDriveState::Connected)
                && !view.remote.retries.contains_key(&id)
        }) {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    view.update(cx, |view, cx| {
        assert_eq!(backend.state.lock().unwrap().start_attempts, 3);
        assert_eq!(
            view.remote.statuses.get(&id).unwrap().state,
            RemoteDriveState::Connected
        );
        view.toggle_remote_drives(cx);
        assert!(view.remote.disable_pending);
    });
    let poll_deadline = Instant::now() + POLL_TIMEOUT;
    while Instant::now() < poll_deadline {
        cx.run_until_parked();
        if view.read_with(cx, |view, _| !view.remote.disable_pending) {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    view.update(cx, |view, _| {
        assert!(!view.settings.behavior.remote_drives_enabled);
        assert!(view.remote.poll_task.is_none());
        assert!(view.remote.statuses.is_empty());
        backend.state.lock().unwrap().quit_requested = true;
    });
    cx.executor().advance_clock(REMOTE_STATUS_POLL_INTERVAL * 2);
    cx.run_until_parked();
    view.update(cx, |view, _| {
        assert_eq!(backend.state.lock().unwrap().start_attempts, 3);
        assert!(view.remote.statuses.is_empty());
    });
    remove_fixture(&root);
}

#[gpui::test]
fn native_remote_manager_connects_blocks_pending_disconnect_and_removes_cleanly(
    cx: &mut TestAppContext,
) {
    let root = fixture_dir();
    let resources = ResourcePaths::test(&root);
    let backend = Arc::new(FakeGpuiRemoteBackend::default());
    let services = NativeServices::with_remote_backend(
        resources.clone(),
        Arc::clone(&backend) as Arc<dyn RemoteDriveBackend>,
    );
    let id = Uuid::new_v4().to_string();
    let profile = remote_profile(&id);
    let (view, cx) = cx.add_window_view(|_, cx| {
        let mut view = DirectoryWindow::restore(root.clone(), false, services, cx);
        view.settings.behavior.remote_drives_enabled = true;
        view.settings.remote_profiles = vec![profile];
        view.persist_settings();
        view.start_service_events(cx);
        view.start_remote_drives(cx);
        view
    });

    let poll_deadline = Instant::now() + POLL_TIMEOUT;
    while Instant::now() < poll_deadline {
        cx.run_until_parked();
        if view.read_with(cx, |view, _| {
            view.remote
                .statuses
                .get(&id)
                .is_some_and(|status| status.state == RemoteDriveState::Connected)
        }) {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    view.update(cx, |view, cx| {
        assert_eq!(backend.state.lock().unwrap().started, 1);
        assert_eq!(
            view.remote.statuses.get(&id).unwrap().state,
            RemoteDriveState::Connected
        );
        view.open_remote_drive_manager(cx);
    });
    cx.draw(
        gpui::point(px(0.0), px(0.0)),
        gpui::size(px(900.0), px(650.0)),
        |_, _| view.clone().into_element(),
    );

    backend.state.lock().unwrap().pending_uploads = 2;
    view.update(cx, |view, cx| {
        view.disconnect_remote_profile(id.clone(), false, cx);
    });
    let poll_deadline = Instant::now() + POLL_TIMEOUT;
    while Instant::now() < poll_deadline {
        cx.run_until_parked();
        if view.read_with(cx, |view, _| view.remote.blocked_disconnect.is_some()) {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    view.update(cx, |view, cx| {
        let blocked = view.remote.blocked_disconnect.as_ref().unwrap();
        assert_eq!(blocked.pending_uploads, 2);
        view.disconnect_remote_profile(id.clone(), true, cx);
    });
    let poll_deadline = Instant::now() + POLL_TIMEOUT;
    while Instant::now() < poll_deadline {
        cx.run_until_parked();
        if view.read_with(cx, |view, _| {
            view.remote
                .statuses
                .get(&id)
                .is_some_and(|status| status.state == RemoteDriveState::Disconnected)
        }) {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    view.update(cx, |view, cx| {
        assert_eq!(backend.state.lock().unwrap().stopped, 1);
        view.request_remote_profile_delete(id.clone(), cx);
        view.confirm_remote_profile_delete(id.clone(), cx);
    });
    let poll_deadline = Instant::now() + POLL_TIMEOUT;
    while Instant::now() < poll_deadline {
        cx.run_until_parked();
        if view.read_with(cx, |view, _| view.settings.remote_profiles.is_empty()) {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    view.update(cx, |view, _| {
        assert!(view.settings.remote_profiles.is_empty());
        view.settings_store.as_ref().unwrap().flush();
    });
    remove_fixture(&root);
}

#[gpui::test]
fn folder_in_a_disconnected_remote_drive_offers_to_connect_and_reloads(cx: &mut TestAppContext) {
    let root = fixture_dir();
    let resources = ResourcePaths::test(&root);
    let backend = Arc::new(FakeGpuiRemoteBackend::default());
    let services = NativeServices::with_remote_backend(
        resources,
        Arc::clone(&backend) as Arc<dyn RemoteDriveBackend>,
    );
    let id = Uuid::new_v4().to_string();
    let profile = remote_profile(&id);
    let mount = remote_mount_path(&profile).unwrap();
    let (view, window) =
        cx.add_window_view(|_, cx| DirectoryWindow::new(root.clone(), services, cx));
    window.simulate_resize(gpui::size(px(900.0), px(650.0)));

    // A restored window opens a folder inside the drive after quitting
    // disconnected it.
    // With default settings: drives connected from the manager need the
    // offer too, not only those that reconnect automatically.
    view.update(window, |view, cx| {
        assert!(!view.settings.behavior.remote_drives_enabled);
        view.settings.remote_profiles = vec![profile];
        view.navigate_to(mount.join("reports"), cx);
    });
    let poll_deadline = Instant::now() + POLL_TIMEOUT;
    while Instant::now() < poll_deadline {
        window.run_until_parked();
        if view.read_with(window, |view, _| {
            matches!(view.listing.state, ListingState::Failed(_))
        }) {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    window.run_until_parked();
    assert!(window.debug_bounds("listing-error").is_some());
    assert!(window.debug_bounds("retry-listing").is_none());
    assert!(window.debug_bounds("choose-another-folder").is_some());
    let generation = view.read_with(window, |view, _| {
        let remote = view.disconnected_remote_for(view.browser.path()).unwrap();
        assert_eq!(remote.id, id);
        assert_eq!(remote.name, "Projects");
        assert!(!remote.connecting);
        view.listing.generation
    });

    let connect = window
        .debug_bounds("connect-remote-listing")
        .expect("connect offer")
        .center();
    window.simulate_click(connect, gpui::Modifiers::default());
    let poll_deadline = Instant::now() + POLL_TIMEOUT;
    while Instant::now() < poll_deadline {
        window.run_until_parked();
        if view.read_with(window, |view, _| {
            view.remote
                .statuses
                .get(&id)
                .is_some_and(|status| status.state == RemoteDriveState::Connected)
        }) {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    window.run_until_parked();
    view.read_with(window, |view, _| {
        assert_eq!(backend.state.lock().unwrap().started, 1);
        assert_eq!(
            view.remote.statuses.get(&id).unwrap().state,
            RemoteDriveState::Connected
        );
        // Connecting loads the folder again.
        assert!(view.listing.generation > generation);
        assert!(view.disconnected_remote_for(&mount).is_none());
    });

    // Disconnecting does too: the folder's contents left with the drive.
    let generation = view.update(window, |view, cx| {
        let generation = view.listing.generation;
        view.disconnect_remote_profile(id.clone(), false, cx);
        generation
    });
    let poll_deadline = Instant::now() + POLL_TIMEOUT;
    while Instant::now() < poll_deadline {
        window.run_until_parked();
        if view.read_with(window, |view, _| {
            view.remote
                .statuses
                .get(&id)
                .is_some_and(|status| status.state == RemoteDriveState::Disconnected)
        }) {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    window.run_until_parked();
    view.read_with(window, |view, _| {
        assert!(view.listing.generation > generation);
        assert!(view.disconnected_remote_for(&mount).is_some());
    });
    remove_fixture(&root);
}

#[gpui::test]
fn connected_remote_drives_are_sidebar_locations_and_claim_their_folders(cx: &mut TestAppContext) {
    let root = fixture_dir();
    let resources = ResourcePaths::test(&root);
    let backend = Arc::new(FakeGpuiRemoteBackend::default());
    let services = NativeServices::with_remote_backend(
        resources,
        Arc::clone(&backend) as Arc<dyn RemoteDriveBackend>,
    );
    let id = Uuid::new_v4().to_string();
    let profile = remote_profile(&id);
    let mount = remote_mount_path(&profile).unwrap();
    let startup_disk = if cfg!(windows) { "C:\\" } else { "/" };
    let (view, window) =
        cx.add_window_view(|_, cx| DirectoryWindow::new(root.clone(), services, cx));
    window.simulate_resize(gpui::size(px(1_024.0), px(768.0)));
    view.update(window, |view, cx| {
        view.settings.behavior.remote_drives_enabled = true;
        view.settings.remote_profiles = vec![profile];
        view.system.locations = Some(SystemLocations {
            desktop: None,
            documents: None,
            downloads: None,
            music: None,
            pictures: None,
            videos: None,
            home: Some(root.display().to_string()),
            drives: vec![startup_disk.to_string()],
            volumes: vec![explorie_native_services::VolumeLocation {
                path: startup_disk.to_string(),
                name: "Macintosh HD".to_string(),
                ejectable: false,
            }],
        });
        view.connect_remote_profile(id.clone(), cx);
    });
    let poll_deadline = Instant::now() + POLL_TIMEOUT;
    while Instant::now() < poll_deadline {
        window.run_until_parked();
        if view.read_with(window, |view, _| {
            view.remote
                .statuses
                .get(&id)
                .is_some_and(|status| status.state == RemoteDriveState::Connected)
        }) {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }

    let locations = view.read_with(window, |view, _| view.sidebar_locations().unwrap());
    let remote_index = locations
        .iter()
        .position(|(_, path, _)| path == &mount)
        .expect("connected remote drive in Locations");
    assert_eq!(locations[remote_index].0, "Projects");
    assert_eq!(locations[remote_index].2, "cloud");
    assert_eq!(
        most_specific_location_index(&mount.join("reports"), &locations),
        Some(remote_index)
    );

    window.run_until_parked();
    let row = window
        .debug_bounds(format!("location-{remote_index}").leak())
        .expect("remote drive row")
        .center();
    window.simulate_click(row, gpui::Modifiers::default());
    view.read_with(window, |view, _| assert_eq!(view.browser.path(), mount));
    remove_fixture(&root);
}

#[gpui::test]
fn native_remote_editor_persists_profile_and_failed_connect_can_retry(cx: &mut TestAppContext) {
    let root = fixture_dir();
    let resources = ResourcePaths::test(&root);
    let backend = Arc::new(FakeGpuiRemoteBackend::default());
    backend.state.lock().unwrap().fail_start = true;
    let services = NativeServices::with_remote_backend(
        resources.clone(),
        Arc::clone(&backend) as Arc<dyn RemoteDriveBackend>,
    );
    let (view, cx) =
        cx.add_window_view(|_, cx| DirectoryWindow::restore(root.clone(), false, services, cx));

    let id = view.update(cx, |view, cx| {
        view.remote.environment = Some(RemoteDriveEnvironment {
            platform: std::env::consts::OS.to_string(),
            rclone_available: true,
            rclone_version: Some("fake-rclone 1.0".to_string()),
            winfsp_available: cfg!(windows).then_some(true),
            helper_status: cfg!(target_os = "macos").then(|| "enabled".to_string()),
            occupied_mount_targets: Vec::new(),
            error: None,
        });
        view.remote.available = vec!["cloud".to_string(), "backup".to_string()];
        view.open_remote_drive_manager(cx);
        view.open_remote_profile_editor(None, cx);
        let id = view.remote.editor.as_ref().unwrap().draft.id.clone();
        view.overlay.query = "Projects".to_string();
        view.commit_remote_editor_field(cx);
        assert_eq!(view.overlay.query, "cloud");
        view.commit_remote_editor_field(cx);
        view.overlay.query = "work".to_string();
        view.commit_remote_editor_field(cx);
        view.overlay.query = unused_remote_mount_target();
        view.commit_remote_editor_field(cx);
        assert_eq!(view.settings.remote_profiles.len(), 1);
        id
    });
    let poll_deadline = Instant::now() + POLL_TIMEOUT;
    while Instant::now() < poll_deadline {
        cx.run_until_parked();
        if view.read_with(cx, |view, _| {
            view.remote
                .statuses
                .get(&id)
                .is_some_and(|status| status.state == RemoteDriveState::Error)
        }) {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    view.update(cx, |view, cx| {
        let status = view.remote.statuses.get(&id).unwrap();
        assert_eq!(status.state, RemoteDriveState::Error);
        assert!(
            status.error.as_ref().unwrap().retryable,
            "unexpected remote error: {:?}",
            status.error
        );
        assert!(status.error.as_ref().unwrap().message.contains("offline"));
        backend.state.lock().unwrap().fail_start = false;
        view.connect_remote_profile(id.clone(), cx);
    });
    let poll_deadline = Instant::now() + POLL_TIMEOUT;
    while Instant::now() < poll_deadline {
        cx.run_until_parked();
        if view.read_with(cx, |view, _| {
            view.remote
                .statuses
                .get(&id)
                .is_some_and(|status| status.state == RemoteDriveState::Connected)
        }) {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    view.update(cx, |view, cx| {
        assert_eq!(
            view.remote.statuses.get(&id).unwrap().state,
            RemoteDriveState::Connected
        );
        view.apply_service_event(
            ServiceEvent::RemoteDriveExitBlocked(RemoteDriveExitBlocker {
                pending_uploads: 1,
                errored_files: 0,
                error: None,
            }),
            cx,
        );
        assert_eq!(view.overlay.surface, ControlSurface::RemoteDrives);
        assert!(view.remote.exit_blocker.is_some());
        view.settings_store.as_ref().unwrap().flush();
    });
    let saved = fs::read_to_string(resources.config_dir.join("settings-v1.json")).unwrap();
    assert!(saved.contains("remoteProfiles"));
    assert!(!saved.to_ascii_lowercase().contains("password"));
    view.update(cx, |view, cx| view.force_disconnect_all_remotes(cx));
    let poll_deadline = Instant::now() + POLL_TIMEOUT;
    while Instant::now() < poll_deadline {
        cx.run_until_parked();
        if backend.state.lock().unwrap().stopped == 1 {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    remove_fixture(&root);
}

fn remote_test_environment(helper_status: &str) -> RemoteDriveEnvironment {
    RemoteDriveEnvironment {
        platform: std::env::consts::OS.to_string(),
        rclone_available: true,
        rclone_version: Some("fake-rclone 1.0".to_string()),
        winfsp_available: cfg!(windows).then_some(true),
        helper_status: cfg!(target_os = "macos").then(|| helper_status.to_string()),
        occupied_mount_targets: Vec::new(),
        error: None,
    }
}

/// Found on a real machine: once a click elsewhere took the focus away from
/// the profile editor's field, clicking the field again did not focus it,
/// so typing went nowhere. The dialog let clicks through to the file list
/// underneath, which took the focus back on every click.
#[gpui::test]
fn the_remote_editor_field_takes_focus_back_when_clicked(cx: &mut TestAppContext) {
    let root = fixture_dir();
    let backend = Arc::new(FakeGpuiRemoteBackend::default());
    let services = NativeServices::with_remote_backend(
        ResourcePaths::test(&root),
        Arc::clone(&backend) as Arc<dyn RemoteDriveBackend>,
    );
    let (view, window) =
        cx.add_window_view(|_, cx| DirectoryWindow::restore(root.clone(), false, services, cx));
    window.simulate_resize(gpui::size(px(1024.0), px(768.0)));
    view.update(window, |view, cx| {
        view.install_shortcut_bindings(cx);
        view.remote.environment = Some(remote_test_environment("enabled"));
        view.remote.available = vec!["cloud".to_string()];
        view.open_remote_drive_manager(cx);
        view.remote.environment = Some(remote_test_environment("enabled"));
        view.open_remote_profile_editor(None, cx);
    });
    window.run_until_parked();
    let input_focus = view.read_with(window, |view, _| view.text_input.focus.clone().unwrap());
    let field_focused = |window: &mut gpui::VisualTestContext| {
        window.update(|window, _| input_focus.is_focused(window))
    };
    assert!(field_focused(window), "the new editor field starts focused");

    // Clicks on the dialog's backdrop, over the file list, stay in the dialog.
    window.simulate_click(
        gpui::point(px(500.0), px(740.0)),
        gpui::Modifiers::default(),
    );
    window.run_until_parked();
    assert!(
        field_focused(window),
        "the file list behind the dialog is not clickable"
    );

    // However the focus left, clicking the field brings it back, and the file
    // list underneath does not take it.
    let list_focus = view.read_with(window, |view, _| view.focus_handle.clone());
    window.update(|window, cx| window.focus(&list_focus, cx));
    window.run_until_parked();
    assert!(!field_focused(window));
    let field = window
        .debug_bounds("remote-profile-editor-field")
        .expect("the editor field renders");
    window.simulate_click(field.center(), gpui::Modifiers::default());
    window.run_until_parked();
    assert!(field_focused(window), "clicking the field focuses it again");
    for character in ["O", "f", "f", "i", "c", "e"] {
        window.update(|window, cx| {
            window.dispatch_keystroke(
                Keystroke::parse(character).unwrap().with_simulated_ime(),
                cx,
            );
        });
    }
    window.run_until_parked();
    view.read_with(window, |view, _| assert_eq!(view.overlay.query, "Office"));
    remove_fixture(&root);
}

/// Found on a real machine: clicking Next in the profile editor left the
/// keyboard focus on the button, so the next field's typing went to the file
/// list behind the dialog and changed its selection.
#[gpui::test]
fn the_remote_editor_field_keeps_focus_after_next_is_clicked(cx: &mut TestAppContext) {
    let root = fixture_dir();
    fs::write(root.join("alpha.txt"), "a").unwrap();
    fs::write(root.join("beta.txt"), "b").unwrap();
    let backend = Arc::new(FakeGpuiRemoteBackend::default());
    let services = NativeServices::with_remote_backend(
        ResourcePaths::test(&root),
        Arc::clone(&backend) as Arc<dyn RemoteDriveBackend>,
    );
    let (view, window) =
        cx.add_window_view(|_, cx| DirectoryWindow::restore(root.clone(), false, services, cx));
    window.simulate_resize(gpui::size(px(1024.0), px(768.0)));
    view.update(window, |view, cx| view.open_remote_drive_manager(cx));
    wait_for_view(&view, window, "the remote environment", |view| {
        view.remote.environment.is_some()
    });
    view.update(window, |view, cx| {
        view.install_shortcut_bindings(cx);
        view.remote.environment = Some(remote_test_environment("enabled"));
        view.remote.available = vec!["cloud".to_string()];
        view.open_remote_profile_editor(None, cx);
    });
    window.run_until_parked();
    let input_focus = view.read_with(window, |view, _| view.text_input.focus.clone().unwrap());
    let type_text = |window: &mut gpui::VisualTestContext, text: &str| {
        for character in text.chars() {
            window.update(|window, cx| {
                window.dispatch_keystroke(
                    Keystroke::parse(&character.to_string())
                        .unwrap()
                        .with_simulated_ime(),
                    cx,
                );
            });
        }
        window.run_until_parked();
    };
    type_text(window, "Office");

    for (step, typed) in [
        (RemoteEditorField::Remote, "x"),
        (RemoteEditorField::RemotePath, "docs"),
    ] {
        let next = window
            .debug_bounds("commit-remote-profile-field")
            .expect("the Next button renders");
        window.simulate_click(next.center(), gpui::Modifiers::default());
        window.run_until_parked();
        view.read_with(window, |view, _| {
            assert_eq!(view.remote.editor.as_ref().unwrap().field, step);
        });
        assert!(
            window.update(|window, _| input_focus.is_focused(window)),
            "{step:?} starts focused after Next is clicked"
        );
        if step == RemoteEditorField::Remote {
            // The remote step starts with the only configured remote.
            view.read_with(window, |view, _| assert_eq!(view.overlay.query, "cloud"));
            continue;
        }
        type_text(window, typed);
        view.read_with(window, |view, _| {
            assert_eq!(view.overlay.query, typed);
            assert!(
                view.effective_selection_count() == 0,
                "typing reached the file list behind the dialog"
            );
        });
    }
    remove_fixture(&root);
}

/// The archive dialog's buttons took the focus the same way: after clicking
/// Format or Next, typing went to the file list instead of the field.
#[gpui::test]
fn the_archive_dialog_field_keeps_focus_after_its_buttons_are_clicked(cx: &mut TestAppContext) {
    let root = fixture_dir();
    fs::write(root.join("alpha.txt"), "a").unwrap();
    fs::write(root.join("beta.txt"), "b").unwrap();
    let services = NativeServices::new(ResourcePaths::test(&root));
    let (view, window) =
        cx.add_window_view(|_, cx| DirectoryWindow::new(root.clone(), services, cx));
    window.simulate_resize(gpui::size(px(1024.0), px(768.0)));
    window.run_until_parked();
    view.update(window, |view, cx| {
        view.install_shortcut_bindings(cx);
        view.prompt_create_archive_from_paths(vec![root.join("alpha.txt")], cx);
    });
    window.run_until_parked();
    let input_focus = view.read_with(window, |view, _| view.text_input.focus.clone().unwrap());
    let field_focused = |window: &mut gpui::VisualTestContext| {
        window.update(|window, _| input_focus.is_focused(window))
    };
    let type_text = |window: &mut gpui::VisualTestContext, text: &str| {
        for character in text.chars() {
            window.update(|window, cx| {
                window.dispatch_keystroke(
                    Keystroke::parse(&character.to_string())
                        .unwrap()
                        .with_simulated_ime(),
                    cx,
                );
            });
        }
        window.run_until_parked();
    };
    let prompt_input = |view: &Entity<DirectoryWindow>, window: &mut gpui::VisualTestContext| {
        view.read_with(window, |view, _| {
            view.mutation.prompt.as_ref().unwrap().input.clone()
        })
    };
    assert!(field_focused(window), "the archive name starts focused");

    let format = window.debug_bounds("archive-format").unwrap();
    window.simulate_click(format.center(), gpui::Modifiers::default());
    window.run_until_parked();
    assert!(field_focused(window), "the name keeps focus after Format");
    let before = prompt_input(&view, window);
    type_text(window, "z");
    assert_eq!(prompt_input(&view, window), format!("{before}z"));

    let next = window.debug_bounds("mutation-prompt-submit").unwrap();
    window.simulate_click(next.center(), gpui::Modifiers::default());
    window.run_until_parked();
    view.read_with(window, |view, _| {
        assert!(matches!(
            view.mutation.prompt.as_ref().unwrap().kind,
            MutationPromptKind::ArchivePassword { .. }
        ));
    });
    assert!(
        field_focused(window),
        "the password starts focused after Next"
    );
    type_text(window, "pw");
    assert_eq!(prompt_input(&view, window), "pw");
    view.read_with(window, |view, _| {
        assert_eq!(
            view.effective_selection_count(),
            0,
            "typing reached the file list behind the dialog"
        );
    });
    remove_fixture(&root);
}

/// Found on a real machine: pressing Escape in a profile editor opened with
/// Edit, with nothing changed, asked to discard unsaved changes.
#[gpui::test]
fn escape_asks_to_discard_a_remote_profile_only_after_a_change(cx: &mut TestAppContext) {
    let root = fixture_dir();
    let backend = Arc::new(FakeGpuiRemoteBackend::default());
    let services = NativeServices::with_remote_backend(
        ResourcePaths::test(&root),
        Arc::clone(&backend) as Arc<dyn RemoteDriveBackend>,
    );
    let (view, window) =
        cx.add_window_view(|_, cx| DirectoryWindow::restore(root.clone(), false, services, cx));
    window.simulate_resize(gpui::size(px(1024.0), px(768.0)));
    let profile = remote_profile("office");
    view.update(window, |view, cx| {
        view.install_shortcut_bindings(cx);
        view.remote.environment = Some(remote_test_environment("enabled"));
        view.remote.available = vec!["cloud".to_string()];
        view.settings.remote_profiles = vec![profile.clone()];
        view.open_remote_drive_manager(cx);
        view.remote.environment = Some(remote_test_environment("enabled"));
    });
    window.run_until_parked();
    let press = |window: &mut gpui::VisualTestContext, key: &str| {
        window.update(|window, cx| {
            window.dispatch_keystroke(Keystroke::parse(key).unwrap().with_simulated_ime(), cx);
        });
        window.run_until_parked();
    };
    let open_editor = |view: &Entity<DirectoryWindow>,
                       window: &mut gpui::VisualTestContext,
                       profile: Option<RemoteDriveProfile>| {
        view.update(window, |view, cx| {
            view.open_remote_profile_editor(profile, cx)
        });
        window.run_until_parked();
    };
    let assert_closed_without_asking =
        |view: &Entity<DirectoryWindow>, window: &mut gpui::VisualTestContext, case: &str| {
            view.read_with(window, |view, _| {
                assert!(view.settings_ui.confirmation.is_none(), "{case}: asked");
                assert!(view.remote.editor.is_none(), "{case}: editor still open");
                assert_eq!(
                    view.overlay.surface,
                    ControlSurface::RemoteDrives,
                    "{case}: Escape closes the editor, not the manager"
                );
            });
        };

    open_editor(&view, window, Some(profile.clone()));
    press(window, "escape");
    assert_closed_without_asking(&view, window, "unchanged edit");

    // Stepping to the next field without changing anything is no change.
    open_editor(&view, window, Some(profile.clone()));
    view.update(window, |view, cx| view.commit_remote_editor_field(cx));
    window.run_until_parked();
    press(window, "escape");
    assert_closed_without_asking(&view, window, "unchanged after Next");

    open_editor(&view, window, None);
    press(window, "escape");
    assert_closed_without_asking(&view, window, "untouched new profile");

    // A typed change asks first; discarding closes just the editor.
    open_editor(&view, window, Some(profile.clone()));
    press(window, "s");
    press(window, "escape");
    window.update(|window, cx| {
        view.update(cx, |view, cx| {
            assert!(matches!(
                view.settings_ui.confirmation,
                Some(SettingsConfirmation::DiscardDraft(_))
            ));
            assert!(view.remote.editor.is_some());
            view.confirm_settings_confirmation(window, cx);
        });
    });
    window.run_until_parked();
    assert_closed_without_asking(&view, window, "discarded change");
    view.read_with(window, |view, _| {
        assert_eq!(view.settings.remote_profiles, vec![profile.clone()]);
    });

    // So does a committed change, once the field shows its saved value again.
    open_editor(&view, window, Some(profile.clone()));
    view.update(window, |view, cx| {
        view.overlay.query = "Renamed".to_string();
        view.commit_remote_editor_field(cx);
    });
    window.run_until_parked();
    press(window, "escape");
    view.read_with(window, |view, _| {
        assert!(view.settings_ui.confirmation.is_some(), "committed change");
    });
    remove_fixture(&root);
}

#[gpui::test]
fn the_remote_manager_shows_how_to_ready_the_helper_and_hints_each_field(cx: &mut TestAppContext) {
    let root = fixture_dir();
    let backend = Arc::new(FakeGpuiRemoteBackend::default());
    let services = NativeServices::with_remote_backend(
        ResourcePaths::test(&root),
        Arc::clone(&backend) as Arc<dyn RemoteDriveBackend>,
    );
    let (view, window) =
        cx.add_window_view(|_, cx| DirectoryWindow::restore(root.clone(), false, services, cx));
    window.simulate_resize(gpui::size(px(1024.0), px(768.0)));
    view.update(window, |view, cx| view.open_remote_drive_manager(cx));
    // Opening the manager detects the environment in the background; let it
    // finish so its result does not replace the ones set below.
    wait_for_view(&view, window, "the remote environment", |view| {
        view.remote.environment.is_some()
    });
    view.update(window, |view, cx| {
        view.remote.available = vec!["cloud".to_string()];
        cx.notify();
    });
    window.run_until_parked();

    // The helper row shows whenever the macOS helper is not ready, with no
    // error needed to reveal it.
    for (helper, shown) in [
        ("not-registered", cfg!(target_os = "macos")),
        ("approval-required", cfg!(target_os = "macos")),
        ("enabled", false),
    ] {
        view.update(window, |view, cx| {
            view.remote.environment = Some(remote_test_environment(helper));
            view.remote.setup_error = None;
            cx.notify();
        });
        window.run_until_parked();
        assert_eq!(
            window.debug_bounds("remote-helper-setup").is_some(),
            shown,
            "helper {helper}"
        );
        assert_eq!(
            window.debug_bounds("install-remote-helper").is_some(),
            shown,
            "helper {helper}"
        );
        if shown {
            // The long explanation wraps; its buttons stay inside the dialog.
            let manager = window.debug_bounds("remote-drive-manager").unwrap();
            let install = window.debug_bounds("install-remote-helper").unwrap();
            assert!(
                install.right() <= manager.right(),
                "helper {helper}: {install:?} outside {manager:?}"
            );
        }
    }

    // Each step of the profile editor hints at what it wants.
    view.update(window, |view, cx| view.open_remote_profile_editor(None, cx));
    window.run_until_parked();
    let placeholder = |view: &Entity<DirectoryWindow>, window: &mut gpui::VisualTestContext| {
        view.read_with(window, |view, cx| {
            view.text_input
                .entity
                .as_ref()
                .unwrap()
                .read(cx)
                .placeholder()
                .to_string()
        })
    };
    let mut seen = Vec::new();
    for value in ["Office", "cloud", "", ""] {
        seen.push(placeholder(&view, window));
        view.update(window, |view, cx| {
            if view.remote.editor.as_ref().unwrap().field.next().is_some() {
                view.overlay.query = value.to_string();
                view.commit_remote_editor_field(cx);
            }
        });
        window.run_until_parked();
    }
    assert_eq!(seen[0], "My NAS");
    assert_eq!(seen[1], "Remote name from rclone config");
    assert_eq!(seen[2], "Optional folder inside the remote");
    assert!(
        !seen.iter().any(|hint| hint == "Type to filter…"),
        "{seen:?}"
    );
    remove_fixture(&root);
}

#[gpui::test]
fn remote_manager_keybinding_opens_the_native_surface(cx: &mut TestAppContext) {
    let window = cx.update(|cx| {
        cx.bind_keys([KeyBinding::new(
            "ctrl-shift-r",
            ToggleRemoteDriveManager,
            Some("browser"),
        )]);
        cx.open_window(Default::default(), |window, cx| {
            let view = cx.new(|cx| {
                DirectoryWindow::new(PathBuf::from("sample"), NativeServices::default(), cx)
            });
            window.focus(&view.focus_handle(cx), cx);
            view
        })
        .unwrap()
    });
    cx.dispatch_keystroke(*window, Keystroke::parse("ctrl-shift-r").unwrap());
    window
        .update(cx, |view, _, _| {
            assert_eq!(view.overlay.surface, ControlSurface::RemoteDrives)
        })
        .unwrap();
}
