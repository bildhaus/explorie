use super::*;

#[test]
fn desktop_windows_use_platform_appropriate_native_chrome() {
    let options = desktop_window_options(Bounds::default());
    let titlebar = options.titlebar.expect("desktop titlebar options");
    assert_eq!(titlebar.title.as_deref(), Some(APP_NAME));
    assert_eq!(
        titlebar.appears_transparent,
        cfg!(any(windows, target_os = "macos"))
    );
    assert_eq!(
        titlebar.traffic_light_position,
        if cfg!(target_os = "macos") {
            Some(point(px(9.0), px(9.0)))
        } else {
            None
        }
    );
}

#[test]
fn containing_location_uses_the_most_specific_ancestor() {
    let locations = vec![
        ("Home".to_string(), PathBuf::from("root"), "home"),
        (
            "Documents".to_string(),
            PathBuf::from("root/Documents"),
            "file",
        ),
        (
            "Downloads".to_string(),
            PathBuf::from("root/Downloads"),
            "download",
        ),
    ];

    assert_eq!(
        most_specific_location_index(Path::new("root/Documents/projects/explorie"), &locations,),
        Some(1)
    );
    assert_eq!(
        most_specific_location_index(Path::new("elsewhere"), &locations),
        None
    );
}

#[test]
fn startup_disk_does_not_claim_unlisted_macos_volumes() {
    let locations = vec![
        ("Home".to_string(), PathBuf::from("/Users/me"), "home"),
        ("Macintosh HD".to_string(), PathBuf::from("/"), "drive"),
        (
            "Backup".to_string(),
            PathBuf::from("/Volumes/Backup"),
            "drive",
        ),
    ];

    assert_eq!(
        most_specific_location_index(Path::new("/Users/me/Documents"), &locations),
        Some(0)
    );
    assert_eq!(
        most_specific_location_index(Path::new("/Library"), &locations),
        Some(1)
    );
    assert_eq!(
        most_specific_location_index(Path::new("/Volumes"), &locations),
        Some(1)
    );
    assert_eq!(
        most_specific_location_index(Path::new("/Volumes/Backup/2026"), &locations),
        Some(2)
    );
    // A remote drive that is not mounted, or a volume the list has not
    // caught up with, is not on the startup disk.
    assert_eq!(
        most_specific_location_index(Path::new("/Volumes/Test WebDAV/docs"), &locations),
        if cfg!(target_os = "macos") {
            None
        } else {
            Some(1)
        }
    );
}

#[test]
fn stepped_slider_fraction_spans_the_track_and_clamps_invalid_indexes() {
    assert_eq!(stepped_slider_fraction(0, 5), 0.0);
    assert_eq!(stepped_slider_fraction(2, 5), 0.5);
    assert_eq!(stepped_slider_fraction(4, 5), 1.0);
    assert_eq!(stepped_slider_fraction(20, 5), 1.0);
    assert_eq!(stepped_slider_fraction(0, 1), 0.0);
}

#[test]
fn syntax_highlights_ignore_ranges_before_the_rendered_line() {
    let document = TextPreviewDocument::new(TextPreview {
        text: "pub fn\nlet label".to_string(),
        truncated: false,
        language: Some("Rust".to_string()),
        encoding: "UTF-8".to_string(),
        wrapped: false,
        highlights: vec![explorie_native_services::TextHighlight {
            start: 0,
            end: 3,
            kind: TextHighlightKind::Keyword,
        }],
    });
    assert_eq!(document.line_syntax_spans(0).len(), 1);
    assert!(document.line_syntax_spans(1).is_empty());
}

#[test]
fn ui_scale_shortcuts_step_clamp_and_reset_to_the_default() {
    assert_eq!(stepped_f32(1.0, UI_SCALE_STEPS, 1), 1.1);
    assert_eq!(stepped_f32(1.0, UI_SCALE_STEPS, -1), 0.9);
    assert_eq!(stepped_f32(1.2, UI_SCALE_STEPS, 1), 1.25);
    assert_eq!(stepped_f32(1.2, UI_SCALE_STEPS, -1), 1.1);
    assert_eq!(stepped_f32(1.4, UI_SCALE_STEPS, 1), 1.4);
    assert_eq!(stepped_f32(0.9, UI_SCALE_STEPS, -1), 0.9);
    assert_eq!(AppearanceSettings::default().ui_scale, 1.0);
}

#[gpui::test]
fn ui_scale_shortcuts_dispatch_through_the_app_keymap(cx: &mut TestAppContext) {
    let directory = fixture_dir();
    let services = NativeServices::new(ResourcePaths::test(&directory));
    let window = cx.update(|cx| {
        cx.open_window(Default::default(), |window, cx| {
            let view = cx.new(|cx| {
                let view = DirectoryWindow::new(directory.clone(), services, cx);
                view.install_shortcut_bindings(cx);
                view
            });
            window.focus(&view.focus_handle(cx), cx);
            view
        })
        .unwrap()
    });

    cx.dispatch_keystroke(*window, secondary_keystroke("+"));
    window
        .update(cx, |view, _, _| {
            assert_eq!(view.settings.appearance.ui_scale, 1.1)
        })
        .unwrap();
    cx.dispatch_keystroke(*window, secondary_keystroke("-"));
    window
        .update(cx, |view, _, _| {
            assert_eq!(view.settings.appearance.ui_scale, 1.0)
        })
        .unwrap();
    cx.dispatch_keystroke(*window, secondary_keystroke("-"));
    cx.dispatch_keystroke(*window, secondary_keystroke("0"));
    window
        .update(cx, |view, _, _| {
            assert_eq!(view.settings.appearance.ui_scale, 1.0)
        })
        .unwrap();

    remove_fixture(&directory);
}

#[test]
fn default_font_resolves_to_the_platform_monospace_family() {
    assert_eq!(
        font_family(&AppSettings::default()),
        monospace_font_family()
    );
}

#[cfg(target_os = "macos")]
#[test]
fn macos_system_font_uses_gpui_platform_alias() {
    let mut settings = AppSettings::default();
    settings.appearance.font = FontChoice::System;
    assert_eq!(font_family(&settings), MACOS_SYSTEM_FONT_FAMILY);
}

#[test]
fn startup_path_uses_the_first_existing_directory_argument() {
    let directory = fixture_dir();
    let args = [
        OsString::from("explorie-gpui"),
        OsString::from("missing-directory"),
        directory.clone().into_os_string(),
    ];

    assert_eq!(parse_startup_path(args), Some(directory.clone()));
    remove_fixture(&directory);
}

