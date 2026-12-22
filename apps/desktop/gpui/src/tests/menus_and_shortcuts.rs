use super::*;

#[gpui::test]
fn native_context_menu_matches_core_legacy_actions_across_all_views(cx: &mut TestAppContext) {
    let directory = fixture_dir();
    let first = directory.join("a.txt");
    let archive = directory.join("b.zip");
    let folder = directory.join("folder");
    let second = directory.join("z.txt");
    fs::write(&first, "first").unwrap();
    fs::write(&archive, b"PK\x05\x06\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0").unwrap();
    fs::create_dir(&folder).unwrap();
    fs::write(&second, "second").unwrap();
    let mut folder_entry = metadata_entry(folder.clone());
    folder_entry.is_dir = true;
    let entries = vec![
        metadata_entry(first.clone()),
        metadata_entry(archive.clone()),
        folder_entry,
        metadata_entry(second.clone()),
    ];
    let backend = FakePlatformActionsBackend::default();
    let services = NativeServices::with_platform_actions_backend(
        ResourcePaths::test(&directory),
        Arc::new(backend.clone()),
    );
    let (view, window) = cx.add_window_view(|window, cx| {
        let view = DirectoryWindow::new(directory.clone(), services, cx);
        window.focus(&view.focus_handle(cx), cx);
        view
    });
    view.update(window, |view, cx| {
        view.browser.replace_entries(entries.clone());
        view.listing.state = ListingState::Ready;
        cx.notify();
    });
    window.simulate_resize(gpui::size(px(1200.0), px(720.0)));
    window.run_until_parked();

    let first_index = view.update(window, |view, _| {
        view.browser
            .visible_entries()
            .iter()
            .position(|entry| entry.path == first)
            .unwrap()
    });
    let first_point = window
        .debug_bounds(Box::leak(format!("entry-{first_index}").into_boxed_str()))
        .unwrap()
        .center();
    window.simulate_mouse_down(first_point, MouseButton::Right, gpui::Modifiers::default());
    window.simulate_mouse_up(first_point, MouseButton::Right, gpui::Modifiers::default());
    assert!(window.debug_bounds("file-context-menu").is_some());
    for selector in [
        "context-menu-open",
        "context-menu-preview",
        "context-menu-rename",
        "context-menu-copy",
        "context-menu-cut",
        "context-menu-delete",
        "context-menu-reveal",
        "context-menu-compress",
    ] {
        assert!(
            window.debug_bounds(selector).is_some(),
            "{selector} should render for one file"
        );
    }
    assert!(window.debug_bounds("context-menu-quick-look").is_none());
    #[cfg(windows)]
    assert!(window.debug_bounds("context-menu-open-with").is_some());
    #[cfg(target_os = "macos")]
    {
        let poll_deadline = Instant::now() + POLL_TIMEOUT;
        while Instant::now() < poll_deadline {
            window.run_until_parked();
            if view.update(window, |view, _| {
                view.context_menu
                    .menu
                    .as_ref()
                    .is_some_and(|menu| !menu.open_with_apps.is_empty())
            }) {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        window.draw(
            gpui::point(px(0.0), px(0.0)),
            gpui::size(px(1200.0), px(720.0)),
            |_, _| view.clone().into_element(),
        );
        assert!(
            window
                .debug_bounds("context-menu-open-with-toggle")
                .is_some()
        );
        view.update(window, |view, cx| {
            view.execute_context_menu_action(ContextMenuAction::ToggleOpenWith, cx)
        });
        window.draw(
            gpui::point(px(0.0), px(0.0)),
            gpui::size(px(1200.0), px(720.0)),
            |_, _| view.clone().into_element(),
        );
        assert!(window.debug_bounds("context-menu-open-with-app").is_some());
    }

    backend.state.lock().unwrap().actions.clear();

    let reveal = window.debug_bounds("context-menu-reveal").unwrap().center();
    window.simulate_click(reveal, gpui::Modifiers::default());
    let poll_deadline = Instant::now() + POLL_TIMEOUT;
    while Instant::now() < poll_deadline {
        window.run_until_parked();
        if !backend.state.lock().unwrap().actions.is_empty() {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(
        backend.state.lock().unwrap().actions,
        vec![RecordedPlatformAction::Reveal(first.clone())]
    );
    view.update(window, |view, _| assert!(view.context_menu.menu.is_none()));
    window.draw(
        gpui::point(px(0.0), px(0.0)),
        gpui::size(px(1200.0), px(720.0)),
        |_, _| view.clone().into_element(),
    );
    window.simulate_mouse_down(first_point, MouseButton::Right, gpui::Modifiers::default());
    window.simulate_mouse_up(first_point, MouseButton::Right, gpui::Modifiers::default());
    window.simulate_keystrokes("down down down enter");
    view.update(window, |view, _| {
        let clipboard = view
            .clipboard
            .state
            .as_ref()
            .expect("keyboard Copy should run");
        assert_eq!(clipboard.kind, ClipboardKind::Copy);
        assert_eq!(clipboard.paths.as_slice(), std::slice::from_ref(&first));
    });
    window.draw(
        gpui::point(px(0.0), px(0.0)),
        gpui::size(px(1200.0), px(720.0)),
        |_, _| view.clone().into_element(),
    );

    view.update(window, |view, cx| {
        view.browser.select(first.clone());
        view.browser.toggle_selection(second.clone());
        cx.notify();
    });
    window.run_until_parked();
    window.simulate_mouse_down(first_point, MouseButton::Right, gpui::Modifiers::default());
    window.simulate_mouse_up(first_point, MouseButton::Right, gpui::Modifiers::default());
    view.update(window, |view, _| {
        assert_eq!(view.browser.selection_count(), 2)
    });
    assert!(window.debug_bounds("context-menu-batch-rename").is_some());
    let copy = window.debug_bounds("context-menu-copy").unwrap().center();
    window.simulate_click(copy, gpui::Modifiers::default());
    view.update(window, |view, _| {
        assert_eq!(view.clipboard.state.as_ref().unwrap().paths.len(), 2)
    });
    window.draw(
        gpui::point(px(0.0), px(0.0)),
        gpui::size(px(1200.0), px(720.0)),
        |_, _| view.clone().into_element(),
    );

    let folder_index = view.update(window, |view, _| {
        view.browser
            .visible_entries()
            .iter()
            .position(|entry| entry.path == folder)
            .unwrap()
    });
    let folder_selector = Box::leak(format!("entry-{folder_index}").into_boxed_str());
    let folder_point = window.debug_bounds(folder_selector).unwrap().center();
    window.simulate_mouse_down(folder_point, MouseButton::Right, gpui::Modifiers::default());
    window.simulate_mouse_up(folder_point, MouseButton::Right, gpui::Modifiers::default());
    view.update(window, |view, _| {
        assert_eq!(view.browser.selection_count(), 1);
        assert!(view.browser.is_selected(&folder));
    });
    let favorite = window
        .debug_bounds("context-menu-favorite")
        .unwrap()
        .center();
    window.simulate_click(favorite, gpui::Modifiers::default());
    view.update(window, |view, _| assert!(view.browser.is_favorite(&folder)));
    window.draw(
        gpui::point(px(0.0), px(0.0)),
        gpui::size(px(1200.0), px(720.0)),
        |_, _| view.clone().into_element(),
    );

    let listing = window.debug_bounds("listing-drop-surface").unwrap();
    let empty_point = gpui::point(listing.right() - px(4.0), listing.bottom() - px(4.0));
    window.simulate_mouse_down(empty_point, MouseButton::Right, gpui::Modifiers::default());
    window.simulate_mouse_up(empty_point, MouseButton::Right, gpui::Modifiers::default());
    assert!(window.debug_bounds("context-menu-paste").is_some());
    view.update(window, |view, _| {
        assert!(
            view.context_menu
                .menu
                .as_ref()
                .is_some_and(|menu| menu.paths.is_empty())
        );
        assert_eq!(view.context_menu_actions(), empty_space_menu(true));
    });
    window.simulate_keystrokes("escape");
    window.draw(
        gpui::point(px(0.0), px(0.0)),
        gpui::size(px(1200.0), px(720.0)),
        |_, _| view.clone().into_element(),
    );
    view.update(window, |view, _| assert!(view.context_menu.menu.is_none()));

    view.update(window, |view, cx| {
        view.browser.set_view_mode(ViewMode::Grid);
        cx.notify();
    });
    window.draw(
        gpui::point(px(0.0), px(0.0)),
        gpui::size(px(1200.0), px(720.0)),
        |_, _| view.clone().into_element(),
    );
    let archive_index = view.update(window, |view, _| {
        view.browser
            .visible_entries()
            .iter()
            .position(|entry| entry.path == archive)
            .unwrap()
    });
    let grid_selector = Box::leak(format!("grid-entry-{archive_index}").into_boxed_str());
    let grid_point = window.debug_bounds(grid_selector).unwrap().center();
    window.simulate_mouse_down(grid_point, MouseButton::Right, gpui::Modifiers::default());
    window.simulate_mouse_up(grid_point, MouseButton::Right, gpui::Modifiers::default());
    view.update(window, |view, _| {
        let actions = view.context_menu_actions();
        assert!(
            actions
                .iter()
                .any(|(action, _)| *action == ContextMenuAction::InspectArchive)
        );
        assert!(
            actions
                .iter()
                .any(|(action, _)| *action == ContextMenuAction::ExtractArchive)
        );
    });
    window.simulate_keystrokes("escape");

    let column_root = PathBuf::from("column-context-menu");
    view.update(window, |view, cx| {
        view.browser.set_view_mode(ViewMode::Column);
        view.column_view.columns = ColumnState::new(&column_root);
        assert!(view.column_view.columns.apply_listed(&column_root, entries));
        cx.notify();
    });
    window.draw(
        gpui::point(px(0.0), px(0.0)),
        gpui::size(px(1200.0), px(720.0)),
        |_, _| view.clone().into_element(),
    );
    let column_index = view.update(window, |view, _| {
        view.column_view.columns.columns()[0]
            .visible_entries(&view.browser)
            .iter()
            .position(|entry| entry.path == second)
            .unwrap()
    });
    let column_selector = Box::leak(format!("column-entry-0-{column_index}").into_boxed_str());
    let column_point = window.debug_bounds(column_selector).unwrap().center();
    window.simulate_mouse_down(column_point, MouseButton::Right, gpui::Modifiers::default());
    window.simulate_mouse_up(column_point, MouseButton::Right, gpui::Modifiers::default());
    view.update(window, |view, _| {
        assert_eq!(
            view.context_menu.menu.as_ref().unwrap().paths.as_slice(),
            std::slice::from_ref(&second)
        );
        assert!(
            view.context_menu_actions()
                .iter()
                .any(|(action, _)| *action == ContextMenuAction::Preview)
        );
    });
    window.simulate_keystrokes("escape");

    let ancestor_root = PathBuf::from("ancestor-context-menu");
    let ancestor_folder = ancestor_root.join("child");
    let mut ancestor_entry = absolute_entry(ancestor_folder.clone());
    ancestor_entry.is_dir = true;
    let ancestor_file = absolute_entry(ancestor_folder.join("base.txt"));
    view.update(window, |view, cx| {
        view.column_view.columns = ColumnState::new(&ancestor_folder);
        assert!(
            view.column_view
                .columns
                .apply_listed(&ancestor_root, vec![ancestor_entry])
        );
        assert!(
            view.column_view
                .columns
                .apply_listed(&ancestor_folder, vec![ancestor_file])
        );
        cx.notify();
    });
    window.draw(
        gpui::point(px(0.0), px(0.0)),
        gpui::size(px(1200.0), px(720.0)),
        |_, _| view.clone().into_element(),
    );
    let ancestor_point = window.debug_bounds("column-entry-0-0").unwrap().center();
    window.simulate_mouse_down(
        ancestor_point,
        MouseButton::Right,
        gpui::Modifiers::default(),
    );
    window.simulate_mouse_up(
        ancestor_point,
        MouseButton::Right,
        gpui::Modifiers::default(),
    );
    view.update(window, |view, _| {
        assert_eq!(
            view.context_menu.menu.as_ref().unwrap().paths.as_slice(),
            std::slice::from_ref(&ancestor_folder)
        );
    });
    let ancestor_copy = window.debug_bounds("context-menu-copy").unwrap().center();
    window.simulate_click(ancestor_copy, gpui::Modifiers::default());
    view.update(window, |view, _| {
        assert_eq!(
            view.clipboard.state.as_ref().unwrap().paths.as_slice(),
            std::slice::from_ref(&ancestor_folder)
        );
    });

    remove_fixture(&directory);
}

#[gpui::test]
fn shortcut_rebinding_rejects_conflicts_dispatches_live_and_survives_restart(
    cx: &mut TestAppContext,
) {
    let directory = fixture_dir();
    let resources = explorie_native_services::ResourcePaths::test(&directory);
    fs::create_dir_all(&resources.config_dir).unwrap();
    let mut settings = AppSettings::default();
    settings
        .shortcut_bindings
        .insert("settings-open".to_string(), "secondary-alt-k".to_string());
    fs::write(
        resources.config_dir.join("settings-v1.json"),
        serde_json::to_vec_pretty(&settings).unwrap(),
    )
    .unwrap();

    let services = NativeServices::new(resources.clone());
    let window = cx.update(|cx| {
        cx.open_window(Default::default(), |window, cx| {
            let view = cx.new(|cx| {
                let view = DirectoryWindow::restore(directory.clone(), false, services, cx);
                view.install_shortcut_bindings(cx);
                view
            });
            window.focus(&view.focus_handle(cx), cx);
            view
        })
        .unwrap()
    });

    cx.dispatch_keystroke(*window, Keystroke::parse("ctrl-,").unwrap());
    window
        .update(cx, |view, _, _| assert!(!view.settings_ui.panel_open))
        .unwrap();
    cx.dispatch_keystroke(*window, secondary_keystroke("alt-k"));
    window
        .update(cx, |view, _, _| assert!(view.settings_ui.panel_open))
        .unwrap();

    window
        .update(cx, |view, _, cx| {
            view.open_shortcut_editor("settings-open", cx);
            view.handle_shortcut_editor_key(
                &KeyDownEvent {
                    keystroke: secondary_keystroke("c"),
                    is_held: false,
                    prefer_character_input: false,
                },
                cx,
            );
            assert!(
                view.settings_ui
                    .shortcut_editor
                    .as_ref()
                    .and_then(|editor| editor.error.as_deref())
                    .is_some_and(|error| error.contains("conflicts"))
            );
            view.handle_shortcut_editor_key(
                &KeyDownEvent {
                    keystroke: secondary_keystroke("alt-j"),
                    is_held: false,
                    prefer_character_input: false,
                },
                cx,
            );
            assert!(
                view.settings_ui
                    .shortcut_editor
                    .as_ref()
                    .unwrap()
                    .error
                    .is_none()
            );
            view.submit_shortcut_editor(cx);
            assert_eq!(
                view.commands()
                    .into_iter()
                    .find(|command| command.id == CommandId::OpenSettings)
                    .and_then(|command| command.shortcut),
                Some(display_binding("secondary-alt-j"))
            );
            view.close_settings_panel(cx);
            view.settings_store.as_ref().unwrap().flush();
        })
        .unwrap();

    cx.dispatch_keystroke(*window, secondary_keystroke("alt-k"));
    window
        .update(cx, |view, _, _| assert!(!view.settings_ui.panel_open))
        .unwrap();
    cx.dispatch_keystroke(*window, secondary_keystroke("alt-j"));
    window
        .update(cx, |view, _, _| assert!(view.settings_ui.panel_open))
        .unwrap();

    let persisted: AppSettings =
        serde_json::from_slice(&fs::read(resources.config_dir.join("settings-v1.json")).unwrap())
            .unwrap();
    assert_eq!(
        persisted
            .shortcut_bindings
            .get("settings-open")
            .map(String::as_str),
        Some("secondary-alt-j")
    );

    let restart_services = NativeServices::new(resources);
    let restarted_window = cx.update(|cx| {
        cx.open_window(Default::default(), |window, cx| {
            let view = cx.new(|cx| {
                let view = DirectoryWindow::restore(directory.clone(), false, restart_services, cx);
                view.install_shortcut_bindings(cx);
                view
            });
            window.focus(&view.focus_handle(cx), cx);
            view
        })
        .unwrap()
    });
    cx.dispatch_keystroke(*restarted_window, secondary_keystroke("alt-j"));
    restarted_window
        .update(cx, |view, _, _| {
            assert!(view.settings_ui.panel_open);
            assert_eq!(
                binding_for(&view.settings.shortcut_bindings, "settings-open")
                    .as_deref()
                    .map(display_binding),
                Some(display_binding("secondary-alt-j"))
            );
        })
        .unwrap();
    remove_fixture(&directory);
}

#[gpui::test]
fn bound_actions_switch_between_native_views(cx: &mut TestAppContext) {
    let window = cx.update(|cx| {
        cx.bind_keys([
            KeyBinding::new("ctrl-1", ShowListView, Some("browser")),
            KeyBinding::new("ctrl-2", ShowGridView, Some("browser")),
            KeyBinding::new("ctrl-3", ShowColumnView, Some("browser")),
            KeyBinding::new("ctrl-f", FocusSearch, Some("browser")),
        ]);
        cx.open_window(Default::default(), |window, cx| {
            let view = cx.new(|cx| {
                DirectoryWindow::new(PathBuf::from("sample"), NativeServices::default(), cx)
            });
            window.focus(&view.focus_handle(cx), cx);
            view
        })
        .unwrap()
    });

    cx.dispatch_keystroke(*window, Keystroke::parse("ctrl-2").unwrap());
    window
        .update(cx, |view, _, _| {
            assert_eq!(view.browser.view_mode(), ViewMode::Grid);
        })
        .unwrap();

    cx.dispatch_keystroke(*window, Keystroke::parse("ctrl-f").unwrap());
    cx.dispatch_keystroke(*window, Keystroke::parse("a").unwrap().with_simulated_ime());
    window
        .update(cx, |view, _, _| {
            assert!(view.search.active);
            assert_eq!(view.browser.search_query(), "a");
        })
        .unwrap();
    cx.dispatch_keystroke(*window, Keystroke::parse("escape").unwrap());
    window
        .update(cx, |view, _, _| {
            assert!(!view.search.active);
            assert!(view.browser.search_query().is_empty());
        })
        .unwrap();

    cx.dispatch_keystroke(*window, Keystroke::parse("ctrl-3").unwrap());
    window
        .update(cx, |view, _, _| {
            assert_eq!(view.browser.view_mode(), ViewMode::Column);
            assert_eq!(
                view.column_view.columns.paths().last(),
                Some(&PathBuf::from("sample"))
            );
            assert_eq!(
                view.column_view.tasks.len(),
                view.column_view.columns.paths().len()
            );
        })
        .unwrap();

    cx.dispatch_keystroke(*window, Keystroke::parse("ctrl-1").unwrap());
    window
        .update(cx, |view, _, _| {
            assert_eq!(view.browser.view_mode(), ViewMode::List);
            assert!(view.column_view.tasks.is_empty());
        })
        .unwrap();
}

#[gpui::test]
fn retained_plain_key_shortcuts_go_up_and_resize_grid(cx: &mut TestAppContext) {
    let directory = fixture_dir();
    let child = directory.join("child");
    fs::create_dir(&child).unwrap();
    let services = NativeServices::new(ResourcePaths::test(&directory));
    let (view, cx) = cx.add_window_view(|_, cx| DirectoryWindow::new(child.clone(), services, cx));

    view.update(cx, |view, cx| {
        view.set_view_mode(ViewMode::Grid, cx);
        view.settings.appearance.grid_min_width = 250;

        view.handle_type_select_key(
            &KeyDownEvent {
                keystroke: Keystroke::parse("=").unwrap().with_simulated_ime(),
                is_held: false,
                prefer_character_input: false,
            },
            cx,
        );
        assert_eq!(view.settings.appearance.grid_min_width, 260);

        view.handle_type_select_key(
            &KeyDownEvent {
                keystroke: Keystroke::parse("=").unwrap().with_simulated_ime(),
                is_held: false,
                prefer_character_input: false,
            },
            cx,
        );
        assert_eq!(view.settings.appearance.grid_min_width, 260);

        view.handle_type_select_key(
            &KeyDownEvent {
                keystroke: Keystroke::parse("-").unwrap().with_simulated_ime(),
                is_held: false,
                prefer_character_input: false,
            },
            cx,
        );
        assert_eq!(view.settings.appearance.grid_min_width, 250);

        view.handle_type_select_key(
            &KeyDownEvent {
                keystroke: Keystroke::parse("backspace").unwrap(),
                is_held: false,
                prefer_character_input: false,
            },
            cx,
        );
        // Explorer navigates up on Backspace; Finder ignores a plain Backspace.
        assert_eq!(
            view.browser.path(),
            if cfg!(target_os = "macos") {
                child.as_path()
            } else {
                directory.as_path()
            }
        );
    });

    cx.run_until_parked();
    remove_fixture(&directory);
}

#[gpui::test]
fn bound_actions_drive_tabs_favorites_and_multi_selection(cx: &mut TestAppContext) {
    let window = cx.update(|cx| {
        cx.bind_keys([
            KeyBinding::new("ctrl-a", SelectAll, Some("browser")),
            KeyBinding::new("escape", ClearSelection, Some("browser")),
            KeyBinding::new("down", SelectNext, Some("browser")),
            KeyBinding::new("shift-down", SelectNextRange, Some("browser")),
            KeyBinding::new("ctrl-t", NewTab, Some("browser")),
            KeyBinding::new("ctrl-w", CloseTab, Some("browser")),
            KeyBinding::new("ctrl-tab", NextTab, Some("browser")),
            KeyBinding::new("ctrl-d", ToggleFavorite, Some("browser")),
            KeyBinding::new("ctrl-shift-right", MoveTabRight, Some("browser")),
            KeyBinding::new("ctrl-shift-g", SaveSearch, Some("browser")),
        ]);
        cx.open_window(Default::default(), |window, cx| {
            let view = cx.new(|cx| {
                let mut view =
                    DirectoryWindow::new(PathBuf::from("sample"), NativeServices::default(), cx);
                view.browser.replace_entries(vec![
                    fixture_entry("a.txt"),
                    fixture_entry("b.txt"),
                    fixture_entry("c.txt"),
                ]);
                view.listing.state = ListingState::Ready;
                view
            });
            window.focus(&view.focus_handle(cx), cx);
            view
        })
        .unwrap()
    });

    cx.dispatch_keystroke(*window, Keystroke::parse("ctrl-a").unwrap());
    window
        .update(cx, |view, _, _| {
            assert_eq!(view.browser.selection_count(), 3);
        })
        .unwrap();
    cx.dispatch_keystroke(*window, Keystroke::parse("escape").unwrap());
    cx.dispatch_keystroke(*window, Keystroke::parse("down").unwrap());
    cx.dispatch_keystroke(*window, Keystroke::parse("shift-down").unwrap());
    window
        .update(cx, |view, _, _| {
            assert_eq!(view.browser.selection_count(), 2);
        })
        .unwrap();
    cx.dispatch_keystroke(*window, Keystroke::parse("escape").unwrap());
    cx.dispatch_keystroke(*window, Keystroke::parse("b").unwrap().with_simulated_ime());
    window
        .update(cx, |view, _, _| {
            assert_eq!(
                view.browser.selected_path(),
                Some(Path::new("sample/b.txt"))
            );
        })
        .unwrap();

    cx.dispatch_keystroke(*window, Keystroke::parse("ctrl-d").unwrap());
    window
        .update(cx, |view, _, _| {
            assert!(view.browser.is_favorite(Path::new("sample")));
            view.browser.set_search_query("a".to_string());
        })
        .unwrap();
    cx.dispatch_keystroke(*window, Keystroke::parse("ctrl-shift-g").unwrap());
    window
        .update(cx, |view, _, _| {
            assert_eq!(view.overlay.surface, ControlSurface::SmartFolders);
            assert_eq!(view.smart_folder_editor.as_ref().unwrap().name_pattern, "a");
            assert!(view.browser.smart_folders().is_empty());
        })
        .unwrap();
    // The draft was not changed, so Escape closes it without asking.
    cx.dispatch_keystroke(*window, Keystroke::parse("escape").unwrap());
    window
        .update(cx, |view, _, _| {
            assert!(view.settings_ui.confirmation.is_none());
            assert_eq!(view.overlay.surface, ControlSurface::Closed);
        })
        .unwrap();

    let first = window
        .update(cx, |view, _, _| view.browser.active_tab_id())
        .unwrap();
    cx.dispatch_keystroke(*window, Keystroke::parse("ctrl-t").unwrap());
    let second = window
        .update(cx, |view, _, _| {
            assert_eq!(view.browser.tabs().len(), 2);
            view.browser.active_tab_id()
        })
        .unwrap();
    assert_ne!(first, second);

    cx.dispatch_keystroke(*window, Keystroke::parse("ctrl-tab").unwrap());
    window
        .update(cx, |view, _, _| {
            assert_eq!(view.browser.active_tab_id(), first);
        })
        .unwrap();
    cx.dispatch_keystroke(*window, Keystroke::parse("ctrl-shift-right").unwrap());
    window
        .update(cx, |view, _, _| {
            assert_eq!(view.browser.tabs()[1].id(), first);
        })
        .unwrap();
    cx.dispatch_keystroke(*window, Keystroke::parse("ctrl-w").unwrap());
    window
        .update(cx, |view, _, _| {
            assert_eq!(view.browser.tabs().len(), 1);
            assert_eq!(view.browser.active_tab_id(), second);
        })
        .unwrap();
}

#[cfg(target_os = "macos")]
#[gpui::test]
fn close_shortcut_closes_the_last_tab_as_a_window_without_quitting(cx: &mut TestAppContext) {
    let directory = fixture_dir();
    cx.update(|cx| {
        cx.bind_keys([KeyBinding::new("cmd-w", CloseTab, Some("browser"))]);
    });
    let window = cx.update(|cx| {
        cx.open_window(Default::default(), |window, cx| {
            let view = cx.new(|cx| {
                DirectoryWindow::new(
                    directory.clone(),
                    NativeServices::new(ResourcePaths::test(&directory)),
                    cx,
                )
            });
            window.focus(&view.focus_handle(cx), cx);
            view
        })
        .unwrap()
    });

    assert_eq!(cx.update(|cx| cx.windows().len()), 1);
    cx.dispatch_keystroke(*window, Keystroke::parse("cmd-w").unwrap());
    cx.run_until_parked();
    assert!(cx.update(|cx| cx.windows().is_empty()));

    remove_fixture(&directory);
}

fn keymap_fixture(
    cx: &mut TestAppContext,
) -> (
    PathBuf,
    PathBuf,
    Entity<DirectoryWindow>,
    &mut gpui::VisualTestContext,
) {
    let directory = fixture_dir();
    let folder = directory.join("folder");
    fs::create_dir(&folder).unwrap();
    let services = NativeServices::new(ResourcePaths::test(&directory));
    let (view, window) = cx.add_window_view(|window, cx| {
        let view = DirectoryWindow::new(directory.clone(), services, cx);
        view.install_shortcut_bindings(cx);
        window.focus(&view.focus_handle, cx);
        view
    });
    window.simulate_resize(gpui::size(px(800.0), px(600.0)));
    let mut entry = absolute_entry(folder.clone());
    entry.is_dir = true;
    view.update(window, |view, cx| {
        view.browser.replace_entries(vec![entry]);
        view.browser.select(folder.clone());
        cx.notify();
    });
    window.run_until_parked();
    (directory, folder, view, window)
}

#[gpui::test]
fn return_submits_inline_prompts_instead_of_acting_on_the_selection(cx: &mut TestAppContext) {
    let (directory, _folder, view, window) = keymap_fixture(cx);
    view.update(window, |view, cx| view.prompt_rename_selected(cx));
    window.run_until_parked();
    window.update(|window, _| {
        assert!(
            window
                .context_stack()
                .iter()
                .any(|context| context.contains("NativeTextInput"))
        );
    });
    window.simulate_keystrokes("r e n a m e d enter");
    window.run_until_parked();
    view.update(window, |view, _| {
        assert!(view.mutation.prompt.is_none(), "Return submits the rename");
        assert_eq!(view.browser.path(), directory.as_path());
    });
    remove_fixture(&directory);
}

#[gpui::test]
fn command_palette_owns_arrow_keys_and_return(cx: &mut TestAppContext) {
    let (directory, folder, view, window) = keymap_fixture(cx);
    view.update(window, |view, cx| {
        view.open_control_surface(ControlSurface::CommandPalette, cx)
    });
    window.run_until_parked();
    window.simulate_keystrokes("v i e w");
    window.run_until_parked();
    let expected = view.update(window, |view, _| view.visible_commands()[1].id);
    window.simulate_keystrokes("down");
    view.update(window, |view, _| {
        assert_eq!(view.overlay.selected, 1);
        assert_eq!(view.browser.selected_paths(), vec![folder.clone()]);
    });
    window.simulate_keystrokes("up down enter");
    window.run_until_parked();
    view.update(window, |view, _| {
        assert_eq!(view.overlay.surface, ControlSurface::Closed);
        assert_eq!(
            view.settings.recent_commands.first().map(String::as_str),
            Some(expected.as_str())
        );
        assert_eq!(view.browser.path(), directory.as_path());
    });
    remove_fixture(&directory);
}

#[gpui::test]
fn return_follows_the_platform_file_manager(cx: &mut TestAppContext) {
    let (directory, folder, view, window) = keymap_fixture(cx);
    window.simulate_keystrokes("enter");
    window.run_until_parked();
    view.update(window, |view, _| {
        if cfg!(target_os = "macos") {
            // Finder renames on Return and opens with Cmd+O / Cmd+Down.
            assert!(matches!(
                view.mutation.prompt.as_ref().map(|prompt| &prompt.kind),
                Some(MutationPromptKind::Rename { .. })
            ));
            assert_eq!(view.browser.path(), directory.as_path());
        } else {
            assert_eq!(view.browser.path(), folder.as_path());
        }
    });
    remove_fixture(&directory);
}

#[cfg(target_os = "macos")]
#[gpui::test]
fn finder_open_and_navigation_chords_drive_the_browser(cx: &mut TestAppContext) {
    let (directory, folder, view, window) = keymap_fixture(cx);
    window.simulate_keystrokes("cmd-down");
    window.run_until_parked();
    view.update(window, |view, _| {
        assert_eq!(view.browser.path(), folder.as_path())
    });
    window.simulate_keystrokes("cmd-[");
    window.run_until_parked();
    view.update(window, |view, _| {
        assert_eq!(view.browser.path(), directory.as_path())
    });
    window.simulate_keystrokes("cmd-]");
    window.run_until_parked();
    view.update(window, |view, _| {
        assert_eq!(view.browser.path(), folder.as_path())
    });
    window.simulate_keystrokes("cmd-up");
    window.run_until_parked();
    view.update(window, |view, _| {
        assert_eq!(view.browser.path(), directory.as_path())
    });
    window.simulate_keystrokes("cmd-shift-g");
    window.run_until_parked();
    view.update(window, |view, cx| {
        assert!(view.navigation_ui.go_to_folder.is_some());
        view.close_go_to_folder(cx);
    });
    let hidden = view.update(window, |view, _| view.browser.show_hidden());
    window.simulate_keystrokes("cmd->");
    view.update(window, |view, _| {
        assert_ne!(view.browser.show_hidden(), hidden)
    });
    remove_fixture(&directory);
}

#[cfg(target_os = "macos")]
#[gpui::test]
fn cmd_backspace_edits_a_focused_text_field_instead_of_trashing(cx: &mut TestAppContext) {
    let (directory, folder, view, window) = keymap_fixture(cx);
    view.update(window, |view, cx| view.prompt_rename_selected(cx));
    window.run_until_parked();
    window.simulate_keystrokes("n e w cmd-backspace x");
    window.run_until_parked();
    view.update(window, |view, _| {
        let prompt = view.mutation.prompt.as_ref().unwrap();
        assert!(matches!(prompt.kind, MutationPromptKind::Rename { .. }));
        assert_eq!(prompt.input, "x");
    });
    assert!(folder.exists());
    remove_fixture(&directory);
}

#[gpui::test]
fn shortcut_recorder_captures_chords_that_are_already_bound(cx: &mut TestAppContext) {
    let (directory, _folder, view, window) = keymap_fixture(cx);
    view.update(window, |view, cx| {
        view.open_shortcut_editor("settings-open", cx)
    });
    window.run_until_parked();
    let go_to_folder = if cfg!(target_os = "macos") {
        "cmd-shift-g"
    } else {
        "ctrl-g"
    };
    window.simulate_keystrokes(go_to_folder);
    window.run_until_parked();
    view.update(window, |view, _| {
        assert!(
            view.navigation_ui.go_to_folder.is_none(),
            "recording must not run the bound command"
        );
        let editor = view.settings_ui.shortcut_editor.as_ref().unwrap();
        assert_eq!(
            editor.binding,
            if cfg!(target_os = "macos") {
                "secondary-shift-g"
            } else {
                "secondary-g"
            }
        );
        assert!(
            editor
                .error
                .as_deref()
                .is_some_and(|error| error.contains("Go to folder"))
        );
    });
    window.simulate_keystrokes("escape");
    window.run_until_parked();
    view.update(window, |view, _| {
        assert!(view.settings_ui.shortcut_editor.is_none())
    });
    window.simulate_keystrokes(go_to_folder);
    window.run_until_parked();
    view.update(window, |view, _| {
        assert!(view.navigation_ui.go_to_folder.is_some())
    });
    remove_fixture(&directory);
}

fn menu_fixture(
    cx: &mut TestAppContext,
    open_window: impl Fn(&mut App) -> Option<gpui::WindowHandle<DirectoryWindow>> + 'static,
) -> (
    PathBuf,
    PathBuf,
    NativeServices,
    Entity<DirectoryWindow>,
    &mut gpui::VisualTestContext,
) {
    let directory = fixture_dir();
    let folder = directory.join("folder");
    fs::create_dir(&folder).unwrap();
    let services = NativeServices::new(ResourcePaths::test(&directory));
    let menu_services = services.clone();
    cx.update(|cx| install_app_menus(cx, menu_services, open_window));
    let window_services = services.clone();
    let (view, window) = cx.add_window_view(|window, cx| {
        let view = DirectoryWindow::new(directory.clone(), window_services, cx);
        view.install_shortcut_bindings(cx);
        window.focus(&view.focus_handle, cx);
        view
    });
    window.simulate_resize(gpui::size(px(800.0), px(600.0)));
    window.update(|window, _| window.activate_window());
    let mut entry = absolute_entry(folder.clone());
    entry.is_dir = true;
    view.update(window, |view, cx| {
        view.browser.replace_entries(vec![entry]);
        view.browser.select(folder.clone());
        cx.notify();
    });
    window.run_until_parked();
    (directory, folder, services, view, window)
}

#[gpui::test]
fn menu_commands_run_in_the_active_window(cx: &mut TestAppContext) {
    let (directory, _folder, _services, view, window) = menu_fixture(cx, |_| None);
    window.dispatch_action(crate::app_menu::RunCommand(CommandId::GoHome));
    window.run_until_parked();
    view.update(window, |view, _| {
        assert_eq!(Some(view.browser.path().to_path_buf()), dirs::home_dir());
    });
    #[cfg(target_os = "macos")]
    {
        // Finder's Go-menu chords reach the same command path.
        window.simulate_keystrokes("cmd-shift-d");
        window.run_until_parked();
        view.update(window, |view, _| {
            assert_eq!(Some(view.browser.path().to_path_buf()), dirs::desktop_dir());
        });
    }
    window.dispatch_action(crate::app_menu::RunCommand(CommandId::ToggleSidebar));
    window.run_until_parked();
    view.update(window, |view, _| assert!(view.layout.sidebar_collapsed));
    window.dispatch_action(crate::app_menu::RunCommand(CommandId::About));
    window.run_until_parked();
    view.update(window, |view, _| {
        assert!(view.settings_ui.panel_open);
        assert_eq!(view.settings_ui.tab, SettingsTab::About);
        // Menu commands are not command-palette history.
        assert!(view.settings.recent_commands.is_empty());
    });
    remove_fixture(&directory);
}

#[gpui::test]
fn edit_menu_acts_on_a_focused_text_field_before_the_selection(cx: &mut TestAppContext) {
    let (directory, folder, _services, view, window) = menu_fixture(cx, |_| None);
    window.dispatch_action(crate::app_menu::MenuCopy);
    window.run_until_parked();
    view.update(window, |view, _| {
        let clipboard = view.clipboard.state.as_ref().expect("files copied");
        assert_eq!(clipboard.paths, vec![folder.clone()]);
    });

    view.update(window, |view, cx| {
        view.clipboard.state = None;
        view.prompt_rename_selected(cx);
    });
    window.run_until_parked();
    window.dispatch_action(crate::app_menu::MenuSelectAll);
    window.dispatch_action(crate::app_menu::MenuCopy);
    window.run_until_parked();
    view.update(window, |view, _| assert!(view.clipboard.state.is_none()));
    assert_eq!(
        window
            .update(|_, cx| cx.read_from_clipboard())
            .and_then(|item| item.text())
            .as_deref(),
        Some("folder")
    );
    remove_fixture(&directory);
}

#[gpui::test]
fn menu_bar_tracks_the_active_window_and_shortcut_changes(cx: &mut TestAppContext) {
    let (directory, _folder, _services, view, window) = menu_fixture(cx, |_| None);
    let state = window.update(|_, cx| crate::app_menu::current_menu_state(cx).unwrap());
    assert!(!state.show_hidden);
    assert_eq!(state.view_mode, Some(ViewMode::List));

    view.update(window, |view, cx| {
        view.toggle_hidden(cx);
        view.set_view_mode(ViewMode::Grid, cx);
    });
    window.run_until_parked();
    let state = window.update(|_, cx| crate::app_menu::current_menu_state(cx).unwrap());
    assert!(state.show_hidden);
    assert_eq!(state.view_mode, Some(ViewMode::Grid));

    view.update(window, |view, cx| {
        view.settings
            .shortcut_bindings
            .insert("nav-back".to_string(), "secondary-alt-j".to_string());
        view.install_shortcut_bindings(cx);
        cx.notify();
    });
    window.run_until_parked();
    let state = window.update(|_, cx| crate::app_menu::current_menu_state(cx).unwrap());
    assert_eq!(
        state.shortcut_overrides.get("nav-back").map(String::as_str),
        Some("secondary-alt-j")
    );
    remove_fixture(&directory);
}

#[gpui::test]
fn quit_waits_for_active_file_operations_like_closing_the_last_window(cx: &mut TestAppContext) {
    let (directory, _folder, services, view, window) = menu_fixture(cx, |_| None);
    let destination = directory.join("destination");
    fs::create_dir(&destination).unwrap();
    let sources = (0..500)
        .map(|index| {
            let path = directory.join(format!("source-{index:03}.txt"));
            fs::write(&path, vec![b'x'; 4096]).unwrap();
            path
        })
        .collect();
    let job_id = services
        .mutations
        .start_file_operation(FileOperationRequest {
            kind: FileOperationKind::Copy,
            sources,
            destination: Some(destination),
            conflict_policy: ConflictPolicy::Error,
        })
        .unwrap();
    window.dispatch_action(crate::app_menu::Quit);
    window.run_until_parked();
    view.update(window, |view, cx| {
        assert!(view.mutation.exit_waiting);
        view.keep_app_open(cx);
    });
    services.mutations.cancel_file_operation(&job_id);
    let poll_deadline = Instant::now() + POLL_TIMEOUT;
    while Instant::now() < poll_deadline {
        if services.mutations.active_count() == 0 {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    remove_fixture(&directory);
}

#[gpui::test]
fn quit_without_windows_reopens_one_only_when_work_is_pending(cx: &mut TestAppContext) {
    let directory = fixture_dir();
    let services = NativeServices::new(ResourcePaths::test(&directory));
    let reopened = Rc::new(Cell::new(0));
    let counter = reopened.clone();
    let menu_services = services.clone();
    cx.update(|cx| {
        install_app_menus(cx, menu_services, move |_| {
            counter.set(counter.get() + 1);
            None
        })
    });
    // The clean-quit check runs on a native worker thread.
    cx.executor().allow_parking();
    cx.update(|cx| cx.dispatch_action(&crate::app_menu::Quit));
    for _ in 0..20 {
        cx.run_until_parked();
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(reopened.get(), 0, "a clean quit needs no window");

    let destination = directory.join("destination");
    fs::create_dir(&destination).unwrap();
    let sources = (0..500)
        .map(|index| {
            let path = directory.join(format!("source-{index:03}.txt"));
            fs::write(&path, vec![b'x'; 4096]).unwrap();
            path
        })
        .collect();
    let job_id = services
        .mutations
        .start_file_operation(FileOperationRequest {
            kind: FileOperationKind::Copy,
            sources,
            destination: Some(destination),
            conflict_policy: ConflictPolicy::Error,
        })
        .unwrap();
    cx.update(|cx| cx.dispatch_action(&crate::app_menu::Quit));
    cx.run_until_parked();
    assert_eq!(
        reopened.get(),
        1,
        "pending work reopens a window to explain"
    );
    services.mutations.cancel_file_operation(&job_id);
    let poll_deadline = Instant::now() + POLL_TIMEOUT;
    while Instant::now() < poll_deadline {
        if services.mutations.active_count() == 0 {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    remove_fixture(&directory);
}
