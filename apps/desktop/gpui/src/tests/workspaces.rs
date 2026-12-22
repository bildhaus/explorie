use super::*;

#[test]
fn workspace_window_restore_preserves_valid_multi_monitor_geometry_and_recovers_offscreen() {
    let displays = [
        gpui::Bounds::new(
            gpui::point(px(-1920.0), px(0.0)),
            gpui::size(px(1920.0), px(1080.0)),
        ),
        gpui::Bounds::new(
            gpui::point(px(0.0), px(0.0)),
            gpui::size(px(1920.0), px(1080.0)),
        ),
    ];
    let current = gpui::Bounds::new(
        gpui::point(px(200.0), px(100.0)),
        gpui::size(px(1024.0), px(768.0)),
    );
    let secondary = constrain_workspace_bounds(
        WorkspaceWindowState {
            width: Some(1_000.0),
            height: Some(700.0),
            x: Some(-1_700.0),
            y: Some(100.0),
        },
        current,
        &displays,
    );
    assert_eq!(f32::from(secondary.origin.x), -1_700.0);
    assert_eq!(f32::from(secondary.origin.y), 100.0);
    assert_eq!(f32::from(secondary.size.width), 1_000.0);
    assert_eq!(f32::from(secondary.size.height), 700.0);

    let recovered = constrain_workspace_bounds(
        WorkspaceWindowState {
            width: Some(1_200.0),
            height: Some(700.0),
            x: Some(9_000.0),
            y: Some(9_000.0),
        },
        current,
        &displays,
    );
    assert_eq!(f32::from(recovered.origin.x), 720.0);
    assert_eq!(f32::from(recovered.origin.y), 380.0);
    assert_eq!(f32::from(recovered.size.width), 1_200.0);
    assert_eq!(f32::from(recovered.size.height), 700.0);
}

#[gpui::test]
fn native_workspace_manager_persists_save_rename_delete_and_renders(cx: &mut TestAppContext) {
    let root = fixture_dir();
    let first = root.join("first");
    let second = root.join("second");
    fs::create_dir(&first).unwrap();
    fs::create_dir(&second).unwrap();
    let resources = explorie_native_services::ResourcePaths::test(&root);
    let services = NativeServices::new(resources.clone());
    let (view, cx) =
        cx.add_window_view(|_, cx| DirectoryWindow::restore(first.clone(), false, services, cx));

    let workspace_id = view.update(cx, |view, cx| {
        view.browser.new_tab();
        assert!(view.browser.navigate(second.clone()));
        view.settings.view.view_mode = ViewMode::Grid;
        view.apply_global_browser_preferences();
        view.open_workspace_manager(cx);
        view.overlay.query = "Editing".to_string();
        view.save_workspace(cx);
        let id = view.workspaces.workspaces()[0].id.clone();
        view.begin_workspace_rename(id.clone(), cx);
        view.overlay.query = "Editing renamed".to_string();
        view.commit_workspace_rename(cx);
        view.workspace_store.as_ref().unwrap().flush();
        id
    });
    cx.draw(
        gpui::point(px(0.0), px(0.0)),
        gpui::size(px(800.0), px(600.0)),
        |_, _| view.clone().into_element(),
    );

    let restart_services = NativeServices::new(resources.clone());
    let (restarted, restarted_cx) = cx.add_window_view(|_, cx| {
        DirectoryWindow::restore(first.clone(), false, restart_services, cx)
    });
    restarted.update(restarted_cx, |view, cx| {
        assert_eq!(view.workspaces.workspaces().len(), 1);
        assert_eq!(
            view.workspaces.get(&workspace_id).unwrap().name,
            "Editing renamed"
        );
        view.confirm_workspace_delete(workspace_id.clone(), cx);
        assert!(view.workspaces.workspaces().is_empty());
        view.workspace_store.as_ref().unwrap().flush();
    });
    assert!(resources.config_dir.join("workspaces-v1.json").is_file());
    remove_fixture(&root);
}