#[test]
fn startup_path_rejects_files_and_missing_arguments() {
    let directory = fixture_dir();
    let file = directory.join("not-a-directory.txt");
    fs::write(&file, b"fixture").unwrap();
    let args = [
        OsString::from("explorie-gpui"),
        file.into_os_string(),
        OsString::from("missing-directory"),
    ];

    assert_eq!(parse_startup_path(args), None);
    remove_fixture(&directory);
}

#[test]
fn native_palette_matches_the_accepted_legacy_visual_tokens() {
    let mut settings = AppSettings::default();
    let dark = UiPalette::for_settings(&settings, WindowAppearance::Dark);
    assert_eq!(dark.window, rgb(0x0f0f0f));
    assert_eq!(dark.topbar, rgb(0x111111));
    assert_eq!(dark.panel, rgb(0x151515));
    assert_eq!(dark.surface, rgb(0x181818));
    assert_eq!(dark.control, rgb(0x1b1b1b));
    assert_eq!(dark.disabled, rgb(0x202020));
    assert_eq!(dark.border, rgb(0x252525));
    assert_eq!(dark.text, rgb(0xdddddd));
    assert_eq!(dark.muted, rgb(0xaaaaaa));
    assert_eq!(dark.tertiary, rgb(0x8a8a8a));
    assert_eq!(
        dark.hover,
        dark.window.blend(with_alpha(rgb(0xffffff), 0.045))
    );
    assert_eq!(dark.accent, rgb(0x7cc7ff));
    assert!(adaptive_hover(dark.control).r > dark.control.r);

    settings.appearance.theme = ThemeMode::Light;
    settings.appearance.accent = AccentColor::Pink;
    let light = UiPalette::for_settings(&settings, WindowAppearance::Dark);
    assert_eq!(light.window, rgb(0xf6f6f6));
    assert_eq!(light.topbar, rgb(0xf3f3f3));
    assert_eq!(light.panel, rgb(0xefefef));
    assert_eq!(light.surface, rgb(0xffffff));
    assert_eq!(light.control, rgb(0xe8e8e8));
    assert_eq!(light.disabled, rgb(0xe2e2e2));
    assert_eq!(light.border, rgb(0xd0d0d0));
    assert_eq!(light.text, rgb(0x222222));
    assert_eq!(light.muted, rgb(0x555555));
    assert_eq!(light.tertiary, rgb(0x707070));
    assert_eq!(
        light.hover,
        light.window.blend(with_alpha(rgb(0x000000), 0.045))
    );
    assert_eq!(light.accent, rgb(0xff8aa0));
    assert!(adaptive_hover(light.control).r < light.control.r);

    settings.appearance.high_contrast = true;
    let contrast = UiPalette::for_settings(&settings, WindowAppearance::Dark);
    assert_eq!(contrast.window, rgb(0xffffff));
    assert_eq!(contrast.topbar, rgb(0xfafafa));
    assert_eq!(contrast.panel, rgb(0xf5f5f5));
    assert_eq!(contrast.control, rgb(0xebebeb));
    assert_eq!(contrast.border, rgb(0x808080));
    assert_eq!(contrast.text, rgb(0x000000));
    assert_eq!(contrast.muted, rgb(0x1a1a1a));
    assert_eq!(contrast.tertiary, rgb(0x333333));
}

#[test]
fn embedded_toolbar_assets_match_the_pinned_legacy_icon_vocabulary() {
    let assets = ExplorieAssets;
    let names = assets.list("icons").unwrap();
    assert!(names.iter().any(|asset| asset.as_ref() == "icon.png"));
    let app_icon = assets
        .load("icons/icon.png")
        .unwrap()
        .expect("embedded PNG app icon");
    assert_eq!(&app_icon[..8], b"\x89PNG\r\n\x1a\n");
    let titlebar_icon = assets
        .load("icons/titlebar-icon.png")
        .unwrap()
        .expect("optimized title-bar icon");
    let titlebar_icon = image::load_from_memory(&titlebar_icon)
        .unwrap()
        .into_rgba8();
    assert_eq!(titlebar_icon.dimensions(), (44, 36));
    let visible = titlebar_icon
        .enumerate_pixels()
        .filter(|(_, _, pixel)| pixel[3] > 8)
        .map(|(x, y, _)| (x, y))
        .collect::<Vec<_>>();
    assert_eq!(visible.iter().map(|(x, _)| *x).min(), Some(0));
    assert_eq!(visible.iter().map(|(x, _)| *x).max(), Some(43));
    assert!(visible.iter().map(|(_, y)| *y).min().unwrap_or(36) <= 1);
    assert!(visible.iter().map(|(_, y)| *y).max().unwrap_or(0) >= 34);
    for name in [
        "app-face.svg",
        "arrow-left.svg",
        "arrow-right.svg",
        "arrow-up.svg",
        "plus.svg",
        "undo.svg",
        "redo.svg",
        "search.svg",
        "list.svg",
        "grid.svg",
        "frame.svg",
        "minus.svg",
        "view-col.svg",
        "home.svg",
        "desktop.svg",
        "download.svg",
        "drive.svg",
        "eject.svg",
        "music.svg",
        "image.svg",
        "video.svg",
        "sort.svg",
        "shield.svg",
        "more-vertical.svg",
    ] {
        assert!(names.iter().any(|asset| asset.as_ref() == name));
        let bytes = assets
            .load(&format!("icons/{name}"))
            .unwrap()
            .expect("embedded toolbar icon");
        let svg = std::str::from_utf8(bytes.as_ref()).unwrap();
        assert!(svg.contains("viewBox=\"0 0 24 24\""));
        assert!(svg.contains("currentColor"));
    }
    assert!(assets.load("icons/not-packaged.svg").unwrap().is_none());
}

