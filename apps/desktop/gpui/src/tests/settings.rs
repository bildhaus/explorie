use super::*;

#[gpui::test]
fn native_settings_import_applies_and_persists_browser_preferences(cx: &mut TestAppContext) {
    let directory = fixture_dir();
    let resources = explorie_native_services::ResourcePaths::test(&directory);
    fs::create_dir_all(&resources.config_dir).unwrap();
    let legacy = std::collections::BTreeMap::from([
        ("explorie:viewMode".to_string(), "grid".to_string()),
        ("explorie:showHidden".to_string(), "true".to_string()),
        ("explorie:filterMode".to_string(), "files".to_string()),
        ("explorie:showFolderSizes".to_string(), "true".to_string()),
        ("explorie:sortKey".to_string(), "size".to_string()),
        ("explorie:sortDir".to_string(), "desc".to_string()),
        ("explorie:listRowHeight".to_string(), "52".to_string()),
        (
            "explorie:confirmBeforeDelete".to_string(),
            "false".to_string(),
        ),
    ]);
    fs::write(
        resources.config_dir.join("legacy-local-storage.json"),
        serde_json::to_vec_pretty(&legacy).unwrap(),
    )
    .unwrap();
    let services = NativeServices::new(resources.clone());
    let (view, _window) = cx
        .add_window_view(|_, cx| DirectoryWindow::restore(directory.clone(), false, services, cx));

    view.update(cx, |view, cx| {
        assert_eq!(view.browser.view_mode(), ViewMode::Grid);
        assert!(view.browser.show_hidden());
        assert_eq!(view.browser.filter(), EntryFilter::Files);
        assert_eq!(view.browser.sort_key(), SortKey::Size);
        assert_eq!(view.browser.sort_direction(), SortDirection::Descending);
        assert!(view.calculate_folder_sizes);
        assert_eq!(view.settings.appearance.list_row_height, 52);
        assert!(!view.settings.behavior.confirm_before_delete);
        assert!(
            view.status_message
                .as_deref()
                .is_some_and(|message| message.contains("Imported 8"))
        );
        view.toggle_hidden(cx);
        view.cycle_filter(cx);
        view.set_view_mode(ViewMode::List, cx);
        view.settings_store.as_ref().unwrap().flush();
    });

    let settings_path = resources.config_dir.join("settings-v1.json");
    let mut persisted = None;
    let poll_deadline = Instant::now() + POLL_TIMEOUT;
    while Instant::now() < poll_deadline {
        cx.run_until_parked();
        persisted = fs::read(&settings_path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<AppSettings>(&bytes).ok())
            .filter(|settings| settings.view.view_mode == ViewMode::List);
        if persisted.is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    let persisted = persisted.expect("settings writer did not persist the updated preferences");
    assert!(!persisted.view.show_hidden);
    assert_eq!(persisted.view.filter_mode, EntryFilter::All);
    assert_eq!(persisted.view.view_mode, ViewMode::List);
    assert_eq!(persisted.legacy_values, legacy);
    remove_fixture(&directory);
}

#[gpui::test]
fn native_settings_controls_persist_across_restart_and_render_light_high_contrast(
    cx: &mut TestAppContext,
) {
    let directory = fixture_dir();
    let resources = explorie_native_services::ResourcePaths::test(&directory);
    let services = NativeServices::new(resources.clone());
    let (view, cx) = cx
        .add_window_view(|_, cx| DirectoryWindow::restore(directory.clone(), false, services, cx));

    view.update(cx, |view, cx| {
        view.toggle_settings_panel(cx);
        view.cycle_theme(cx);
        view.cycle_accent(cx);
        view.cycle_density(cx);
        view.cycle_ui_scale(cx);
        view.cycle_list_row_height(cx);
        view.cycle_grid_width(cx);
        view.cycle_font(cx);
        view.cycle_border_radius(cx);
        view.cycle_icon_size(cx);
        view.cycle_undo_timeout(cx);
        view.toggle_system_files(cx);
        view.toggle_status_bar(cx);
        view.toggle_preview_panel(cx);
        view.toggle_confirm_delete(cx);
        view.toggle_script_preview(cx);
        view.toggle_error_reporting(cx);
        view.toggle_remote_drives(cx);
        view.toggle_reduce_motion(cx);
        view.toggle_high_contrast(cx);
        view.settings_store.as_ref().unwrap().flush();
    });

    cx.draw(
        gpui::point(px(0.0), px(0.0)),
        gpui::size(px(800.0), px(600.0)),
        |_, _| view.clone().into_element(),
    );
    let saved: AppSettings =
        serde_json::from_slice(&fs::read(resources.config_dir.join("settings-v1.json")).unwrap())
            .unwrap();
    assert_eq!(saved.appearance.theme, ThemeMode::Light);
    assert_eq!(saved.appearance.accent, AccentColor::Green);
    assert_eq!(saved.appearance.density, Density::Compact);
    assert!(saved.appearance.high_contrast);
    assert!(saved.view.show_system_files);
    assert!(saved.view.show_preview_panel);
    assert!(!saved.view.show_status_bar);
    assert_eq!(saved.behavior.undo_timeout_minutes, 15);

    let restart_services = NativeServices::new(resources.clone());
    let (restarted, restarted_cx) = cx.add_window_view(|_, cx| {
        DirectoryWindow::restore(directory.clone(), false, restart_services, cx)
    });
    restarted.update(restarted_cx, |view, _| {
        assert_eq!(view.settings, saved);
        assert!(view.browser.show_system_files());
        assert!(!view.settings_ui.panel_open);
        assert_eq!(view.settings.appearance.theme, ThemeMode::Light);
        assert!(view.settings.appearance.high_contrast);
        assert!(!view.settings.behavior.confirm_before_delete);
        assert!(view.settings.behavior.preview_executable_scripts);
        assert!(view.settings.behavior.enable_error_reporting);
        assert!(view.settings.behavior.remote_drives_enabled);
    });
    remove_fixture(&directory);
}

#[gpui::test]
fn sidebar_pointer_and_keyboard_resize_persist_globally_across_restart(cx: &mut TestAppContext) {
    let directory = fixture_dir();
    let resources = ResourcePaths::test(&directory);
    let services = NativeServices::new(resources.clone());
    let (view, window) = cx
        .add_window_view(|_, cx| DirectoryWindow::restore(directory.clone(), false, services, cx));
    window.simulate_resize(gpui::size(px(900.0), px(650.0)));
    window.run_until_parked();

    let resizer = window
        .debug_bounds("sidebar-resizer")
        .expect("native sidebar resizer");
    let start = gpui::point(resizer.center().x, resizer.center().y);
    let end = gpui::point(start.x + px(70.0), start.y);
    window.simulate_mouse_down(start, MouseButton::Left, gpui::Modifiers::default());
    window.simulate_mouse_move(end, Some(MouseButton::Left), gpui::Modifiers::default());
    window.simulate_mouse_up(end, MouseButton::Left, gpui::Modifiers::default());
    view.update(window, |view, _| {
        assert_eq!(view.layout.sidebar_width, 290.0);
        assert_eq!(view.settings.view.sidebar_width, 290.0);
        assert!(view.pointer.sidebar_resize.is_none());
        view.settings_store.as_ref().unwrap().flush();
    });

    window.simulate_keystrokes("left");
    view.update(window, |view, _| {
        assert_eq!(view.layout.sidebar_width, 280.0);
        assert_eq!(view.settings.view.sidebar_width, 280.0);
        view.settings_store.as_ref().unwrap().flush();
    });
    window.run_until_parked();
    let resized = window.debug_bounds("sidebar-resizer").unwrap();
    assert_eq!(f32::from(resized.left()), 272.0);
    assert_eq!(f32::from(resized.right()), 280.0);

    let saved: AppSettings =
        serde_json::from_slice(&fs::read(resources.config_dir.join("settings-v1.json")).unwrap())
            .unwrap();
    assert_eq!(saved.view.sidebar_width, 280.0);

    let restart_services = NativeServices::new(resources);
    let (restarted, restarted_window) = cx.add_window_view(|_, cx| {
        DirectoryWindow::restore(directory.clone(), false, restart_services, cx)
    });
    restarted_window.simulate_resize(gpui::size(px(900.0), px(650.0)));
    restarted_window.run_until_parked();
    restarted.update(restarted_window, |view, _| {
        assert_eq!(view.layout.sidebar_width, 280.0);
        assert_eq!(view.settings.view.sidebar_width, 280.0);
    });
    assert_eq!(
        f32::from(
            restarted_window
                .debug_bounds("sidebar-resizer")
                .unwrap()
                .left()
        ),
        272.0
    );
    assert_eq!(
        f32::from(
            restarted_window
                .debug_bounds("sidebar-resizer")
                .unwrap()
                .right()
        ),
        280.0
    );
    remove_fixture(&directory);
}

#[gpui::test]
fn custom_accent_and_font_validate_render_persist_and_cancel(cx: &mut TestAppContext) {
    cx.update(|cx| {
        cx.bind_keys([
            KeyBinding::new("escape", ClearSelection, Some("browser")),
            KeyBinding::new("enter", OpenSelected, Some("browser")),
        ]);
    });
    let directory = fixture_dir();
    let resources = ResourcePaths::test(&directory);
    let services = NativeServices::new(resources.clone());
    let (view, window) = cx
        .add_window_view(|_, cx| DirectoryWindow::restore(directory.clone(), false, services, cx));
    window.simulate_resize(gpui::size(px(900.0), px(650.0)));
    let focus = view.update(window, |view, cx| {
        view.settings_ui.panel_open = true;
        view.settings.appearance.accent = AccentColor::Pink;
        view.cycle_accent(cx);
        view.focus_handle.clone()
    });
    window.update(|window, cx| window.focus(&focus, cx));
    window.run_until_parked();
    assert!(window.debug_bounds("appearance-value-editor").is_some());
    assert!(window.debug_bounds("appearance-value-input").is_some());

    view.update(window, |view, cx| {
        let editor = view.settings_ui.appearance_value_editor.as_mut().unwrap();
        editor.input = "#12".to_string();
        view.submit_appearance_value_editor(cx);
        assert!(
            view.settings_ui
                .appearance_value_editor
                .as_ref()
                .unwrap()
                .error
                .is_some()
        );
        assert_eq!(view.settings.appearance.accent, AccentColor::Pink);

        view.settings_ui
            .appearance_value_editor
            .as_mut()
            .unwrap()
            .input = "#34a853".to_string();
        view.submit_appearance_value_editor(cx);
        assert!(view.settings_ui.appearance_value_editor.is_none());
        assert_eq!(view.settings.appearance.accent, AccentColor::Custom);
        assert_eq!(view.settings.appearance.accent_custom, "#34A853");
        assert_eq!(
            UiPalette::for_settings(&view.settings, WindowAppearance::Dark).accent,
            rgb(0x34a853)
        );

        view.settings.appearance.font = FontChoice::Serif;
        view.cycle_font(cx);
        assert!(matches!(
            view.settings_ui
                .appearance_value_editor
                .as_ref()
                .map(|editor| editor.kind),
            Some(AppearanceValueKind::Font)
        ));
        view.settings_ui
            .appearance_value_editor
            .as_mut()
            .unwrap()
            .input = "Segoe UI Variable".to_string();
    });
    window.run_until_parked();
    window.simulate_keystrokes("enter");
    view.update(window, |view, _| {
        assert_eq!(view.settings.appearance.font, FontChoice::Custom);
        assert_eq!(font_family(&view.settings), "Segoe UI Variable");
        view.settings_store.as_ref().unwrap().flush();
    });
    window.run_until_parked();
    assert!(window.debug_bounds("settings-panel").is_some());

    let saved: AppSettings =
        serde_json::from_slice(&fs::read(resources.config_dir.join("settings-v1.json")).unwrap())
            .unwrap();
    assert_eq!(saved.appearance.accent, AccentColor::Custom);
    assert_eq!(saved.appearance.accent_custom, "#34A853");
    assert_eq!(saved.appearance.font, FontChoice::Custom);
    assert_eq!(saved.appearance.font_custom, "Segoe UI Variable");

    let restart_services = NativeServices::new(resources);
    let (restarted, restarted_window) = cx.add_window_view(|_, cx| {
        DirectoryWindow::restore(directory.clone(), false, restart_services, cx)
    });
    let focus = restarted.update(restarted_window, |view, cx| {
        assert_eq!(view.settings, saved);
        view.settings_ui.panel_open = true;
        view.cycle_accent(cx);
        view.settings_ui
            .appearance_value_editor
            .as_mut()
            .unwrap()
            .input = "#FF0000".to_string();
        view.focus_handle.clone()
    });
    restarted_window.update(|window, cx| window.focus(&focus, cx));
    restarted_window.run_until_parked();
    restarted_window.simulate_keystrokes("escape");
    restarted.update(restarted_window, |view, _| {
        assert!(view.settings_ui.appearance_value_editor.is_none());
        assert_eq!(view.settings.appearance.accent_custom, "#34A853");
    });
    remove_fixture(&directory);
}

#[gpui::test]
fn named_themes_validate_import_export_apply_delete_and_restart(cx: &mut TestAppContext) {
    cx.update(|cx| {
        cx.bind_keys([
            KeyBinding::new("escape", ClearSelection, Some("browser")),
            KeyBinding::new("enter", OpenSelected, Some("browser")),
        ]);
    });
    let directory = fixture_dir();
    let resources = ResourcePaths::test(&directory);
    let services = NativeServices::new(resources.clone());
    let (view, window) = cx
        .add_window_view(|_, cx| DirectoryWindow::restore(directory.clone(), false, services, cx));
    let focus = view.update(window, |view, cx| {
        view.settings_ui.panel_open = true;
        view.settings_ui.tab = SettingsTab::Themes;
        view.settings.appearance.theme = ThemeMode::Light;
        view.settings.appearance.accent = AccentColor::Orange;
        view.settings.appearance.density = Density::Compact;
        view.settings.appearance.high_contrast = true;
        view.open_named_theme_editor(cx);
        view.settings_ui.named_theme_editor.as_mut().unwrap().input = "Default".to_string();
        view.submit_named_theme_editor(cx);
        assert!(view.settings.named_themes.is_empty());
        assert!(
            view.settings_ui
                .named_theme_editor
                .as_ref()
                .unwrap()
                .error
                .is_some()
        );
        view.settings_ui.named_theme_editor.as_mut().unwrap().input = "Night Shift".to_string();
        view.focus_handle.clone()
    });
    window.update(|window, cx| window.focus(&focus, cx));
    window.run_until_parked();
    assert!(window.debug_bounds("named-theme-editor").is_some());
    assert!(window.debug_bounds("named-theme-name-input").is_some());

    window.simulate_keystrokes("enter");
    view.update(window, |view, cx| {
        assert!(view.settings_ui.named_theme_editor.is_none());
        let saved = view
            .settings
            .named_themes
            .get("Night Shift")
            .unwrap()
            .clone();
        assert_eq!(saved.theme, ThemeMode::Light);
        assert_eq!(saved.accent, AccentColor::Orange);
        assert_eq!(saved.density, Density::Compact);

        view.copy_current_theme(cx);
        let exported = cx
            .read_from_clipboard()
            .and_then(|item| item.text())
            .unwrap();
        assert!(!exported.contains("highContrast"));
        assert_eq!(serde_json::from_str::<ThemeSpec>(&exported).unwrap(), saved);

        view.settings.appearance = AppearanceSettings::default();
        view.settings.appearance.high_contrast = false;
        view.apply_named_theme("Night Shift", cx);
        assert_eq!(view.settings.appearance.theme, ThemeMode::Light);
        assert_eq!(view.settings.appearance.accent, AccentColor::Orange);
        assert!(!view.settings.appearance.high_contrast);

        view.settings.appearance.font = FontChoice::Serif;
        view.update_named_theme("Night Shift", cx);
        assert_eq!(
            view.settings.named_themes["Night Shift"].font,
            FontChoice::Serif
        );
        view.copy_all_named_themes(cx);
        let exported = cx
            .read_from_clipboard()
            .and_then(|item| item.text())
            .unwrap();
        let all: BTreeMap<String, ThemeSpec> = serde_json::from_str(&exported).unwrap();
        assert_eq!(all, view.settings.named_themes);

        cx.write_to_clipboard(ClipboardItem::new_string("{not theme json".to_string()));
        view.import_named_themes_from_clipboard(cx);
        assert_eq!(view.settings.named_themes.len(), 1);

        let mut imported = ThemeSpec::from_appearance(&AppearanceSettings::default());
        imported.accent = AccentColor::Purple;
        cx.write_to_clipboard(ClipboardItem::new_string(
            serde_json::to_string(&imported).unwrap(),
        ));
        view.import_named_themes_from_clipboard(cx);
        assert_eq!(
            view.settings.named_themes["Imported theme"].accent,
            AccentColor::Purple
        );

        view.delete_named_theme("Night Shift", cx);
        assert!(!view.settings.named_themes.contains_key("Night Shift"));
        view.settings_store.as_ref().unwrap().flush();
    });
    window.run_until_parked();
    assert!(window.debug_bounds("settings-theme-import").is_some());

    let persisted: AppSettings =
        serde_json::from_slice(&fs::read(resources.config_dir.join("settings-v1.json")).unwrap())
            .unwrap();
    assert_eq!(persisted.named_themes.len(), 1);
    assert_eq!(
        persisted.named_themes["Imported theme"].accent,
        AccentColor::Purple
    );

    let restart_services = NativeServices::new(resources);
    let (restarted, restarted_window) = cx.add_window_view(|_, cx| {
        DirectoryWindow::restore(directory.clone(), false, restart_services, cx)
    });
    let focus = restarted.update(restarted_window, |view, cx| {
        assert_eq!(view.settings, persisted);
        view.open_named_theme_editor(cx);
        view.settings_ui.named_theme_editor.as_mut().unwrap().input = "Discard me".to_string();
        view.focus_handle.clone()
    });
    restarted_window.update(|window, cx| window.focus(&focus, cx));
    restarted_window.run_until_parked();
    restarted_window.simulate_keystrokes("escape");
    restarted.update(restarted_window, |view, _| {
        assert!(view.settings_ui.named_theme_editor.is_none());
        assert_eq!(view.settings.named_themes, persisted.named_themes);
    });
    remove_fixture(&directory);
}

#[gpui::test]
fn settings_keybinding_opens_the_native_panel_and_escape_closes_it(cx: &mut TestAppContext) {
    cx.update(|cx| {
        cx.bind_keys([
            KeyBinding::new("ctrl-,", ToggleSettingsPanel, Some("browser")),
            KeyBinding::new("escape", ClearSelection, Some("browser")),
        ]);
    });
    let (view, window) = cx.add_window_view(|window, cx| {
        let view = DirectoryWindow::new(PathBuf::from("sample"), NativeServices::default(), cx);
        window.focus(&view.focus_handle, cx);
        view
    });
    window.simulate_resize(gpui::size(px(1040.0), px(720.0)));
    window.run_until_parked();

    window.simulate_keystrokes("ctrl-,");
    view.update(window, |view, _| assert!(view.settings_ui.panel_open));
    window.run_until_parked();

    let backdrop = window.debug_bounds("settings-backdrop").unwrap();
    let panel = window.debug_bounds("settings-panel").unwrap();
    let header = window.debug_bounds("settings-header").unwrap();
    let content = window.debug_bounds("settings-content").unwrap();
    let tabs = window.debug_bounds("settings-tabs").unwrap();
    let active = window.debug_bounds("settings-active-section").unwrap();
    let footer = window.debug_bounds("settings-footer").unwrap();
    assert_eq!(f32::from(backdrop.size.width), 1040.0);
    assert_eq!(f32::from(backdrop.size.height), 720.0);
    assert_eq!(f32::from(panel.size.width), 992.0);
    assert_eq!(f32::from(panel.size.height), 640.0);
    assert_eq!(f32::from(header.size.height), 46.0);
    assert_eq!(f32::from(footer.size.height), 46.0);
    assert_eq!(f32::from(tabs.size.width), 172.0);
    assert_eq!(panel.top(), px(40.0));
    assert_eq!(panel.left(), px(24.0));
    assert_eq!(header.top(), panel.top() + px(1.0));
    assert_eq!(header.bottom(), content.top());
    assert_eq!(content.bottom(), footer.top());
    assert_eq!(footer.bottom() + px(1.0), panel.bottom());
    assert!(active.left() > tabs.right());
    assert!(window.debug_bounds("settings-general").is_some());
    assert!(window.debug_bounds("settings-hidden").is_some());

    for (tab_index, section_selector, control_selector) in [
        (1, "settings-integration", "settings-refresh-helpers"),
        (2, "settings-plugins", "settings-plugins"),
        (3, "settings-appearance", "settings-theme-options"),
        (4, "settings-themes", "settings-theme-save"),
        (5, "settings-shortcuts", "settings-shortcuts-reset"),
        (6, "settings-about", "settings-update-action"),
    ] {
        let tab_selector = Box::leak(format!("settings-tab-{tab_index}").into_boxed_str());
        let target = window.debug_bounds(tab_selector).unwrap().center();
        window.simulate_click(target, gpui::Modifiers::default());
        window.run_until_parked();
        assert!(
            window.debug_bounds(section_selector).is_some(),
            "settings tab {tab_index} did not render {section_selector}"
        );
        assert!(
            window.debug_bounds(control_selector).is_some(),
            "settings tab {tab_index} did not expose {control_selector}"
        );
        if tab_index == 3 {
            let slider = window.debug_bounds("settings-ui-scale").unwrap();
            let track = window.debug_bounds("settings-ui-scale-track").unwrap();
            assert!(track.left() > slider.left());
            assert!(track.right() < slider.right());
            assert!(track.top() > slider.top());
            assert!(track.bottom() < slider.bottom());
        }
    }

    window.simulate_resize(gpui::size(px(800.0), px(600.0)));
    window.run_until_parked();
    let compact_panel = window.debug_bounds("settings-panel").unwrap();
    let compact_tabs = window.debug_bounds("settings-tabs").unwrap();
    let compact_active = window.debug_bounds("settings-active-section").unwrap();
    assert_eq!(f32::from(compact_panel.size.width), 768.0);
    assert_eq!(f32::from(compact_panel.size.height), 568.0);
    assert_eq!(compact_panel.left(), px(16.0));
    assert_eq!(compact_panel.top(), px(16.0));
    assert_eq!(f32::from(compact_tabs.size.height), 48.0);
    assert!(compact_active.top() > compact_tabs.bottom());
    assert_eq!(compact_active.left(), compact_tabs.left());

    window.simulate_keystrokes("escape");
    view.update(window, |view, _| assert!(!view.settings_ui.panel_open));
    window.run_until_parked();
    assert!(window.debug_bounds("settings-panel").is_none());
}

#[gpui::test]
fn settings_scroll_does_not_reach_the_listing_behind_the_modal(cx: &mut TestAppContext) {
    let entries = (0..100)
        .map(|index| absolute_entry(PathBuf::from(format!("sample/{index:03}.txt"))))
        .collect::<Vec<_>>();
    let (view, window) = cx.add_window_view(|window, cx| {
        let mut view = DirectoryWindow::new(PathBuf::from("sample"), NativeServices::default(), cx);
        view.browser.replace_entries(entries);
        view.listing.state = ListingState::Ready;
        view.settings_ui.panel_open = true;
        view.settings_ui.tab = SettingsTab::Appearance;
        window.focus(&view.focus_handle, cx);
        view
    });
    window.simulate_resize(gpui::size(px(800.0), px(600.0)));
    window.run_until_parked();

    let listing_scroll = view.update(window, |view, _| {
        view.listing.scroll_handle.0.borrow().base_handle.clone()
    });
    listing_scroll.set_offset(gpui::point(px(0.0), px(0.0)));
    let settings = window.debug_bounds("settings-active-section").unwrap();
    window.simulate_event(gpui::ScrollWheelEvent {
        position: settings.center(),
        delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.0), px(-120.0))),
        ..Default::default()
    });

    assert_eq!(listing_scroll.offset().y, px(0.0));
}