#[gpui::test]
fn workspace_load_skips_missing_tabs_and_all_missing_snapshot_is_non_destructive(
    cx: &mut TestAppContext,
) {
    let root = fixture_dir();
    let current = root.join("current");
    let available = root.join("available");
    fs::create_dir(&current).unwrap();
    fs::create_dir(&available).unwrap();
    let services = NativeServices::new(explorie_native_services::ResourcePaths::test(&root));
    let (view, cx) =
        cx.add_window_view(|_, cx| DirectoryWindow::restore(current.clone(), false, services, cx));

    view.update(cx, |view, cx| {
        let partial = WorkspaceSnapshot {
            tabs: vec![
                WorkspaceTab {
                    id: "available".to_string(),
                    path: available.clone(),
                },
                WorkspaceTab {
                    id: "missing".to_string(),
                    path: root.join("missing"),
                },
            ],
            active_tab_id: "available".to_string(),
            view_mode: ViewMode::Column,
            sort_key: SortKey::Modified,
            sort_direction: SortDirection::Descending,
            show_hidden: true,
            filter_mode: EntryFilter::Folders,
            show_preview_panel: true,
            grid_min_width: 200,
            window: WorkspaceWindowState {
                width: Some(1_100.0),
                height: Some(720.0),
                x: Some(140.0),
                y: Some(90.0),
            },
            sidebar_width: 260.0,
            preview_panel_width: 440.0,
            sidebar_collapsed: true,
        };
        let partial_id = view.workspaces.save_current("Partial", partial).unwrap();
        view.load_workspace(partial_id, cx);
    });
    // Folder availability is checked off the UI thread.
    cx.run_until_parked();
    let path_before = view.update(cx, |view, cx| {
        assert!(view.workspace_ui.load_task.is_none());
        assert_eq!(view.browser.tabs().len(), 1);
        assert_eq!(view.browser.path(), available);
        assert_eq!(view.browser.view_mode(), ViewMode::Column);
        assert!(view.browser.show_hidden());
        assert_eq!(view.browser.filter(), EntryFilter::Folders);
        assert!(view.layout.sidebar_collapsed);
        assert_eq!(view.layout.sidebar_width, 260.0);
        assert_eq!(view.settings.view.sidebar_width, 260.0);
        assert_eq!(view.layout.preview_panel_width, 440.0);
        assert_eq!(view.settings.view.preview_panel_width, 440.0);
        // The next frame applied the saved window geometry.
        assert!(view.layout.pending_workspace_bounds.is_none());
        assert_eq!(view.layout.last_window_bounds.width, Some(1_100.0));
        assert_eq!(view.layout.last_window_bounds.height, Some(720.0));
        assert!(
            view.status_message
                .as_deref()
                .is_some_and(|message| message.contains("skipped 1"))
        );

        let path_before = view.browser.path().to_path_buf();
        let missing = WorkspaceSnapshot {
            tabs: vec![WorkspaceTab {
                id: "gone".to_string(),
                path: root.join("gone"),
            }],
            active_tab_id: "gone".to_string(),
            ..view.workspace_snapshot()
        };
        let missing_id = view.workspaces.save_current("Gone", missing).unwrap();
        view.load_workspace(missing_id, cx);
        path_before
    });
    cx.run_until_parked();
    view.update(cx, |view, _| {
        assert_eq!(view.browser.path(), path_before);
        assert!(
            view.toasts
                .current
                .as_ref()
                .is_some_and(|toast| toast.kind == ToastKind::Warning)
        );
        view.session_store.as_ref().unwrap().flush();
        view.settings_store.as_ref().unwrap().flush();
        view.workspace_store.as_ref().unwrap().flush();
    });
    remove_fixture(&root);
}

#[gpui::test]
fn legacy_workspace_map_imports_once_through_native_settings_bridge(cx: &mut TestAppContext) {
    let root = fixture_dir();
    let folder = root.join("legacy-folder");
    fs::create_dir(&folder).unwrap();
    let resources = explorie_native_services::ResourcePaths::test(&root);
    fs::create_dir_all(&resources.config_dir).unwrap();
    let legacy_workspace = serde_json::json!({
        "legacy-one": {
            "id": "legacy-one",
            "name": "Legacy layout",
            "createdAt": 10,
            "updatedAt": 20,
            "tabs": [{"id": "old-tab", "path": folder}],
            "activeTabId": "old-tab",
            "viewMode": "grid",
            "sortKey": "size",
            "sortDir": "desc",
            "showHidden": true,
            "filterMode": "files",
            "showPreviewPanel": true,
            "gridMinWidth": 190
        }
    });
    let legacy = std::collections::BTreeMap::from([
        (
            "explorie:workspaces".to_string(),
            legacy_workspace.to_string(),
        ),
        (
            "explorie:lastWorkspaceId".to_string(),
            "legacy-one".to_string(),
        ),
    ]);
    fs::write(
        resources.config_dir.join("legacy-local-storage.json"),
        serde_json::to_vec_pretty(&legacy).unwrap(),
    )
    .unwrap();
    let services = NativeServices::new(resources.clone());
    let (view, cx) =
        cx.add_window_view(|_, cx| DirectoryWindow::restore(root.clone(), false, services, cx));
    view.update(cx, |view, cx| {
        assert_eq!(view.workspaces.workspaces().len(), 1);
        assert_eq!(view.workspaces.last_workspace_id(), Some("legacy-one"));
        assert!(
            view.status_message
                .as_deref()
                .is_some_and(|message| message.contains("legacy workspace"))
        );
        view.load_workspace("legacy-one".to_string(), cx);
    });
    cx.run_until_parked();
    view.update(cx, |view, _| {
        assert_eq!(view.browser.path(), folder);
        assert_eq!(view.browser.view_mode(), ViewMode::Grid);
        assert_eq!(view.browser.sort_key(), SortKey::Size);
        assert!(view.settings.view.show_preview_panel);
        view.workspace_store.as_ref().unwrap().flush();
        // Session and settings writes run on worker threads; finish them
        // before deleting the profile directory underneath them.
        if let Some(store) = view.session_store.as_ref() {
            store.flush();
        }
        if let Some(store) = view.settings_store.as_ref() {
            store.flush();
        }
    });
    assert!(resources.config_dir.join("workspaces-v1.json").is_file());
    remove_fixture(&root);
}