#[gpui::test]
fn breadcrumb_background_restores_inline_path_edit_submit_and_cancel(cx: &mut TestAppContext) {
    let directory = fixture_dir();
    // Deep enough to overflow the breadcrumb strip regardless of TMPDIR length.
    let mut target = directory.clone();
    for depth in 0..8 {
        target.push(format!("nested-breadcrumb-folder-{depth}"));
    }
    target.push("Target");
    fs::create_dir_all(&target).unwrap();
    let services = NativeServices::new(ResourcePaths::test(&directory));
    let (view, window) =
        cx.add_window_view(|_, cx| DirectoryWindow::new(directory.clone(), services, cx));

    window.simulate_resize(gpui::size(px(1_200.0), px(720.0)));
    window.run_until_parked();
    let hit_area = window.debug_bounds("breadcrumb-edit-hit-area").unwrap();
    window.simulate_click(hit_area.center(), gpui::Modifiers::default());
    window.run_until_parked();
    view.update(window, |view, _| {
        let editor = view.navigation_ui.breadcrumb_editor.as_ref().unwrap();
        assert_eq!(editor.input, directory.to_string_lossy());
        assert!(editor.replace_on_type);
    });
    let breadcrumbs = window.debug_bounds("breadcrumbs").unwrap();
    let input = window.debug_bounds("breadcrumb-path-input").unwrap();
    assert!(input.left() >= breadcrumbs.left());
    assert!(input.right() <= breadcrumbs.right());
    assert!(input.top() >= breadcrumbs.top());
    assert!(input.bottom() <= breadcrumbs.bottom());

    view.update(window, |view, cx| {
        view.navigation_ui.breadcrumb_editor.as_mut().unwrap().input =
            target.to_string_lossy().into_owned();
        view.submit_breadcrumb_edit(cx);
        assert!(view.navigation_ui.breadcrumb_editor.is_none());
        assert_eq!(view.browser.path(), target.as_path());
    });
    window.run_until_parked();

    view.update(window, |view, cx| {
        view.begin_breadcrumb_edit(cx);
        view.cancel_breadcrumb_edit(cx);
    });
    view.update(window, |view, _| {
        assert!(view.navigation_ui.breadcrumb_editor.is_none())
    });

    let current = build_path_stack(&target).len() - 1;
    let selector = Box::leak(format!("breadcrumb-{current}").into_boxed_str());
    let parent_selector = Box::leak(format!("breadcrumb-{}", current - 1).into_boxed_str());
    let breadcrumbs = window.debug_bounds("breadcrumbs").unwrap();
    let current = window.debug_bounds(selector).unwrap();
    let parent = window.debug_bounds(parent_selector).unwrap();
    assert!(
        current.left() >= breadcrumbs.left() && current.right() <= breadcrumbs.right(),
        "current crumb {current:?} must stay visible inside {breadcrumbs:?}"
    );
    assert!(
        f32::from(current.size.width) >= 32.0,
        "current crumb {current:?} must keep a readable label"
    );
    assert!(
        parent.left() >= breadcrumbs.left() && parent.right() <= current.left(),
        "nearest parent {parent:?} must stay visible before {current:?}"
    );
    window.simulate_click(current.center(), gpui::Modifiers::default());
    view.update(window, |view, _| {
        assert!(view.navigation_ui.breadcrumb_editor.is_some());
        assert_eq!(view.browser.path(), target.as_path());
    });
    remove_fixture(&directory);
}

#[gpui::test]
fn default_shell_uses_single_row_view_controls_and_navigation_first_sidebar(
    cx: &mut TestAppContext,
) {
    let directory = fixture_dir();
    let services = NativeServices::new(ResourcePaths::test(&directory));
    let (view, window) =
        cx.add_window_view(|_, cx| DirectoryWindow::new(directory.clone(), services, cx));
    view.update(window, |view, cx| {
        view.browser.new_tab();
        view.listing.state = ListingState::Ready;
        cx.notify();
    });

    window.simulate_resize(gpui::size(px(1_024.0), px(768.0)));
    window.run_until_parked();

    assert_eq!(
        f32::from(window.debug_bounds("browser-toolbar").unwrap().size.height),
        40.0
    );
    assert!(window.debug_bounds("view-mode-control").is_some());
    for selector in ["view-list-button", "view-grid-button", "view-column-button"] {
        assert!(
            window.debug_bounds(selector).is_some(),
            "missing visible view control {selector}"
        );
    }
    assert!(window.debug_bounds("view-menu-button").is_none());
    assert!(window.debug_bounds("view-options-button").is_some());
    assert!(window.debug_bounds("toggle-favorite-button").is_some());
    assert!(window.debug_bounds("toggle-current-favorite").is_none());
    assert!(window.debug_bounds("move-tab-left").is_none());
    assert!(window.debug_bounds("move-tab-right").is_none());

    let favorites = window.debug_bounds("favorites-section").unwrap();
    let smart_folders = window.debug_bounds("smart-folders-section").unwrap();
    let locations = window.debug_bounds("locations-section").unwrap();
    let recents = window.debug_bounds("recents-section").unwrap();
    assert!(favorites.top() < smart_folders.top());
    assert!(smart_folders.top() < locations.top());
    assert!(locations.top() < recents.top());

    let grid = window.debug_bounds("view-grid-button").unwrap().center();
    window.simulate_click(grid, gpui::Modifiers::default());
    window.run_until_parked();
    view.update(window, |view, _| {
        assert_eq!(view.browser.view_mode(), ViewMode::Grid)
    });

    let view_options = window.debug_bounds("view-options-button").unwrap().center();
    window.simulate_click(view_options, gpui::Modifiers::default());
    window.run_until_parked();
    assert!(window.debug_bounds("view-preview").is_some());
    window.simulate_keystrokes("escape");

    let favorite = window
        .debug_bounds("toggle-favorite-button")
        .unwrap()
        .center();
    window.simulate_click(favorite, gpui::Modifiers::default());
    window.run_until_parked();
    view.update(window, |view, _| {
        assert!(view.browser.is_favorite(&directory));
    });

    remove_fixture(&directory);
}

