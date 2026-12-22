use super::*;

#[gpui::test]
fn native_website_link_prompt_collects_name_and_validated_url(cx: &mut TestAppContext) {
    let directory = fixture_dir();
    let services = NativeServices::new(explorie_native_services::ResourcePaths::test(&directory));
    let (view, cx) =
        cx.add_window_view(|_, cx| DirectoryWindow::new(directory.clone(), services, cx));

    view.update(cx, |view, cx| {
        view.prompt_new_website_link(cx);
        view.mutation.prompt.as_mut().unwrap().input = "OpenAI".to_string();
        view.submit_mutation_prompt(cx);
        assert!(matches!(
            view.mutation.prompt.as_ref().map(|prompt| &prompt.kind),
            Some(MutationPromptKind::NewWebsiteLinkUrl { .. })
        ));
        view.mutation.prompt.as_mut().unwrap().input = "https://openai.com".to_string();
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
        fs::read_to_string(directory.join("OpenAI.url")).unwrap(),
        "[InternetShortcut]\nURL=https://openai.com\n"
    );
    view.update(cx, |view, _| {
        assert!(view.mutation.prompt.is_none());
        assert!(view.undo_ledger.can_undo(SystemTime::now()));
    });
    remove_fixture(&directory);
}

#[gpui::test]
fn go_to_folder_restores_shortcut_autocomplete_validation_recent_and_modal_geometry(
    cx: &mut TestAppContext,
) {
    let directory = fixture_dir();
    let documents = directory.join("Documents");
    let downloads = directory.join("Downloads");
    fs::create_dir(&documents).unwrap();
    fs::create_dir(&downloads).unwrap();
    fs::write(directory.join("doc.txt"), "not a directory").unwrap();
    let services = NativeServices::new(ResourcePaths::test(&directory));
    let (view, window) = cx.add_window_view(|window, cx| {
        let view = DirectoryWindow::new(directory.clone(), services, cx);
        view.install_shortcut_bindings(cx);
        window.focus(&view.focus_handle, cx);
        view
    });
    window.simulate_resize(gpui::size(px(800.0), px(600.0)));
    window.run_until_parked();

    window.simulate_keystrokes(if cfg!(target_os = "macos") {
        "cmd-shift-g"
    } else {
        "ctrl-g"
    });
    window.run_until_parked();
    let backdrop = window.debug_bounds("go-to-folder-backdrop").unwrap();
    let dialog = window.debug_bounds("go-to-folder-dialog").unwrap();
    assert_eq!(f32::from(backdrop.size.width), 800.0);
    assert_eq!(f32::from(backdrop.size.height), 600.0);
    assert_eq!(f32::from(dialog.size.width), 560.0);
    assert_eq!(dialog.top(), px(90.0));
    assert_eq!(dialog.center().x, backdrop.center().x);

    for key in ["d", "o", "c"] {
        window.simulate_keystrokes(key);
    }
    window.executor().advance_clock(Duration::from_millis(150));
    let poll_deadline = Instant::now() + POLL_TIMEOUT;
    while Instant::now() < poll_deadline {
        window.run_until_parked();
        let ready = view.update(window, |view, _| {
            view.navigation_ui
                .go_to_folder
                .as_ref()
                .is_some_and(|state| !state.suggestions.is_empty())
        });
        if ready {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    view.update(window, |view, _| {
        let state = view.navigation_ui.go_to_folder.as_ref().unwrap();
        assert_eq!(state.input, "doc");
        assert_eq!(state.suggestions.len(), 1);
        assert_eq!(state.suggestions[0].path, documents);
    });
    assert!(window.debug_bounds("go-to-folder-suggestion-0").is_some());

    window.simulate_keystrokes("down enter");
    view.update(window, |view, _| {
        let state = view.navigation_ui.go_to_folder.as_ref().unwrap();
        assert_eq!(state.input, documents.display().to_string());
        assert!(state.suggestions.is_empty());
    });
    window.simulate_keystrokes("enter");
    let poll_deadline = Instant::now() + POLL_TIMEOUT;
    while Instant::now() < poll_deadline {
        window.run_until_parked();
        if view.update(window, |view, _| view.navigation_ui.go_to_folder.is_none()) {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    window.run_until_parked();
    view.update(window, |view, _| {
        assert!(view.navigation_ui.go_to_folder.is_none());
        assert_eq!(view.browser.path(), documents);
        assert_eq!(
            view.browser.go_to_folder_recents(),
            std::slice::from_ref(&documents)
        );
    });

    view.update(window, |view, cx| view.open_go_to_folder(cx));
    view.update(window, |view, cx| {
        let state = view.navigation_ui.go_to_folder.as_mut().unwrap();
        state.input = directory.join("missing").display().to_string();
        state.replace_on_type = false;
        view.submit_go_to_folder(cx);
    });
    let poll_deadline = Instant::now() + POLL_TIMEOUT;
    while Instant::now() < poll_deadline {
        window.run_until_parked();
        let ready = view.update(window, |view, _| {
            view.navigation_ui
                .go_to_folder
                .as_ref()
                .and_then(|state| state.error.as_ref())
                .is_some()
        });
        if ready {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    view.update(window, |view, _| {
        assert_eq!(
            view.navigation_ui
                .go_to_folder
                .as_ref()
                .unwrap()
                .error
                .as_deref(),
            Some("Path does not exist")
        );
        assert_eq!(view.browser.path(), documents);
    });
    assert!(window.debug_bounds("go-to-folder-error").is_some());

    view.update(window, |view, cx| {
        let state = view.navigation_ui.go_to_folder.as_mut().unwrap();
        state.input.clear();
        state.error = None;
        view.schedule_go_to_folder_suggestions(cx);
    });
    window.run_until_parked();
    let recent = window
        .debug_bounds("go-to-folder-suggestion-0")
        .unwrap()
        .center();
    window.simulate_click(recent, gpui::Modifiers::default());
    view.update(window, |view, _| {
        assert_eq!(
            view.navigation_ui.go_to_folder.as_ref().unwrap().input,
            documents.display().to_string()
        );
    });

    window.simulate_click(gpui::point(px(2.0), px(2.0)), gpui::Modifiers::default());
    window.run_until_parked();
    assert!(window.debug_bounds("go-to-folder-backdrop").is_none());
    remove_fixture(&directory);
}

#[gpui::test]
fn mutation_prompts_match_legacy_modal_geometry_and_keep_validation_local(cx: &mut TestAppContext) {
    let directory = fixture_dir();
    let source = directory.join("alpha.txt");
    fs::write(&source, "alpha").unwrap();
    let services = NativeServices::new(ResourcePaths::test(&directory));
    let (view, window) = cx.add_window_view(|window, cx| {
        let view = DirectoryWindow::new(directory.clone(), services, cx);
        window.focus(&view.focus_handle, cx);
        view
    });
    window.simulate_resize(gpui::size(px(800.0), px(600.0)));
    window.run_until_parked();

    view.update(window, |view, cx| view.prompt_new_folder(cx));
    window.run_until_parked();
    let backdrop = window.debug_bounds("mutation-prompt-backdrop").unwrap();
    let text_dialog = window.debug_bounds("mutation-prompt-dialog").unwrap();
    assert_eq!(f32::from(backdrop.size.width), 800.0);
    assert_eq!(f32::from(backdrop.size.height), 600.0);
    assert_eq!(f32::from(text_dialog.size.width), 360.0);
    assert_eq!(text_dialog.center().x, backdrop.center().x);
    assert!((f32::from(text_dialog.center().y) - f32::from(backdrop.center().y)).abs() <= 0.5);
    window.simulate_keystrokes("enter");
    window.run_until_parked();
    assert!(window.debug_bounds("mutation-prompt-error").is_some());
    let cancel = window
        .debug_bounds("mutation-prompt-cancel")
        .unwrap()
        .center();
    window.simulate_click(cancel, gpui::Modifiers::default());
    window.run_until_parked();
    assert!(window.debug_bounds("mutation-prompt-backdrop").is_none());

    view.update(window, |view, cx| {
        view.browser
            .replace_entries(vec![absolute_entry(source.clone())]);
        view.browser.select(source.clone());
        view.prompt_create_archive(cx);
    });
    window.run_until_parked();
    let archive_dialog = window.debug_bounds("mutation-prompt-dialog").unwrap();
    let archive_header = window.debug_bounds("mutation-prompt-header").unwrap();
    let archive_footer = window.debug_bounds("mutation-prompt-footer").unwrap();
    assert_eq!(f32::from(archive_dialog.size.width), 500.0);
    assert_eq!(archive_dialog.center().x, backdrop.center().x);
    assert_eq!(f32::from(archive_header.size.height), 54.0);
    assert_eq!(f32::from(archive_footer.size.height), 50.0);
    assert_eq!(
        f32::from(window.debug_bounds("operation-panel").unwrap().size.height),
        0.0,
        "archive options belong inside the modal rather than the operation footer"
    );
    let format = window.debug_bounds("archive-format").unwrap().center();
    window.simulate_click(format, gpui::Modifiers::default());
    view.update(window, |view, cx| {
        assert!(matches!(
            view.mutation.prompt.as_ref().map(|prompt| &prompt.kind),
            Some(MutationPromptKind::ArchiveName {
                format: ArchiveFormat::SevenZ,
                compression_level: CompressionLevel::None,
                ..
            })
        ));
        view.cancel_mutation_prompt(cx);
    });

    view.update(window, |view, cx| view.prompt_permanent_delete_selected(cx));
    window.run_until_parked();
    let destructive_dialog = window.debug_bounds("mutation-prompt-dialog").unwrap();
    assert_eq!(f32::from(destructive_dialog.size.width), 540.0);
    assert_eq!(destructive_dialog.center().x, backdrop.center().x);
    assert!(window.debug_bounds("mutation-prompt-items").is_some());
    window.simulate_keystrokes("enter");
    window.run_until_parked();
    assert!(window.debug_bounds("mutation-prompt-error").is_some());
    view.update(window, |view, cx| {
        view.cancel_mutation_prompt(cx);
        view.dismiss_toast(cx);
        view.show_toast("Native operation completed", ToastKind::Success, cx);
    });
    window.run_until_parked();
    let toast = window.debug_bounds("native-toast").unwrap();
    assert!(f32::from(toast.size.width) >= 280.0);
    assert!(f32::from(toast.size.width) <= 400.0);
    assert_eq!(toast.right(), px(784.0));
    assert_eq!(toast.top(), px(48.0));
    remove_fixture(&directory);
}

#[gpui::test]
fn control_surfaces_match_legacy_modal_geometry(cx: &mut TestAppContext) {
    let (view, window) = cx.add_window_view(|window, cx| {
        let view = DirectoryWindow::new(PathBuf::from("sample"), NativeServices::default(), cx);
        window.focus(&view.focus_handle, cx);
        view
    });
    window.simulate_resize(gpui::size(px(800.0), px(600.0)));
    window.run_until_parked();

    view.update(window, |view, cx| {
        view.open_control_surface(ControlSurface::CommandPalette, cx)
    });
    window.run_until_parked();
    let backdrop = window.debug_bounds("control-surface-backdrop").unwrap();
    let command_palette = window.debug_bounds("command-palette").unwrap();
    assert_eq!(f32::from(backdrop.size.width), 800.0);
    assert_eq!(f32::from(backdrop.size.height), 600.0);
    assert_eq!(f32::from(command_palette.size.width), 560.0);
    assert_eq!(command_palette.center().x, backdrop.center().x);
    assert_eq!(command_palette.top(), px(90.0));

    view.update(window, |view, cx| {
        view.open_control_surface(ControlSurface::Workspaces, cx)
    });
    window.run_until_parked();
    let workspace_manager = window.debug_bounds("workspace-manager").unwrap();
    assert_eq!(f32::from(workspace_manager.size.width), 500.0);
    assert_eq!(workspace_manager.center().x, backdrop.center().x);
    assert!(
        (f32::from(workspace_manager.center().y) - f32::from(backdrop.center().y)).abs() <= 0.5
    );

    view.update(window, |view, cx| {
        let first = PathBuf::from("sample/one.txt");
        let second = PathBuf::from("sample/two.txt");
        view.browser.replace_entries(vec![
            absolute_entry(first.clone()),
            absolute_entry(second.clone()),
        ]);
        view.browser.select(first);
        view.browser.toggle_selection(second);
        view.prompt_rename_selected(cx);
    });
    window.run_until_parked();
    let batch_rename = window.debug_bounds("batch-rename-manager").unwrap();
    assert_eq!(f32::from(batch_rename.size.width), 600.0);
    assert_eq!(batch_rename.center().x, backdrop.center().x);
    assert!((f32::from(batch_rename.center().y) - f32::from(backdrop.center().y)).abs() <= 0.5);
}

#[gpui::test]
fn command_palette_filters_executes_and_persists_recent_commands(cx: &mut TestAppContext) {
    let directory = fixture_dir();
    let resources = explorie_native_services::ResourcePaths::test(&directory);
    let services = NativeServices::new(resources.clone());
    let window = cx.update(|cx| {
        cx.bind_keys([
            KeyBinding::new("ctrl-shift-p", OpenCommandPalette, Some("browser")),
            KeyBinding::new("ctrl-shift-w", ToggleWorkspaceManager, Some("browser")),
            KeyBinding::new("shift-/", ToggleShortcutsOverlay, Some("browser")),
            KeyBinding::new("escape", ClearSelection, Some("browser")),
        ]);
        cx.open_window(Default::default(), |window, cx| {
            let view =
                cx.new(|cx| DirectoryWindow::restore(directory.clone(), false, services, cx));
            window.focus(&view.focus_handle(cx), cx);
            view
        })
        .unwrap()
    });

    cx.dispatch_keystroke(*window, Keystroke::parse("ctrl-shift-p").unwrap());
    for character in ["l", "i", "g", "h", "t"] {
        cx.dispatch_keystroke(
            *window,
            Keystroke::parse(character).unwrap().with_simulated_ime(),
        );
    }
    window
        .update(cx, |view, _, _| {
            assert_eq!(view.overlay.surface, ControlSurface::CommandPalette);
            assert_eq!(view.overlay.query, "light");
            assert_eq!(view.visible_commands()[0].id, CommandId::ThemeLight);
            assert!(
                view.visible_commands()
                    .iter()
                    .any(|command| command.id == CommandId::ClearHistory)
            );
        })
        .unwrap();

    cx.dispatch_keystroke(*window, Keystroke::parse("enter").unwrap());
    window
        .update(cx, |view, _, _| {
            assert_eq!(view.overlay.surface, ControlSurface::Closed);
            assert_eq!(view.settings.appearance.theme, ThemeMode::Light);
            assert_eq!(
                view.settings.recent_commands.first().map(String::as_str),
                Some("settings-theme-light")
            );
            view.settings_store.as_ref().unwrap().flush();
        })
        .unwrap();

    let persisted: AppSettings =
        serde_json::from_slice(&fs::read(resources.config_dir.join("settings-v1.json")).unwrap())
            .unwrap();
    assert_eq!(
        persisted.recent_commands.first().map(String::as_str),
        Some("settings-theme-light")
    );
    cx.dispatch_keystroke(*window, Keystroke::parse("shift-/").unwrap());
    window
        .update(cx, |view, _, _| {
            assert_eq!(view.overlay.surface, ControlSurface::Shortcuts)
        })
        .unwrap();
    cx.dispatch_keystroke(*window, Keystroke::parse("escape").unwrap());
    window
        .update(cx, |view, _, _| {
            assert_eq!(view.overlay.surface, ControlSurface::Closed)
        })
        .unwrap();
    remove_fixture(&directory);
}

#[gpui::test]
fn shortcuts_diagnostics_recovery_and_toast_render_as_native_surfaces(cx: &mut TestAppContext) {
    let directory = fixture_dir();
    let services = NativeServices::new(explorie_native_services::ResourcePaths::test(&directory));
    let (view, cx) =
        cx.add_window_view(|_, cx| DirectoryWindow::new(directory.clone(), services, cx));

    view.update(cx, |view, cx| {
        view.record_error("Disabled collection", "must not be collected");
        assert_eq!(view.error_reports.len(), 0);
        view.open_control_surface(ControlSurface::Shortcuts, cx);
        view.overlay.query = "copy".to_string();
    });
    cx.draw(
        gpui::point(px(0.0), px(0.0)),
        gpui::size(px(800.0), px(600.0)),
        |_, _| view.clone().into_element(),
    );

    view.update(cx, |view, cx| {
        view.open_control_surface(ControlSurface::Diagnostics, cx);
        view.copy_diagnostics(cx);
        assert!(view.toasts.current.is_some());
        view.announce_unclean_recovery(cx);
        assert!(view.recovery.notice);
    });
    cx.draw(
        gpui::point(px(0.0), px(0.0)),
        gpui::size(px(800.0), px(600.0)),
        |_, _| view.clone().into_element(),
    );
    assert_eq!(
        recovery_session_context(1, &directory),
        format!(
            "1 tab • Last: {} • Restored from the last atomic snapshot",
            path_label(&directory)
        )
    );
    assert_eq!(
        recovery_session_context(2, &directory),
        format!(
            "2 tabs • Last: {} • Restored from the last atomic snapshot",
            path_label(&directory)
        )
    );
    let notice = cx.debug_bounds("recovery-notice").unwrap();
    let context = cx.debug_bounds("recovery-session-context").unwrap();
    assert!(context.left() >= notice.left());
    assert!(context.right() <= notice.right());
    assert!(context.top() >= notice.top());
    assert!(context.bottom() <= notice.bottom());
    let diagnostics = cx
        .read_from_clipboard()
        .and_then(|item| item.text())
        .expect("diagnostics clipboard text");
    assert!(diagnostics.contains("\"runtime\": \"gpui\""));
    assert!(diagnostics.contains("\"pathValues\": \"omitted\""));
    assert!(!diagnostics.contains(&directory.display().to_string()));

    view.update(cx, |view, cx| {
        view.dismiss_recovery(cx);
        view.dismiss_toast(cx);
        view.close_control_surface(cx);
        assert!(!view.recovery.notice);
        assert!(view.toasts.current.is_none());
        assert_eq!(view.overlay.surface, ControlSurface::Closed);
    });
    remove_fixture(&directory);
}

#[gpui::test]
fn invalid_website_url_returns_to_the_native_prompt(cx: &mut TestAppContext) {
    let directory = fixture_dir();
    let services = NativeServices::new(explorie_native_services::ResourcePaths::test(&directory));
    let (view, cx) =
        cx.add_window_view(|_, cx| DirectoryWindow::new(directory.clone(), services, cx));

    view.update(cx, |view, cx| {
        view.prompt_new_website_link(cx);
        view.mutation.prompt.as_mut().unwrap().input = "Unsafe".to_string();
        view.submit_mutation_prompt(cx);
        view.mutation.prompt.as_mut().unwrap().input = "javascript:alert(1)".to_string();
        view.submit_mutation_prompt(cx);
    });
    let poll_deadline = Instant::now() + POLL_TIMEOUT;
    while Instant::now() < poll_deadline {
        cx.run_until_parked();
        if view.read_with(cx, |view, _| !view.mutation.in_progress) {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }

    assert!(!directory.join("Unsafe.url").exists());
    view.update(cx, |view, _| {
        assert!(matches!(
            view.mutation.prompt.as_ref().map(|prompt| &prompt.kind),
            Some(MutationPromptKind::NewWebsiteLinkUrl { .. })
        ));
        assert!(
            view.status_message
                .as_deref()
                .is_some_and(|message| message.contains("http or https"))
        );
    });
    remove_fixture(&directory);
}

#[gpui::test]
fn smart_folder_and_batch_rename_drafts_count_only_once_changed(cx: &mut TestAppContext) {
    let root = fixture_dir();
    let services = NativeServices::new(ResourcePaths::test(&root));
    let (view, window) =
        cx.add_window_view(|_, cx| DirectoryWindow::new(root.clone(), services, cx));
    window.run_until_parked();
    view.update(window, |view, cx| {
        view.open_smart_folder_editor(None, cx);
        assert!(view.smart_folder_editor.is_some());
        assert!(!view.has_control_draft(), "untouched smart folder");
        view.update_smart_folder_query("Reports".to_string(), cx);
        assert!(view.has_control_draft(), "renamed smart folder");
        view.close_control_surface_unchecked(cx);

        view.batch_rename = Some(BatchRenameEditor::new(&[]));
        assert!(!view.has_control_draft(), "untouched batch rename");
        view.batch_rename
            .as_mut()
            .unwrap()
            .set_active_value("draft".to_string());
        assert!(view.has_control_draft(), "edited batch rename");
    });
    remove_fixture(&root);
}

#[gpui::test]
fn native_batch_rename_renders_commits_and_round_trips_undo_redo(cx: &mut TestAppContext) {
    let root = fixture_dir();
    let first = root.join("alpha.txt");
    let second = root.join("beta.txt");
    fs::write(&first, "alpha").unwrap();
    fs::write(&second, "beta").unwrap();
    let services = NativeServices::new(ResourcePaths::test(&root));
    let (view, cx) = cx.add_window_view(|_, cx| DirectoryWindow::new(root.clone(), services, cx));

    view.update(cx, |view, cx| {
        view.browser.replace_entries(vec![
            absolute_entry(first.clone()),
            absolute_entry(second.clone()),
        ]);
        view.browser.select(first.clone());
        view.browser.toggle_selection(second.clone());
        view.prompt_rename_selected(cx);
        assert_eq!(view.overlay.surface, ControlSurface::BatchRename);
        view.set_batch_rename_mode(BatchRenameMode::Number, cx);
        if let Some(editor) = &mut view.batch_rename {
            editor.number_digits = 1;
            editor.position = batch_rename::InsertPosition::Prefix;
        }
    });
    cx.draw(
        gpui::point(px(0.0), px(0.0)),
        gpui::size(px(900.0), px(650.0)),
        |_, _| view.clone().into_element(),
    );
    view.update(cx, |view, cx| view.apply_batch_rename(cx));
    wait_for_view(&view, cx, "the batch rename", |view| {
        !view.mutation.in_progress
    });
    assert_eq!(
        fs::read_to_string(root.join("1_alpha.txt")).unwrap(),
        "alpha"
    );
    assert_eq!(fs::read_to_string(root.join("2_beta.txt")).unwrap(), "beta");
    view.update(cx, |view, cx| {
        assert_eq!(view.overlay.surface, ControlSurface::Closed);
        assert!(view.undo_ledger.can_undo(SystemTime::now()));
        view.undo(cx);
    });
    wait_for_view(&view, cx, "the undo", |view| {
        !view.undo_ledger.is_processing()
    });
    assert_eq!(fs::read_to_string(&first).unwrap(), "alpha");
    assert_eq!(fs::read_to_string(&second).unwrap(), "beta");
    view.update(cx, |view, cx| view.redo(cx));
    wait_for_view(&view, cx, "the redo", |view| {
        !view.undo_ledger.is_processing()
    });
    assert_eq!(
        fs::read_to_string(root.join("1_alpha.txt")).unwrap(),
        "alpha"
    );
    assert_eq!(fs::read_to_string(root.join("2_beta.txt")).unwrap(), "beta");
    remove_fixture(&root);
}

#[gpui::test]
fn f2_opens_batch_rename_for_multiple_selected_items(cx: &mut TestAppContext) {
    let first = PathBuf::from("sample/one.txt");
    let second = PathBuf::from("sample/two.txt");
    let window = cx.update(|cx| {
        cx.bind_keys([KeyBinding::new("f2", RenameSelected, Some("browser"))]);
        cx.open_window(Default::default(), |window, cx| {
            let view = cx.new(|cx| {
                let mut view =
                    DirectoryWindow::new(PathBuf::from("sample"), NativeServices::default(), cx);
                view.browser.replace_entries(vec![
                    absolute_entry(first.clone()),
                    absolute_entry(second.clone()),
                ]);
                view.browser.select(first.clone());
                view.browser.toggle_selection(second.clone());
                view
            });
            window.focus(&view.focus_handle(cx), cx);
            view
        })
        .unwrap()
    });

    cx.dispatch_keystroke(*window, Keystroke::parse("f2").unwrap());
    window
        .update(cx, |view, _, _| {
            assert_eq!(view.overlay.surface, ControlSurface::BatchRename);
            assert_eq!(view.batch_rename.as_ref().unwrap().sources.len(), 2);
        })
        .unwrap();
}

#[gpui::test]
fn extraction_prompt_suggests_a_free_folder_and_refuses_existing_ones(cx: &mut TestAppContext) {
    let directory = fixture_dir();
    let source = directory.join("source.txt");
    fs::write(&source, "archive proof").unwrap();
    let archive = directory.join("bundle.zip");
    explorie_core::archive::create_zip_archive(&[source], &archive, CompressionLevel::Normal)
        .unwrap();
    fs::create_dir(directory.join("bundle")).unwrap();
    fs::write(directory.join("bundle/source.txt"), "keep").unwrap();
    fs::create_dir(directory.join("bundle 2")).unwrap();
    let services = NativeServices::new(explorie_native_services::ResourcePaths::test(&directory));
    let (view, cx) =
        cx.add_window_view(|_, cx| DirectoryWindow::new(directory.clone(), services, cx));
    let taken = |name: &str| format!("A folder named \u{201c}{name}\u{201d} already exists");

    view.update(cx, |view, cx| {
        view.prompt_extract_archive_path(archive.clone(), cx);
        assert_eq!(view.mutation.prompt.as_ref().unwrap().input, "bundle 3");
        view.mutation.prompt.as_mut().unwrap().input = "bundle".to_string();
        view.submit_mutation_prompt(cx);
        let prompt = view.mutation.prompt.as_ref().expect("prompt stays open");
        assert!(matches!(
            prompt.kind,
            MutationPromptKind::ExtractDirectory { .. }
        ));
        assert_eq!(prompt.error, Some(taken("bundle")));

        // A folder that appears after the name was accepted is refused too.
        view.mutation.prompt.as_mut().unwrap().input = "bundle 3".to_string();
        view.submit_mutation_prompt(cx);
        assert!(matches!(
            view.mutation.prompt.as_ref().map(|prompt| &prompt.kind),
            Some(MutationPromptKind::ExtractPassword { .. })
        ));
        fs::create_dir(directory.join("bundle 3")).unwrap();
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
    view.update(cx, |view, _| {
        let prompt = view.mutation.prompt.as_ref().expect("prompt reopened");
        assert!(matches!(
            prompt.kind,
            MutationPromptKind::ExtractDirectory { .. }
        ));
        assert_eq!(prompt.error, Some(taken("bundle 3")));
    });
    assert_eq!(fs::read_dir(directory.join("bundle 3")).unwrap().count(), 0);
    assert_eq!(
        fs::read_to_string(directory.join("bundle/source.txt")).unwrap(),
        "keep"
    );
    remove_fixture(&directory);
}

#[gpui::test]
fn submitting_an_unchanged_name_closes_the_rename_prompt(cx: &mut TestAppContext) {
    let directory = fixture_dir();
    let source = directory.join("notes.txt");
    fs::write(&source, "keep").unwrap();
    let services = NativeServices::new(explorie_native_services::ResourcePaths::test(&directory));
    let (view, cx) =
        cx.add_window_view(|_, cx| DirectoryWindow::new(directory.clone(), services, cx));

    view.update(cx, |view, cx| {
        view.prompt_rename_path(source.clone(), cx);
        view.submit_mutation_prompt(cx);
        assert!(view.mutation.prompt.is_none());
        assert!(!view.mutation.in_progress);
        assert!(!view.undo_ledger.can_undo(SystemTime::now()));
    });
    assert_eq!(fs::read_to_string(&source).unwrap(), "keep");
    assert!(
        !directory
            .join(explorie_core::numbered_name(
                std::ffi::OsStr::new("notes.txt"),
                2,
                true
            ))
            .exists()
    );
    remove_fixture(&directory);
}