#[gpui::test]
fn shared_state_changes_are_not_reapplied_by_the_window_that_made_them(cx: &mut TestAppContext) {
    let directory = fixture_dir();
    let favorite = directory.join("favorite");
    fs::create_dir(&favorite).unwrap();
    let resources = ResourcePaths::test(&directory);
    fs::create_dir_all(&resources.config_dir).unwrap();
    let (runtime, _) = WindowRuntime::open(&resources.config_dir);
    let services = NativeServices::new(resources);
    let window_runtime = runtime.clone();
    let (view, cx) = cx.add_window_view(|_, cx| {
        DirectoryWindow::restore_window_session(
            directory.clone(),
            true,
            services,
            Some(window_runtime),
            "primary".to_string(),
            cx,
        )
    });
    cx.run_until_parked();
    let notifications = Rc::new(Cell::new(0_usize));
    let counter = Rc::clone(&notifications);
    let _subscription =
        cx.update(|_, cx| cx.observe(&view, move |_, _| counter.set(counter.get() + 1)));
    let revision = || runtime.shared_state_revision.load(Ordering::Acquire);

    // A local change is recorded as seen, so the next pull is a no-op.
    view.update(cx, |view, cx| {
        assert!(view.mutate_shared_session(|session| session.toggle_favorite(favorite.clone())));
        assert_eq!(view.shared_state_revision, revision());
        view.pull_shared_state(cx);
    });
    assert_eq!(notifications.get(), 0);

    // A revision that carries nothing new for this window is skipped too.
    runtime.shared_state_revision.fetch_add(1, Ordering::AcqRel);
    view.update(cx, |view, cx| {
        view.pull_shared_state(cx);
        assert_eq!(view.shared_state_revision, revision());
    });
    assert_eq!(notifications.get(), 0);

    // Another window's change is applied once.
    let mut other_window_seen = revision();
    runtime.mutate_session(&mut other_window_seen, |session| {
        session.record_go_to_folder(favorite.clone());
    });
    view.update(cx, |view, cx| {
        view.pull_shared_state(cx);
        assert_eq!(
            view.browser.go_to_folder_recents(),
            std::slice::from_ref(&favorite)
        );
    });
    assert_eq!(notifications.get(), 1);

    // Local settings and workspace changes are recorded as seen too.
    view.update(cx, |view, cx| {
        view.settings.view.show_status_bar = !view.settings.view.show_status_bar;
        view.persist_settings();
        assert_eq!(view.shared_state_revision, revision());
        let snapshot = view.workspace_snapshot();
        view.mutate_workspaces(|workspaces| workspaces.save_current("recorded", snapshot))
            .unwrap();
        assert_eq!(view.shared_state_revision, revision());
        view.pull_shared_state(cx);
    });
    assert_eq!(notifications.get(), 1);

    // A local change made before pulling another window's settings change must
    // not hide that change from the next pull.
    let mut settings = view.read_with(cx, |view, _| view.settings.clone());
    settings.view.show_hidden = !settings.view.show_hidden;
    let show_hidden = settings.view.show_hidden;
    // Published by another window that has not seen any shared changes.
    runtime.publish_settings(&mut 0, settings);
    view.update(cx, |view, cx| {
        view.mutate_shared_session(|session| session.toggle_favorite(favorite.clone()));
        assert_ne!(view.shared_state_revision, revision());
        view.pull_shared_state(cx);
        assert_eq!(view.settings.view.show_hidden, show_hidden);
        assert_eq!(view.browser.show_hidden(), show_hidden);
        assert_eq!(view.shared_state_revision, revision());
        view.session_store.as_ref().unwrap().flush();
        view.settings_store.as_ref().unwrap().flush();
        view.workspace_store.as_ref().unwrap().flush();
    });
    remove_fixture(&directory);
}