#[gpui::test]
fn compact_toolbar_popovers_preserve_actions_at_the_minimum_window_size(cx: &mut TestAppContext) {
    let directory = fixture_dir();
    fs::write(directory.join("alpha.txt"), b"alpha").unwrap();
    fs::create_dir(directory.join("Folder")).unwrap();
    let services = NativeServices::new(ResourcePaths::test(&directory));
    let (view, window) =
        cx.add_window_view(|_, cx| DirectoryWindow::new(directory.clone(), services, cx));
    view.update(window, |view, cx| {
        view.browser.replace_entries(vec![
            metadata_entry(directory.join("Folder")),
            metadata_entry(directory.join("alpha.txt")),
        ]);
        view.listing.state = ListingState::Ready;
        cx.notify();
    });

    window.simulate_resize(gpui::size(px(800.0), px(600.0)));
    window.run_until_parked();
    #[cfg(any(windows, target_os = "macos"))]
    let content_top = {
        let title_bar = window.debug_bounds("title-bar").unwrap();
        let drag_region = window.debug_bounds("title-bar-drag-region").unwrap();
        assert_eq!(f32::from(title_bar.size.height), 36.0);
        assert_eq!(title_bar.top(), px(0.0));
        assert_eq!(drag_region.top(), title_bar.top());
        assert_eq!(drag_region.bottom(), title_bar.bottom());
        #[cfg(windows)]
        let app_icon = window.debug_bounds("title-bar-app-icon").unwrap();
        #[cfg(windows)]
        {
            assert_eq!(f32::from(app_icon.size.width), 22.0);
            assert_eq!(f32::from(app_icon.size.height), 22.0);
            assert!(app_icon.left() >= drag_region.left());
            assert!(app_icon.right() <= drag_region.right());
        }
        #[cfg(target_os = "macos")]
        assert!(window.debug_bounds("title-bar-folder-name").is_some());
        #[cfg(windows)]
        for selector in ["window-minimize", "window-maximize", "window-close"] {
            let bounds = window.debug_bounds(selector).unwrap();
            assert_eq!(f32::from(bounds.size.width), 44.0);
            assert_eq!(bounds.top(), title_bar.top());
            assert_eq!(bounds.bottom(), title_bar.bottom());
        }
        title_bar.bottom()
    };
    #[cfg(not(any(windows, target_os = "macos")))]
    let content_top = {
        assert!(window.debug_bounds("title-bar").is_none());
        px(0.0)
    };

    view.update(window, |view, cx| {
        view.browser.select(directory.join("alpha.txt"));
        cx.notify();
    });
    window.run_until_parked();
    assert_eq!(
        f32::from(window.debug_bounds("operation-panel").unwrap().size.height),
        0.0,
        "selection alone must not expand the contextual operation strip"
    );

    let toolbar = window.debug_bounds("browser-toolbar").unwrap();
    assert_eq!(f32::from(toolbar.size.height), 72.0);
    let sidebar = window.debug_bounds("sidebar").unwrap();
    let tabs = window.debug_bounds("tabs").unwrap();
    assert_eq!(sidebar.top(), content_top);
    assert!(
        toolbar.left() >= sidebar.right(),
        "toolbar {toolbar:?} must stay inside the main area beside sidebar {sidebar:?}"
    );
    assert!(
        tabs.left() >= sidebar.right(),
        "tabs {tabs:?} must stay inside the main area beside sidebar {sidebar:?}"
    );
    assert!(
        toolbar.bottom() <= tabs.top(),
        "legacy hierarchy requires toolbar {toolbar:?} above tabs {tabs:?}"
    );
    let status = window.debug_bounds("watcher-status").unwrap();
    assert!(status.left() >= sidebar.right());
    assert!(sidebar.top() <= toolbar.top());
    assert!(sidebar.bottom() >= status.bottom());
    let breadcrumbs = window.debug_bounds("breadcrumbs").unwrap();
    let leaf_index = build_path_stack(&directory).len() - 1;
    let leaf = window
        .debug_bounds(Box::leak(
            format!("breadcrumb-{leaf_index}").into_boxed_str(),
        ))
        .unwrap();
    assert!(
        leaf.left() >= breadcrumbs.left(),
        "leaf {leaf:?} starts before breadcrumbs {breadcrumbs:?}"
    );
    assert!(
        leaf.right() <= breadcrumbs.right(),
        "leaf {leaf:?} ends after breadcrumbs {breadcrumbs:?}"
    );
    let primary_trigger_y = f32::from(
        window
            .debug_bounds("create-menu-button")
            .unwrap()
            .center()
            .y,
    );
    for selector in ["back", "forward", "up", "refresh", "undo", "redo"] {
        assert_eq!(
            f32::from(window.debug_bounds(selector).unwrap().center().y),
            primary_trigger_y,
            "primary toolbar action {selector} left the navigation row"
        );
    }
    let secondary_trigger_y =
        f32::from(window.debug_bounds("view-menu-button").unwrap().center().y);
    assert!(secondary_trigger_y > primary_trigger_y);
    for selector in ["view-menu-button", "sort", "filter", "more-menu-button"] {
        let bounds = window.debug_bounds(selector).unwrap();
        assert_eq!(f32::from(bounds.size.width), 32.0);
        assert_eq!(f32::from(bounds.size.height), 32.0);
        assert_eq!(f32::from(bounds.center().y), secondary_trigger_y);
    }
    assert!(window.debug_bounds("new-folder").is_none());

    let create = window.debug_bounds("create-menu-button").unwrap();
    window.simulate_click(create.center(), gpui::Modifiers::default());
    window.run_until_parked();
    let create_menu = window.debug_bounds("create-menu").unwrap();
    assert!((f32::from(create_menu.left()) - f32::from(create.left())).abs() <= 2.0);
    assert!(create_menu.top() >= create.bottom() + px(2.0));
    let new_folder = window.debug_bounds("new-folder").unwrap().center();
    window.simulate_click(new_folder, gpui::Modifiers::default());
    window.run_until_parked();
    view.update(window, |view, cx| {
        assert_eq!(view.overlay.toolbar_menu, ToolbarMenu::Closed);
        assert!(matches!(
            view.mutation.prompt,
            Some(MutationPrompt {
                kind: MutationPromptKind::NewFolder,
                ..
            })
        ));
        view.cancel_mutation_prompt(cx);
    });

    let view_trigger = window.debug_bounds("view-menu-button").unwrap().center();
    window.simulate_click(view_trigger, gpui::Modifiers::default());
    window.run_until_parked();
    assert!(window.debug_bounds("view-menu").is_some());
    assert!(window.debug_bounds("view-preview").is_some());
    let grid = window.debug_bounds("grid-view").unwrap().center();
    window.simulate_click(grid, gpui::Modifiers::default());
    window.run_until_parked();
    view.update(window, |view, _| {
        assert_eq!(view.browser.view_mode(), ViewMode::Grid);
        assert_eq!(view.overlay.toolbar_menu, ToolbarMenu::Closed);
    });

    let sort_trigger = window.debug_bounds("sort").unwrap();
    window.simulate_click(sort_trigger.center(), gpui::Modifiers::default());
    window.run_until_parked();
    let sort_menu = window.debug_bounds("sort-menu").unwrap();
    assert!((f32::from(sort_menu.right()) - f32::from(sort_trigger.right())).abs() <= 2.0);
    assert!(sort_menu.top() >= sort_trigger.bottom() + px(2.0));
    let sort_size = window.debug_bounds("toolbar-sort-size").unwrap().center();
    window.simulate_click(sort_size, gpui::Modifiers::default());
    window.run_until_parked();
    view.update(window, |view, _| {
        assert_eq!(view.browser.sort_key(), SortKey::Size)
    });

    let filter_trigger = window.debug_bounds("filter").unwrap();
    window.simulate_click(filter_trigger.center(), gpui::Modifiers::default());
    window.run_until_parked();
    let filter_menu = window.debug_bounds("filter-menu").unwrap();
    assert!((f32::from(filter_menu.right()) - f32::from(filter_trigger.right())).abs() <= 2.0);
    assert!(filter_menu.top() >= filter_trigger.bottom() + px(2.0));
    let folders = window
        .debug_bounds("toolbar-filter-folders")
        .unwrap()
        .center();
    window.simulate_click(folders, gpui::Modifiers::default());
    window.run_until_parked();
    view.update(window, |view, _| {
        assert_eq!(view.browser.filter(), EntryFilter::Folders)
    });

    let more = window.debug_bounds("more-menu-button").unwrap();
    window.simulate_click(more.center(), gpui::Modifiers::default());
    window.run_until_parked();
    let more_menu = window.debug_bounds("more-menu").unwrap();
    assert!((f32::from(more_menu.right()) - f32::from(more.right())).abs() <= 2.0);
    assert!(more_menu.top() >= more.bottom() + px(2.0));
    for selector in [
        "toolbar-theme",
        "folder-sizes",
        "workspace-manager-button",
        "remote-drive-manager-button",
        "command-palette-button",
        "shortcut-help-button",
    ] {
        assert!(
            window.debug_bounds(selector).is_some(),
            "missing More action {selector}"
        );
    }
    assert!(
        window.debug_bounds("sidebar-settings").is_some(),
        "missing fixed sidebar Settings action"
    );
    window.simulate_keystrokes("escape");
    view.update(window, |view, _| {
        assert_eq!(view.overlay.toolbar_menu, ToolbarMenu::Closed)
    });

    remove_fixture(&directory);
}

