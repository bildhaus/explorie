use super::*;

#[gpui::test]
fn smart_folder_editor_creates_validates_edits_and_persists_full_criteria(cx: &mut TestAppContext) {
    let config = fixture_dir();
    let directory = config.join("source");
    fs::create_dir(&directory).unwrap();
    fs::write(directory.join("report.txt"), "needle").unwrap();
    let resources = ResourcePaths::test(&config);
    let services = NativeServices::new(resources.clone());
    let (view, window) = cx.add_window_view(|window, cx| {
        let view = DirectoryWindow::restore(directory.clone(), false, services, cx);
        window.focus(&view.focus_handle(cx), cx);
        view
    });
    view.update(window, |view, cx| {
        view.browser.set_search_query("report".to_string());
        view.browser.set_filter(EntryFilter::All);
        view.search.scope = SearchScope::Subfolders;
        view.open_smart_folder_editor(None, cx);
    });
    window.simulate_resize(gpui::size(px(800.0), px(600.0)));
    window.run_until_parked();

    assert!(
        window.debug_bounds("control-surface-backdrop").is_some(),
        "smart-folder state did not produce the shared backdrop"
    );
    assert!(window.debug_bounds("smart-folder-editor").is_some());
    assert!(window.debug_bounds("smart-folder-field-name").is_some());
    assert!(
        window
            .debug_bounds("smart-folder-field-modified-before")
            .is_some()
    );
    assert!(window.debug_bounds("smart-folder-field-tag").is_some());
    view.update(window, |view, _| {
        let editor = view.smart_folder_editor.as_ref().unwrap();
        assert_eq!(editor.name, "Search: report");
        assert_eq!(editor.name_pattern, "report");
        assert_eq!(editor.search_paths, directory.to_string_lossy());
    });

    view.update(window, |view, cx| {
        view.select_smart_folder_field(SmartFolderField::Name, cx);
        view.update_smart_folder_query("Reports".to_string(), cx);
    });
    window.simulate_keystrokes("tab");
    view.update(window, |view, _| {
        assert_eq!(
            view.smart_folder_editor.as_ref().unwrap().field,
            SmartFolderField::SearchPaths
        );
    });
    view.update(window, |view, cx| {
        view.select_smart_folder_field(SmartFolderField::NamePattern, cx);
        view.update_smart_folder_query("report.*".to_string(), cx);
        view.select_smart_folder_field(SmartFolderField::Extensions, cx);
        view.update_smart_folder_query("txt, md".to_string(), cx);
    });
    window.run_until_parked();
    for selector in [
        "smart-folder-type",
        "smart-folder-regex",
        "smart-folder-recursive",
        "smart-folder-combine",
    ] {
        assert!(
            window.debug_bounds(selector).is_some(),
            "{selector} is not initially reachable at the minimum window size"
        );
    }
    view.update(window, |view, cx| {
        view.cycle_smart_folder_type(cx);
        view.toggle_smart_folder_regex(cx);
        view.toggle_smart_folder_recursive(cx);
        view.toggle_smart_folder_combine_mode(cx);
    });
    view.update(window, |view, _| {
        let editor = view.smart_folder_editor.as_ref().unwrap();
        assert_eq!(editor.type_filter, SearchType::Files);
        assert!(editor.name_regex);
        assert!(!editor.recursive);
        assert_eq!(editor.combine_mode, CombineMode::Or);
        editor.validate().expect("complete editor draft is valid");
    });

    let save = window.debug_bounds("save-smart-folder").unwrap().center();
    window.simulate_click(save, gpui::Modifiers::default());
    view.update(window, |view, _| {
        assert_eq!(view.overlay.surface, ControlSurface::Closed);
        assert_eq!(view.browser.smart_folders().len(), 1);
        let folder = &view.browser.smart_folders()[0];
        assert_eq!(folder.name(), "Reports");
        assert_eq!(folder.criteria().name_pattern.as_deref(), Some("report.*"));
        assert_eq!(folder.criteria().extensions, ["txt", "md"]);
        assert_eq!(folder.criteria().type_filter, SearchType::Files);
        assert_eq!(folder.criteria().combine_mode, CombineMode::Or);
        assert!(!folder.criteria().recursive);
    });

    let id = view.update(window, |view, _| view.browser.smart_folders()[0].id());
    view.update(window, |view, cx| {
        view.open_smart_folder_editor(Some(id), cx);
        view.select_smart_folder_field(SmartFolderField::NamePattern, cx);
        view.update_smart_folder_query("[".to_string(), cx);
    });
    window.run_until_parked();
    let save = window.debug_bounds("save-smart-folder").unwrap().center();
    window.simulate_click(save, gpui::Modifiers::default());
    view.update(window, |view, _| {
        assert_eq!(view.overlay.surface, ControlSurface::SmartFolders);
        assert!(view.smart_folder_editor.is_some());
        assert!(
            view.toasts
                .current
                .as_ref()
                .is_some_and(|toast| toast.message.starts_with("Name pattern is not valid regex"))
        );
    });

    view.update(window, |view, cx| {
        view.select_smart_folder_field(SmartFolderField::NamePattern, cx);
        view.update_smart_folder_query("report.*".to_string(), cx);
        view.select_smart_folder_field(SmartFolderField::ContentSearch, cx);
        view.update_smart_folder_query("needle".to_string(), cx);
        view.select_smart_folder_field(SmartFolderField::Tag, cx);
        view.update_smart_folder_query("Work".to_string(), cx);
    });
    window.run_until_parked();
    let save = window.debug_bounds("save-smart-folder").unwrap().center();
    window.simulate_click(save, gpui::Modifiers::default());
    view.update(window, |view, _| {
        assert_eq!(view.overlay.surface, ControlSurface::Closed);
        assert_eq!(
            view.browser.smart_folders()[0]
                .criteria()
                .content_search
                .as_deref(),
            Some("needle")
        );
        view.session_store.as_ref().unwrap().flush();
    });

    let restart_services = NativeServices::new(resources);
    let (restarted, restarted_cx) = cx.add_window_view(|_, cx| {
        DirectoryWindow::restore(directory.clone(), false, restart_services, cx)
    });
    restarted.update(restarted_cx, |view, _| {
        assert_eq!(view.browser.smart_folders().len(), 1);
        let folder = &view.browser.smart_folders()[0];
        assert_eq!(folder.name(), "Reports");
        assert_eq!(folder.criteria().content_search.as_deref(), Some("needle"));
        assert_eq!(folder.criteria().tag.as_deref(), Some("Work"));
        assert_eq!(folder.criteria().extensions, ["txt", "md"]);
    });

    remove_fixture(&config);
}