#[gpui::test]
fn grid_view_popover_restores_thumbnail_presets_slider_and_geometry(cx: &mut TestAppContext) {
    let directory = fixture_dir();
    let services = NativeServices::new(ResourcePaths::test(&directory));
    let (view, window) =
        cx.add_window_view(|_, cx| DirectoryWindow::new(directory.clone(), services, cx));
    view.update(window, |view, cx| {
        view.set_view_mode(ViewMode::Grid, cx);
        view.settings.appearance.grid_min_width = 140;
        view.listing.state = ListingState::Ready;
        cx.notify();
    });

    window.simulate_resize(gpui::size(px(800.0), px(600.0)));
    window.run_until_parked();
    let trigger = window.debug_bounds("view-menu-button").unwrap();
    window.simulate_click(trigger.center(), gpui::Modifiers::default());
    window.run_until_parked();

    let menu = window.debug_bounds("view-menu").unwrap();
    let control = window.debug_bounds("thumbnail-size-control").unwrap();
    let label = window.debug_bounds("thumbnail-size-label").unwrap();
    let presets = window.debug_bounds("thumbnail-size-presets").unwrap();
    let slider = window.debug_bounds("thumbnail-size-slider").unwrap();
    assert_eq!(f32::from(menu.size.width), 280.0);
    assert!(
        (f32::from(menu.right()) - f32::from(trigger.right())).abs() <= 2.0,
        "view menu {menu:?} must remain right-aligned under trigger {trigger:?}"
    );
    assert!(menu.top() >= trigger.bottom() + px(2.0));
    assert!(control.left() >= menu.left());
    assert!(control.right() <= menu.right());
    assert!(label.top() >= control.top());
    assert!(label.bottom() <= presets.top());
    assert!(presets.bottom() <= slider.top());
    assert!(slider.bottom() <= control.bottom());
    for selector in [
        "thumbnail-size-small",
        "thumbnail-size-medium",
        "thumbnail-size-large",
        "thumbnail-size-extra-large",
    ] {
        let preset = window.debug_bounds(selector).unwrap();
        assert!(preset.left() >= presets.left());
        assert!(preset.right() <= presets.right());
    }

    let extra_large = window
        .debug_bounds("thumbnail-size-extra-large")
        .unwrap()
        .center();
    window.simulate_click(extra_large, gpui::Modifiers::default());
    window.run_until_parked();
    view.update(window, |view, _| {
        assert_eq!(view.settings.appearance.grid_min_width, 260);
        assert_eq!(view.overlay.toolbar_menu, ToolbarMenu::View);
    });

    let step_170 = window
        .debug_bounds("thumbnail-size-step-5")
        .unwrap()
        .center();
    window.simulate_click(step_170, gpui::Modifiers::default());
    window.run_until_parked();
    view.update(window, |view, cx| {
        assert_eq!(view.settings.appearance.grid_min_width, 170);
        view.handle_grid_width_key(
            &KeyDownEvent {
                keystroke: Keystroke::parse("right").unwrap(),
                is_held: false,
                prefer_character_input: false,
            },
            cx,
        );
        assert_eq!(view.settings.appearance.grid_min_width, 180);
        view.handle_grid_width_key(
            &KeyDownEvent {
                keystroke: Keystroke::parse("home").unwrap(),
                is_held: false,
                prefer_character_input: false,
            },
            cx,
        );
        assert_eq!(view.settings.appearance.grid_min_width, 120);
        assert_eq!(view.overlay.toolbar_menu, ToolbarMenu::View);
    });

    remove_fixture(&directory);
}

#[gpui::test]
fn toolbar_history_popovers_jump_clear_and_persist_native_navigation(cx: &mut TestAppContext) {
    let directory = fixture_dir();
    let one = directory.join("one");
    let two = directory.join("two");
    let three = directory.join("three");
    for path in [&one, &two, &three] {
        fs::create_dir(path).unwrap();
    }
    let services = NativeServices::new(ResourcePaths::test(&directory));
    let (view, window) =
        cx.add_window_view(|_, cx| DirectoryWindow::new(directory.clone(), services, cx));
    view.update(window, |view, cx| {
        assert!(view.browser.navigate(one.clone()));
        assert!(view.browser.navigate(two.clone()));
        assert!(view.browser.navigate(three.clone()));
        view.listing.state = ListingState::Ready;
        cx.notify();
    });
    window.simulate_resize(gpui::size(px(800.0), px(600.0)));
    window.run_until_parked();

    let back = window.debug_bounds("back").unwrap().center();
    window.simulate_mouse_down(back, MouseButton::Right, gpui::Modifiers::default());
    window.simulate_mouse_up(back, MouseButton::Right, gpui::Modifiers::default());
    window.run_until_parked();
    let back_menu = window.debug_bounds("back-history-menu").unwrap();
    let back_button = window.debug_bounds("back").unwrap();
    assert!(
        (f32::from(back_menu.left()) - f32::from(back_button.left())).abs() <= 1.0,
        "back menu {back_menu:?} must align under button {back_button:?}"
    );
    assert!(
        back_menu.top() >= back_button.bottom() + px(2.0),
        "back menu {back_menu:?} must open below button {back_button:?}"
    );
    for selector in [
        "back-history-item-0",
        "back-history-item-1",
        "back-history-item-2",
    ] {
        assert!(window.debug_bounds(selector).is_some());
    }
    let older = window.debug_bounds("back-history-item-1").unwrap().center();
    window.simulate_click(older, gpui::Modifiers::default());
    window.run_until_parked();
    view.update(window, |view, _| {
        assert_eq!(view.browser.path(), one);
        assert!(view.browser.can_go_back());
        assert!(view.browser.can_go_forward());
        assert_eq!(view.overlay.toolbar_menu, ToolbarMenu::Closed);
    });

    let forward = window.debug_bounds("forward").unwrap().center();
    window.simulate_mouse_down(forward, MouseButton::Right, gpui::Modifiers::default());
    window.simulate_mouse_up(forward, MouseButton::Right, gpui::Modifiers::default());
    window.run_until_parked();
    let forward_menu = window.debug_bounds("forward-history-menu").unwrap();
    let forward_button = window.debug_bounds("forward").unwrap();
    assert!((f32::from(forward_menu.left()) - f32::from(forward_button.left())).abs() <= 1.0);
    assert!(forward_menu.top() >= forward_button.bottom() + px(2.0));
    assert!(window.debug_bounds("forward-history-item-0").is_some());
    assert!(window.debug_bounds("forward-history-item-1").is_some());
    let newest = window
        .debug_bounds("forward-history-item-1")
        .unwrap()
        .center();
    window.simulate_click(newest, gpui::Modifiers::default());
    window.run_until_parked();
    view.update(window, |view, cx| {
        assert_eq!(view.browser.path(), three);
        view.execute_command(CommandId::ClearHistory, cx);
        assert!(!view.browser.can_go_back());
        assert!(!view.browser.can_go_forward());
        assert_eq!(
            view.toasts
                .current
                .as_ref()
                .map(|toast| toast.message.as_str()),
            Some("Navigation history cleared")
        );
    });
    remove_fixture(&directory);
}

#[gpui::test]
fn favorite_keyboard_and_pointer_reordering_share_persistent_order(cx: &mut TestAppContext) {
    cx.update(|cx| {
        cx.bind_keys([
            KeyBinding::new("alt-up", GoUp, Some("browser")),
            KeyBinding::new("alt-up", MoveFavoriteUp, Some("favorite")),
            KeyBinding::new("alt-down", MoveFavoriteDown, Some("favorite")),
        ]);
    });
    let directory = fixture_dir();
    let first = directory.join("first");
    let second = directory.join("second");
    let third = directory.join("third");
    fs::create_dir(&first).unwrap();
    fs::create_dir(&second).unwrap();
    fs::create_dir(&third).unwrap();
    let services = NativeServices::new(ResourcePaths::test(&directory));
    let (view, window) =
        cx.add_window_view(|_, cx| DirectoryWindow::new(directory.clone(), services, cx));
    view.update(window, |view, cx| {
        assert!(view.browser.toggle_favorite(first.clone()));
        assert!(view.browser.toggle_favorite(second.clone()));
        assert!(view.browser.toggle_favorite(third.clone()));
        view.listing.state = ListingState::Ready;
        cx.notify();
    });
    window.run_until_parked();

    let first_focus = view.update(window, |view, _| view.favorite_focus_handles[0].clone());
    window.update(|window, cx| window.focus(&first_focus, cx));
    window.simulate_keystrokes("alt-down");
    view.update(window, |view, _| {
        assert_eq!(view.browser.favorites()[0].path(), second.as_path());
        assert_eq!(view.browser.favorites()[1].path(), first.as_path());
    });
    let moved_focus = view.update(window, |view, _| view.favorite_focus_handles[1].clone());
    window.update(|window, _| assert!(moved_focus.is_focused(window)));

    window.simulate_keystrokes("alt-up");
    view.update(window, |view, _| {
        assert_eq!(view.browser.path(), directory.as_path());
        assert_eq!(view.browser.favorites()[0].path(), first.as_path());
        assert_eq!(view.browser.favorites()[1].path(), second.as_path());
    });
    window.run_until_parked();

    let source = window
        .debug_bounds("favorite-0")
        .expect("first favorite bounds")
        .center();
    let target = window
        .debug_bounds("favorite-2")
        .expect("third favorite bounds")
        .center();
    window.simulate_mouse_down(source, MouseButton::Left, gpui::Modifiers::default());
    window.simulate_mouse_move(target, Some(MouseButton::Left), gpui::Modifiers::default());
    window.simulate_mouse_up(target, MouseButton::Left, gpui::Modifiers::default());
    view.update(window, |view, _| {
        assert_eq!(view.browser.favorites()[0].path(), second.as_path());
        assert_eq!(view.browser.favorites()[1].path(), third.as_path());
        assert_eq!(view.browser.favorites()[2].path(), first.as_path());
    });

    remove_fixture(&directory);
}

#[test]
fn window_contract_is_explicit() {
    assert_eq!(DEFAULT_WINDOW_WIDTH, 1024.0);
    assert_eq!(DEFAULT_WINDOW_HEIGHT, 768.0);
    assert_eq!(MIN_WINDOW_WIDTH, 800.0);
    assert_eq!(MIN_WINDOW_HEIGHT, 600.0);
    assert_eq!(APP_IDENTIFIER, "com.omershatz.explorie");
}