#[gpui::test]
fn smart_folder_results_apply_only_to_the_active_generation(cx: &mut TestAppContext) {
    let (view, cx) = cx.add_window_view(|_, cx| {
        DirectoryWindow::new(PathBuf::from("sample"), NativeServices::default(), cx)
    });
    view.update(cx, |view, cx| {
        let id = view.browser.save_smart_folder(
            "Text".into(),
            SearchCriteria {
                name_pattern: Some("text".into()),
                search_paths: vec![PathBuf::from("sample")],
                recursive: true,
                ..SearchCriteria::default()
            },
        );
        assert!(view.browser.activate_smart_folder(id));
        view.search.generation = 4;
        view.apply_search_event(
            SearchEvent::Completed {
                generation: 3,
                result: SearchResult {
                    entries: vec![fixture_entry("stale.txt")],
                    indexed_entries: 1,
                    content_reads: 0,
                    reused_index: true,
                    truncated: false,
                    source: explorie_native_services::SearchSource::Crawler,
                },
            },
            cx,
        );
        assert!(view.browser.visible_entries().is_empty());

        view.apply_search_event(
            SearchEvent::Completed {
                generation: 4,
                result: SearchResult {
                    entries: vec![fixture_entry("text.txt")],
                    indexed_entries: 1,
                    content_reads: 0,
                    reused_index: true,
                    truncated: false,
                    source: explorie_native_services::SearchSource::Crawler,
                },
            },
            cx,
        );
        assert_eq!(view.browser.visible_entries().len(), 1);
        assert!(view.browser.visible_entries()[0].path.ends_with("text.txt"));
        assert!(matches!(view.listing.state, ListingState::Ready));
    });
}

#[test]
fn smart_folder_status_names_spotlight_and_partial_results() {
    let result = |source, reused_index, truncated| SearchResult {
        entries: vec![fixture_entry("a.txt"), fixture_entry("b.txt")],
        indexed_entries: 40,
        content_reads: 0,
        reused_index,
        truncated,
        source,
    };
    assert_eq!(
        crate::window::search::search_result_status(
            &result(SearchSource::Spotlight, true, false),
            None
        ),
        "2 smart-folder results • Spotlight"
    );
    assert_eq!(
        crate::window::search::search_result_status(
            &result(SearchSource::Spotlight, true, true),
            None
        ),
        "2 smart-folder results (partial results) • Spotlight"
    );
    assert_eq!(
        crate::window::search::search_result_status(
            &result(SearchSource::Crawler, true, false),
            None
        ),
        "2 smart-folder results • cached index"
    );
    assert_eq!(
        crate::window::search::search_result_status(
            &result(SearchSource::Crawler, false, true),
            None
        ),
        "2 smart-folder results (partial results) • 40 paths indexed"
    );
    assert_eq!(
        crate::window::search::search_result_status(
            &result(SearchSource::Mixed, false, false),
            None
        ),
        "2 smart-folder results • Spotlight + 40 paths indexed"
    );
}

#[gpui::test]
fn spotlight_searches_report_spotlight_in_the_status_line(cx: &mut TestAppContext) {
    let (view, cx) = cx.add_window_view(|_, cx| {
        DirectoryWindow::new(PathBuf::from("sample"), NativeServices::default(), cx)
    });
    view.update(cx, |view, cx| {
        let id = view.browser.save_smart_folder(
            "Text".into(),
            SearchCriteria {
                name_pattern: Some("text".into()),
                search_paths: vec![PathBuf::from("sample")],
                recursive: true,
                ..SearchCriteria::default()
            },
        );
        assert!(view.browser.activate_smart_folder(id));
        view.search.generation = 7;
        view.search.request_id = Some("spotlight-request".to_string());
        view.apply_search_progress(
            SearchProgressEvent {
                request_id: "spotlight-request".to_string(),
                phase: "spotlight".to_string(),
                indexed_entries: 512,
                matched_entries: 3,
                current_path: PathBuf::from("sample/text.txt"),
                entries: Vec::new(),
            },
            cx,
        );
        assert_eq!(
            view.status_message.as_deref(),
            Some("Searching Spotlight • 3 result(s) • Esc to stop")
        );
        view.apply_search_event(
            SearchEvent::Completed {
                generation: 7,
                result: SearchResult {
                    entries: vec![fixture_entry("text.txt")],
                    indexed_entries: 1,
                    content_reads: 0,
                    reused_index: true,
                    truncated: true,
                    source: SearchSource::Spotlight,
                },
            },
            cx,
        );
        let status = view.status_message.clone().unwrap();
        assert_eq!(
            status,
            "1 smart-folder result (partial results) • Spotlight"
        );
        assert!(!status.contains("cached index"));
    });
}