#[gpui::test]
fn status_bar_restores_listing_context_operations_and_responsive_detail(cx: &mut TestAppContext) {
    let directory = fixture_dir();
    let folder = directory.join("Folder");
    let report = directory.join("report.txt");
    let photo = directory.join("photo.png");
    let hidden = directory.join("secret.txt");
    fs::create_dir(&folder).unwrap();
    fs::write(&report, vec![b'r'; 2_048]).unwrap();
    fs::write(&photo, vec![b'p'; 1_024]).unwrap();
    fs::write(&hidden, vec![b's'; 512]).unwrap();

    let mut folder_entry = metadata_entry(folder);
    folder_entry.is_dir = true;
    let report_entry = metadata_entry(report.clone());
    let photo_entry = metadata_entry(photo);
    let mut hidden_entry = metadata_entry(hidden);
    hidden_entry.hidden = true;

    let services = NativeServices::new(ResourcePaths::test(&directory));
    let (view, window) =
        cx.add_window_view(|_, cx| DirectoryWindow::new(directory.clone(), services, cx));
    let request = FileOperationRequest {
        kind: FileOperationKind::Copy,
        sources: vec![report.clone()],
        destination: Some(directory.join("destination")),
        conflict_policy: ConflictPolicy::Rename,
    };
    view.update(window, |view, cx| {
        view.browser
            .replace_entries(vec![folder_entry, report_entry, photo_entry, hidden_entry]);
        view.browser.set_filter(EntryFilter::Files);
        view.browser.set_search_query("report".to_string());
        view.browser.select(report.clone());
        view.disk.info = Some(DiskInfo {
            mount_point: "C:\\".to_string(),
            total_space: 1_000_000_000,
            available_space: 625_000_000,
            name: "Fixture disk".to_string(),
        });
        view.operations.track("status-running".into(), request);
        assert!(view.operations.apply(FileOperationEvent {
            job_id: "status-running".into(),
            state: explorie_native_services::FileOperationState::Running,
            progress: Some(FileOperationProgress {
                processed_entries: 1,
                total_entries: 4,
                processed_bytes: 512,
                total_bytes: 2_048,
                current_path: Some(report),
            }),
            result: None,
            retryable_sources: Vec::new(),
            error: None,
        }));
        view.operation_ui.panel_hidden = true;
        view.operation_ui.panel_minimized = true;
        view.watcher.status = WatchStatus::Watching;
        view.listing.state = ListingState::Ready;
        cx.notify();
    });

    window.simulate_resize(gpui::size(px(1_200.0), px(720.0)));
    window.run_until_parked();
    for selector in [
        "status-item-summary",
        "status-filter-summary",
        "status-operation-summary",
        "status-selection-summary",
    ] {
        let bounds = window
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("missing wide status detail: {selector}"));
        assert!(f32::from(bounds.size.width) > 0.0, "empty {selector}");
    }
    let left = window.debug_bounds("status-left-cluster").unwrap();
    let right = window.debug_bounds("status-right-cluster").unwrap();
    assert!(left.right() <= right.right());
    assert!(
        window
            .debug_bounds("status-operation-summary")
            .unwrap()
            .right()
            <= window
                .debug_bounds("status-selection-summary")
                .unwrap()
                .left(),
        "wide status clusters must not overlap"
    );
    assert_eq!(
        f32::from(window.debug_bounds("watcher-status").unwrap().size.height),
        28.0
    );
    assert!(window.debug_bounds("status-disk-summary").is_none());
    assert!(window.debug_bounds("status-watcher-summary").is_none());
    assert!(window.debug_bounds("status-view-summary").is_none());
    assert_eq!(
        f32::from(window.debug_bounds("operation-panel").unwrap().size.height),
        0.0
    );

    let operation = window.debug_bounds("status-operation-summary").unwrap();
    window.simulate_click(operation.center(), gpui::Modifiers::default());
    window.run_until_parked();
    view.update(window, |view, _| {
        assert!(!view.operation_ui.panel_hidden);
        assert!(!view.operation_ui.panel_minimized);
    });
    assert!(
        f32::from(window.debug_bounds("operation-panel").unwrap().size.height) > 40.0,
        "status operation summary should reveal the full operation panel"
    );

    window.simulate_resize(gpui::size(px(800.0), px(600.0)));
    window.run_until_parked();
    assert!(window.debug_bounds("status-item-summary").is_some());
    assert!(window.debug_bounds("status-filter-summary").is_some());
    assert!(window.debug_bounds("status-operation-summary").is_some());
    assert!(window.debug_bounds("status-disk-summary").is_none());
    assert!(window.debug_bounds("status-watcher-summary").is_none());
    assert!(window.debug_bounds("status-view-summary").is_none());
    let compact_status = window.debug_bounds("watcher-status").unwrap();
    assert_eq!(f32::from(compact_status.size.height), 28.0);
    for selector in [
        "status-item-summary",
        "status-operation-summary",
        "status-selection-summary",
    ] {
        let bounds = window.debug_bounds(selector).unwrap();
        assert!(
            bounds.left() >= compact_status.left(),
            "{selector} escaped left"
        );
        assert!(
            bounds.right() <= compact_status.right(),
            "{selector} escaped right"
        );
    }
    let compact_operation = window.debug_bounds("status-operation-summary").unwrap();
    let compact_selection = window.debug_bounds("status-selection-summary").unwrap();
    assert!(
        compact_operation.right() <= compact_selection.left(),
        "compact status clusters must not overlap: operation={compact_operation:?}, selection={compact_selection:?}, status={compact_status:?}"
    );
    view.update(window, |view, cx| {
        view.watcher.status = WatchStatus::Unavailable("watch failed".to_string());
        cx.notify();
    });
    window.run_until_parked();
    assert!(window.debug_bounds("status-watcher-summary").is_some());
    remove_fixture(&directory);
}

/// Found on a real machine: in a folder whose watcher failed to register, the
/// long watcher error and "Empty folder" were drawn on top of each other at
/// the left of the status bar.
#[gpui::test]
fn a_long_watcher_error_does_not_cover_the_status_item_summary(cx: &mut TestAppContext) {
    let directory = fixture_dir();
    let services = NativeServices::new(ResourcePaths::test(&directory));
    let (view, window) =
        cx.add_window_view(|_, cx| DirectoryWindow::new(directory.clone(), services, cx));
    window.simulate_resize(gpui::size(px(800.0), px(600.0)));
    window.run_until_parked();
    view.update(window, |view, cx| {
        view.browser.replace_entries(Vec::<FileEntry>::new());
        view.listing.state = ListingState::Ready;
        view.watcher.status = WatchStatus::Unavailable(
            "Failed to register filesystem watcher: No path was found. about \
             [\"/Volumes/Test WebDAV\"]"
                .to_string(),
        );
        cx.notify();
    });
    window.run_until_parked();

    let status = window.debug_bounds("watcher-status").unwrap();
    let summary = window.debug_bounds("status-item-summary").unwrap();
    let watcher = window.debug_bounds("status-watcher-summary").unwrap();
    assert!(
        summary.right() <= watcher.left(),
        "the watcher error covers the item summary: summary={summary:?}, watcher={watcher:?}"
    );
    assert!(f32::from(summary.size.width) > 0.0);
    assert!(f32::from(watcher.size.width) > 0.0);
    assert!(
        watcher.left() >= status.left() && watcher.right() <= status.right(),
        "the watcher error escapes the status bar: watcher={watcher:?}, status={status:?}"
    );

    // A folder that could not be loaded is not known to be empty; the listing
    // already says it could not be loaded. Entries kept from its last listing,
    // as when a remote drive disconnects, must not be counted as hidden.
    view.update(window, |view, cx| {
        let mut hidden = absolute_entry(directory.join(".hidden"));
        hidden.hidden = true;
        view.browser.replace_entries(vec![hidden]);
        view.listing.state = ListingState::Failed("No such file or directory".to_string());
        cx.notify();
    });
    window.run_until_parked();
    assert!(window.debug_bounds("status-item-summary").is_none());
    assert!(window.debug_bounds("status-filter-summary").is_none());
    let watcher = window.debug_bounds("status-watcher-summary").unwrap();
    assert!(watcher.left() >= status.left() && watcher.right() <= status.right());
    remove_fixture(&directory);
}

#[gpui::test]
fn operation_history_is_a_bounded_floating_panel_with_minimize_and_close(cx: &mut TestAppContext) {
    let directory = fixture_dir();
    let services = NativeServices::new(ResourcePaths::test(&directory));
    let (view, window) =
        cx.add_window_view(|_, cx| DirectoryWindow::new(directory.clone(), services, cx));
    window.simulate_resize(gpui::size(px(800.0), px(600.0)));
    window.run_until_parked();
    let file_surface_before = window.debug_bounds("file-surface").unwrap();

    let request = FileOperationRequest {
        kind: FileOperationKind::Copy,
        sources: vec![directory.join("alpha.txt")],
        destination: Some(directory.join("destination")),
        conflict_policy: ConflictPolicy::Rename,
    };
    view.update(window, |view, cx| {
        view.operations.track("running".into(), request.clone());
        assert!(view.operations.apply(FileOperationEvent {
            job_id: "running".into(),
            state: explorie_native_services::FileOperationState::Running,
            progress: Some(FileOperationProgress {
                processed_entries: 1,
                total_entries: 2,
                processed_bytes: 5,
                total_bytes: 10,
                current_path: Some(directory.join("alpha.txt")),
            }),
            result: None,
            retryable_sources: Vec::new(),
            error: None,
        }));
        view.operations.track("finished".into(), request);
        assert!(view.operations.apply(FileOperationEvent {
            job_id: "finished".into(),
            state: explorie_native_services::FileOperationState::Completed,
            progress: Some(FileOperationProgress {
                processed_entries: 1,
                total_entries: 1,
                processed_bytes: 10,
                total_bytes: 10,
                current_path: None,
            }),
            result: Some(FileOperationResult {
                processed_entries: 1,
                processed_bytes: 10,
                targets: vec![directory.join("destination/alpha.txt")],
                target_snapshots: Vec::new(),
                trashed: Vec::new(),
            }),
            retryable_sources: Vec::new(),
            error: None,
        }));
        cx.notify();
    });
    window.run_until_parked();

    let panel = window.debug_bounds("operation-panel").unwrap();
    let header = window.debug_bounds("operation-panel-header").unwrap();
    assert_eq!(f32::from(panel.size.width), 380.0);
    assert!(f32::from(panel.size.height) <= 440.0);
    assert_eq!(panel.right(), px(788.0));
    assert_eq!(panel.bottom(), px(560.0));
    assert_eq!(f32::from(header.size.height), 44.0);
    assert!(window.debug_bounds("operation-panel-body").is_some());
    assert_eq!(
        window.debug_bounds("file-surface").unwrap(),
        file_surface_before,
        "floating operation history must not consume listing height"
    );

    let minimize = window.debug_bounds("minimize-operations").unwrap().center();
    window.simulate_click(minimize, gpui::Modifiers::default());
    window.run_until_parked();
    let minimized = window.debug_bounds("operation-panel").unwrap();
    assert_eq!(f32::from(minimized.size.width), 280.0);
    assert_eq!(f32::from(minimized.size.height), 40.0);
    assert_eq!(minimized.right(), px(784.0));
    assert_eq!(minimized.bottom(), px(560.0));
    assert!(window.debug_bounds("operation-panel-body").is_none());

    window.simulate_click(minimized.center(), gpui::Modifiers::default());
    window.run_until_parked();
    assert!(window.debug_bounds("operation-panel-body").is_some());
    let clear = window.debug_bounds("clear-operations").unwrap().center();
    window.simulate_click(clear, gpui::Modifiers::default());
    view.update(window, |view, _| {
        assert_eq!(view.operations.operations().len(), 1);
    });

    view.update(window, |view, cx| {
        assert!(view.operations.apply(FileOperationEvent {
            job_id: "running".into(),
            state: explorie_native_services::FileOperationState::Cancelled,
            progress: None,
            result: None,
            retryable_sources: Vec::new(),
            error: None,
        }));
        view.settings.view.show_status_bar = false;
        cx.notify();
    });
    window.run_until_parked();
    let moved_panel = window.debug_bounds("operation-panel").unwrap();
    assert_eq!(moved_panel.bottom(), px(588.0));
    let close = window.debug_bounds("close-operations").unwrap().center();
    window.simulate_click(close, gpui::Modifiers::default());
    window.run_until_parked();
    assert_eq!(
        f32::from(window.debug_bounds("operation-panel").unwrap().size.height),
        0.0
    );
    remove_fixture(&directory);
}

#[test]
fn new_windows_cascade_from_the_window_they_open_from() {
    let display = gpui::Bounds::new(
        gpui::point(px(0.0), px(0.0)),
        gpui::size(px(1728.0), px(1117.0)),
    );
    let centered = gpui::Bounds::new(
        gpui::point(px(352.0), px(174.0)),
        gpui::size(px(1024.0), px(768.0)),
    );
    let from = |x: f32, y: f32| WorkspaceWindowState {
        width: Some(1024.0),
        height: Some(768.0),
        x: Some(x),
        y: Some(y),
    };
    // Down and to the right of the window it came from, like Finder.
    let next = cascaded_window_bounds(from(516.0, 300.0), centered, &[display]);
    assert_eq!(
        (f32::from(next.origin.x), f32::from(next.origin.y)),
        (516.0 + NEW_WINDOW_CASCADE, 300.0 + NEW_WINDOW_CASCADE)
    );
    assert_eq!(f32::from(next.size.width), 1024.0);
    // A window already against the bottom-right edge starts a new cascade at
    // the top-left instead of opening exactly on top of it.
    let wrapped = cascaded_window_bounds(from(704.0, 349.0), centered, &[display]);
    assert_eq!(
        (f32::from(wrapped.origin.x), f32::from(wrapped.origin.y)),
        (NEW_WINDOW_CASCADE, NEW_WINDOW_CASCADE)
    );
    // Without a known position the centered default is used.
    let unknown = WorkspaceWindowState::default();
    assert_eq!(
        cascaded_window_bounds(unknown, centered, &[display]),
        centered
    );
}
