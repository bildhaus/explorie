use super::*;

fn write_test_png(path: &Path, width: u32, height: u32, color: [u8; 4]) {
    image::RgbaImage::from_pixel(width, height, image::Rgba(color))
        .save(path)
        .unwrap();
}

#[test]
fn photo_location_rows_are_absent_until_explicitly_revealed() {
    let metadata = ImageMetadata {
        camera: Some("Canon EOS R5".to_string()),
        taken_at: Some("2024:03:15 14:30:00".to_string()),
        width: Some(4032),
        height: Some(3024),
        caption: Some("Harbor at dusk".to_string()),
        keywords: vec!["ocean".to_string(), "travel".to_string()],
        gps: Some(explorie_native_services::ImageGps {
            latitude: 37.5,
            longitude: -122.25,
        }),
    };

    let hidden = photo_metadata_rows(&metadata, false);
    assert!(
        hidden
            .iter()
            .all(|(label, _)| !matches!(*label, "Latitude" | "Longitude"))
    );
    let revealed = photo_metadata_rows(&metadata, true);
    assert!(revealed.contains(&("Latitude", "37.500000".to_string())));
    assert!(revealed.contains(&("Longitude", "-122.250000".to_string())));
}

#[test]
fn service_task_handoff_returns_a_real_core_listing() {
    let directory = fixture_dir();
    fs::write(directory.join("fixture.txt"), b"fixture").unwrap();
    fs::create_dir(directory.join("nested")).unwrap();

    let event = pollster::block_on(list_directory_task(
        NativeServices::default(),
        7,
        ListRequest {
            path: directory.clone(),
            calc_dir_size: false,
        },
    ));

    match event {
        DirectoryEvent::Listed {
            generation,
            entries,
            ..
        } => {
            assert_eq!(generation, 7);
            assert_eq!(entries.len(), 2);
            assert!(entries.iter().any(|entry| {
                entry
                    .path
                    .file_name()
                    .is_some_and(|name| name == "fixture.txt")
            }));
            assert!(
                entries
                    .iter()
                    .any(|entry| { entry.path.file_name().is_some_and(|name| name == "nested") })
            );
        }
        DirectoryEvent::Failed { error, .. } => panic!("listing failed: {error}"),
    }

    remove_fixture(&directory);
}

#[test]
fn folder_size_listing_is_opt_in_and_runs_through_native_services() {
    let directory = fixture_dir();
    let nested = directory.join("nested");
    fs::create_dir(&nested).unwrap();
    fs::write(nested.join("seven.txt"), b"1234567").unwrap();

    let event = pollster::block_on(list_directory_task(
        NativeServices::default(),
        8,
        ListRequest {
            path: directory.clone(),
            calc_dir_size: true,
        },
    ));

    match event {
        DirectoryEvent::Listed { entries, .. } => {
            let nested = entries
                .iter()
                .find(|entry| entry.path.ends_with("nested"))
                .expect("nested directory entry");
            assert!(nested.is_dir);
            assert_eq!(nested.size, 7);
        }
        DirectoryEvent::Failed { error, .. } => panic!("listing failed: {error}"),
    }

    remove_fixture(&directory);
}

#[test]
fn link_identity_takes_precedence_over_generic_file_kind() {
    let mut entry = FileEntry {
        id: Uuid::new_v4(),
        path: PathBuf::from("linked"),
        size: 42,
        modified: SystemTime::UNIX_EPOCH,
        created: None,
        permissions: None,
        hidden: false,
        is_dir: true,
        custom: std::collections::HashMap::new(),
        is_symlink: true,
        is_junction: false,
        link_target: Some("target".to_string()),
        has_xattrs: false,
        is_package: false,
        link_target_is_dir: false,
        is_cloud_placeholder: false,
        tags: Vec::new(),
    };
    assert_eq!(entry_link_badge(&entry), Some("↗"));
    assert_eq!(entry_detail(&entry, true, true), "Symlink");

    entry.is_junction = true;
    assert_eq!(entry_link_badge(&entry), Some("⤴"));
    assert_eq!(entry_detail(&entry, true, true), "Junction");
}

#[test]
fn icon_cache_deduplicates_file_kinds_but_tracks_source_specific_identity() {
    let mut first = absolute_entry(PathBuf::from("first.txt"));
    let mut second = absolute_entry(PathBuf::from("second.txt"));
    second.size = 42;
    second.modified = UNIX_EPOCH + Duration::from_secs(10);
    assert_eq!(
        EntryIconKey::for_entry(&first),
        EntryIconKey::for_entry(&second),
        "associated file icons should be shared by extension"
    );

    // Windows executables and macOS applications carry their own icons.
    if cfg!(target_os = "macos") {
        first.path = PathBuf::from("Tool.app");
        first.is_dir = true;
        first.is_package = true;
        second.path = first.path.clone();
        second.is_dir = true;
        second.is_package = true;
    } else {
        first.path = PathBuf::from("tool.exe");
        second.path = first.path.clone();
    }
    assert_ne!(
        EntryIconKey::for_entry(&first),
        EntryIconKey::for_entry(&second)
    );
    first.is_dir = false;
    first.is_package = false;

    first.is_symlink = true;
    first.path = PathBuf::from("linked.txt");
    let original = EntryIconKey::for_entry(&first);
    first.modified = UNIX_EPOCH + Duration::from_secs(20);
    assert_ne!(original, EntryIconKey::for_entry(&first));
}

#[gpui::test]
fn list_custom_columns_render_sort_and_reflow_at_supported_window_sizes(cx: &mut TestAppContext) {
    let directory = fixture_dir();
    let mut alpha = absolute_entry(directory.join("alpha.txt"));
    alpha.custom = HashMap::from([
        ("status".to_string(), serde_json::json!("Done")),
        ("priority".to_string(), serde_json::json!(2)),
        ("type".to_string(), serde_json::json!("Document")),
        ("category".to_string(), serde_json::json!("Work")),
        ("tags".to_string(), serde_json::json!(["review"])),
    ]);
    let mut beta = absolute_entry(directory.join("beta.txt"));
    beta.custom = HashMap::from([
        ("status".to_string(), serde_json::json!("Blocked")),
        ("priority".to_string(), serde_json::json!(1)),
        ("type".to_string(), serde_json::json!("Code")),
        ("category".to_string(), serde_json::json!("Project")),
    ]);
    let mut gamma = absolute_entry(directory.join("gamma.txt"));
    gamma
        .custom
        .insert("priority".to_string(), serde_json::json!(3));

    let (view, window) = cx.add_window_view(|_, cx| {
        DirectoryWindow::new(directory.clone(), NativeServices::default(), cx)
    });
    view.update(window, |view, cx| {
        view.visuals.icon_loading_enabled = false;
        view.browser.replace_entries(vec![gamma, alpha, beta]);
        view.listing.state = ListingState::Ready;
        cx.notify();
    });

    window.simulate_resize(gpui::size(px(1040.0), px(720.0)));
    window.run_until_parked();
    for selector in [
        "sort-custom-category",
        "sort-custom-priority",
        "sort-custom-status",
        "sort-custom-type",
        "entry-0-custom-category",
        "entry-0-custom-priority",
        "entry-0-custom-status",
        "entry-0-custom-type",
    ] {
        assert!(
            window.debug_bounds(selector).is_some(),
            "missing custom-column surface {selector}"
        );
    }
    assert!(window.debug_bounds("sort-custom-tags").is_none());
    let narrow_width = f32::from(
        window
            .debug_bounds("sort-custom-status")
            .unwrap()
            .size
            .width,
    );
    assert!((48.0..=160.0).contains(&narrow_width));
    assert_eq!(
        window
            .debug_bounds("sort-custom-status")
            .unwrap()
            .size
            .width,
        window
            .debug_bounds("entry-0-custom-status")
            .unwrap()
            .size
            .width
    );

    let status_header = window.debug_bounds("sort-custom-status").unwrap().center();
    window.simulate_click(status_header, gpui::Modifiers::default());
    window.run_until_parked();
    view.update(window, |view, _| {
        assert_eq!(
            view.browser.sort_key(),
            SortKey::Custom("status".to_string())
        );
        assert_eq!(
            view.browser
                .visible_entries()
                .iter()
                .map(|entry| file_name(entry))
                .collect::<Vec<_>>(),
            ["beta.txt", "alpha.txt", "gamma.txt"]
        );
    });
    window.simulate_click(status_header, gpui::Modifiers::default());
    window.run_until_parked();
    view.update(window, |view, _| {
        assert_eq!(view.browser.sort_direction(), SortDirection::Descending);
        assert_eq!(
            view.browser
                .visible_entries()
                .iter()
                .map(|entry| file_name(entry))
                .collect::<Vec<_>>(),
            ["gamma.txt", "alpha.txt", "beta.txt"]
        );
    });

    window.simulate_resize(gpui::size(px(1200.0), px(720.0)));
    window.run_until_parked();
    let wide_width = f32::from(
        window
            .debug_bounds("sort-custom-status")
            .unwrap()
            .size
            .width,
    );
    assert!(wide_width > narrow_width);
    assert!(wide_width <= 160.0);
    let wide_name_width = f32::from(window.debug_bounds("sort-name").unwrap().size.width);
    assert!(
        wide_name_width >= 170.0,
        "wide custom-column layouts must preserve the legacy-priority Name column: {wide_name_width}"
    );

    remove_fixture(&directory);
}

#[test]
fn responsive_grid_metrics_match_legacy_width_height_and_gap_rules() {
    let narrow = grid_layout_metrics(610.0, 140, Density::Comfortable, 1.0);
    assert_eq!(narrow.columns, 4);
    assert_eq!(narrow.item_width, 140.0);
    // Thumbnail, two 23px name lines, a 19px detail line, two 4px gaps, the
    // border and 8px of breathing room.
    assert_eq!(narrow.item_height, 155.0);
    assert_eq!(narrow.gap, 12.0);
    assert_eq!(narrow.row_height, 167.0);

    // Wide cards keep the legacy aspect ratio once it exceeds the content.
    let roomy = grid_layout_metrics(1_010.0, 240, Density::Comfortable, 1.0);
    assert_eq!(roomy.item_height, 204.0);

    // Larger UI scales grow the card with its text.
    let scaled = grid_layout_metrics(1_010.0, 140, Density::Comfortable, 1.4);
    assert!(scaled.item_height > narrow.item_height * 1.3);

    let wide = grid_layout_metrics(1_010.0, 140, Density::Comfortable, 1.0);
    assert_eq!(wide.columns, 6);
    let compact_scaled = grid_layout_metrics(1_010.0, 140, Density::Compact, 1.4);
    assert_eq!(compact_scaled.gap, 11.0);
    assert_eq!(compact_scaled.columns, 6);
    assert_eq!(
        grid_layout_metrics(80.0, 260, Density::Compact, 1.0).columns,
        1
    );
}

#[test]
fn grid_marquee_geometry_uses_inclusive_card_intersection_and_edge_scroll_zones() {
    let metrics = grid_layout_metrics(304.0, 140, Density::Comfortable, 1.0);
    assert_eq!(metrics.columns, 2);
    assert_eq!(
        grid_marquee_hit_indices(
            GridRect::between(
                GridPoint { x: 0.0, y: 0.0 },
                GridPoint { x: 160.0, y: 100.0 },
            ),
            6,
            metrics,
        ),
        vec![0, 1],
        "touching the second card edge counts as an intersection"
    );
    assert_eq!(
        grid_marquee_hit_indices(
            GridRect::between(
                GridPoint {
                    x: 8.0,
                    y: metrics.item_height,
                },
                GridPoint {
                    x: 148.0,
                    y: metrics.row_height,
                },
            ),
            6,
            metrics,
        ),
        vec![0, 2],
        "the legacy inclusive AABB rule includes both touching rows"
    );
    assert_eq!(selection_marquee_scroll_delta(39.0, 500.0), 10.0);
    assert_eq!(selection_marquee_scroll_delta(250.0, 500.0), 0.0);
    assert_eq!(selection_marquee_scroll_delta(461.0, 500.0), -10.0);

    assert_eq!(
        row_marquee_hit_indices(
            GridRect::between(
                GridPoint { x: 0.0, y: 31.0 },
                GridPoint { x: 200.0, y: 65.0 },
            ),
            5,
            32.0,
            280.0,
        ),
        vec![0, 1, 2],
        "row marquee uses the same inclusive intersection rule"
    );

    let mut marquee = SelectionMarquee {
        start_window: GridPoint { x: 20.0, y: 20.0 },
        start_content: GridPoint { x: 20.0, y: 20.0 },
        current_content: GridPoint { x: 20.0, y: 20.0 },
        activated: false,
        additive: false,
        layout: MarqueeLayout::Grid(metrics),
        initial_selection: BTreeSet::new(),
        paths: Vec::new(),
    };
    marquee.update(
        GridPoint { x: 24.0, y: 24.0 },
        GridPoint { x: 24.0, y: 24.0 },
    );
    assert!(!marquee.activated);
    marquee.update(
        GridPoint { x: 25.0, y: 24.0 },
        GridPoint { x: 25.0, y: 24.0 },
    );
    assert!(marquee.activated);
}

#[test]
fn grid_thumbnail_matrix_matches_legacy_and_keys_track_source_identity() {
    for extension in [
        "png", "jpg", "jpeg", "gif", "bmp", "webp", "svg", "svgz", "tif", "tiff", "ico", "tga",
        "dds", "hdr", "pnm", "pbm", "pgm", "ppm", "pam", "qoi", "mp4", "webm", "m4v", "mov", "avi",
        "mkv", "wmv", "flv", "m2ts", "mts", "mpeg", "mpg", "3gp", "glb", "gltf", "obj", "stl",
        "ply", "3mf", "fbx",
    ] {
        let entry = absolute_entry(PathBuf::from(format!("media.{extension}")));
        assert!(
            entry_supports_grid_thumbnail(&entry),
            "{extension} should use a Grid thumbnail"
        );
    }
    for extension in ["txt", "key", "zip"] {
        let entry = absolute_entry(PathBuf::from(format!("other.{extension}")));
        assert!(
            !entry_supports_grid_thumbnail(&entry),
            "{extension} should retain its icon"
        );
    }
    // Quick Look thumbnails these on macOS; elsewhere they keep their icon.
    for extension in ["heic", "psd", "pdf", "docx", "pages", "otf", "usdz"] {
        let entry = absolute_entry(PathBuf::from(format!("document.{extension}")));
        assert_eq!(
            entry_supports_grid_thumbnail(&entry),
            cfg!(target_os = "macos"),
            "{extension}"
        );
    }

    let mut entry = absolute_entry(PathBuf::from("photo.png"));
    let original = EntryThumbnailKey::for_entry(&entry, 256);
    entry.size = 42;
    assert_ne!(original, EntryThumbnailKey::for_entry(&entry, 256));
    entry.size = 0;
    entry.modified = UNIX_EPOCH + Duration::from_secs(1);
    assert_ne!(original, EntryThumbnailKey::for_entry(&entry, 256));
    entry.modified = UNIX_EPOCH;
    assert_ne!(original, EntryThumbnailKey::for_entry(&entry, 512));

    entry.is_symlink = true;
    assert!(!entry_supports_grid_thumbnail(&entry));
    entry.is_symlink = false;
    entry.is_junction = true;
    assert!(!entry_supports_grid_thumbnail(&entry));
    entry.is_junction = false;
    entry.is_cloud_placeholder = true;
    assert!(
        !entry_supports_grid_thumbnail(&entry),
        "rendering a cloud placeholder would download it"
    );
    entry.is_cloud_placeholder = false;
    entry.is_dir = true;
    assert!(!entry_supports_grid_thumbnail(&entry));
}

#[cfg(target_os = "macos")]
#[test]
fn macos_icon_keys_give_packages_aliases_and_special_folders_their_own_icon() {
    let source_specific =
        |entry: &FileEntry| matches!(EntryIconKey::for_entry(entry), EntryIconKey::Source { .. });
    let mut app = absolute_entry(PathBuf::from("/Applications/Safari.app"));
    app.is_dir = true;
    app.is_package = true;
    assert!(source_specific(&app));

    let home = dirs::home_dir().unwrap();
    let mut downloads = absolute_entry(home.join("Downloads"));
    downloads.is_dir = true;
    assert!(source_specific(&downloads));
    let mut project = absolute_entry(home.join("Downloads/project"));
    project.is_dir = true;
    assert_eq!(EntryIconKey::for_entry(&project), EntryIconKey::Folder);

    let mut alias = absolute_entry(PathBuf::from("/tmp/Report alias"));
    alias.has_xattrs = true;
    assert!(source_specific(&alias));

    // Windows-only icon sources share their kind's icon on macOS.
    let tool = absolute_entry(PathBuf::from("/tmp/tool.exe"));
    assert_eq!(
        EntryIconKey::for_entry(&tool),
        EntryIconKey::FileKind("exe".to_string())
    );
}

#[gpui::test]
fn grid_thumbnails_render_real_image_and_video_with_recoverable_failure(cx: &mut TestAppContext) {
    let directory = fixture_dir();
    let image_path = directory.join("photo.png");
    let malformed_path = directory.join("malformed.png");
    let video_path = directory.join("clip.mp4");
    write_test_png(&image_path, 320, 180, [48, 132, 224, 255]);
    fs::write(&malformed_path, b"not an image").unwrap();

    let ffmpeg_available = std::process::Command::new("ffmpeg")
        .arg("-version")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|status| status.success());
    if ffmpeg_available {
        let generated = std::process::Command::new("ffmpeg")
            .args([
                "-nostdin",
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc=size=160x90:rate=15",
                "-t",
                "1",
                "-c:v",
                "mpeg4",
                "-pix_fmt",
                "yuv420p",
                "-y",
            ])
            .arg(&video_path)
            .status()
            .unwrap();
        assert!(generated.success());
    }

    let mut entries = vec![
        metadata_entry(image_path.clone()),
        metadata_entry(malformed_path.clone()),
    ];
    if ffmpeg_available {
        entries.push(metadata_entry(video_path.clone()));
    }
    let services = NativeServices::new(ResourcePaths::test(&directory));
    let (view, cx) =
        cx.add_window_view(|_, cx| DirectoryWindow::new(directory.clone(), services, cx));
    view.update(cx, |view, cx| {
        view.visuals.thumbnail_loading_enabled = true;
        view.browser.set_view_mode(ViewMode::Grid);
        view.browser.replace_entries(entries);
        view.listing.state = ListingState::Ready;
        cx.notify();
    });

    cx.draw(
        gpui::point(px(0.0), px(0.0)),
        gpui::size(px(800.0), px(600.0)),
        |_, _| view.clone().into_element(),
    );
    let poll_deadline = Instant::now() + POLL_TIMEOUT;
    while Instant::now() < poll_deadline {
        cx.run_until_parked();
        if view.update(cx, |view, _| {
            view.visuals.thumbnail_active == 0
                && view.visuals.thumbnail_queue.is_empty()
                && view
                    .visuals
                    .thumbnails
                    .values()
                    .all(|state| !matches!(state, EntryThumbnailState::Loading))
        }) {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }

    let cached_image = view.update(cx, |view, _| {
        assert_eq!(view.visuals.thumbnail_active, 0);
        assert!(view.visuals.thumbnail_queue.is_empty());
        assert!(view.visuals.thumbnails.len() <= ENTRY_THUMBNAIL_CACHE_LIMIT);
        let state_for = |path: &Path| {
            view.visuals
                .thumbnails
                .iter()
                .find(|(key, _)| key.path == path)
                .map(|(_, state)| state.clone())
                .expect("thumbnail state")
        };
        let EntryThumbnailState::Ready(cached_image) = state_for(&image_path) else {
            panic!("real PNG should render a thumbnail");
        };
        assert!(cached_image.is_file());
        assert_eq!(state_for(&malformed_path), EntryThumbnailState::Failed);
        if ffmpeg_available {
            assert!(matches!(
                state_for(&video_path),
                EntryThumbnailState::Ready(path) if path.is_file()
            ));
        }
        cached_image
    });

    cx.draw(
        gpui::point(px(0.0), px(0.0)),
        gpui::size(px(1200.0), px(720.0)),
        |_, _| view.clone().into_element(),
    );
    let failed_card = cx
        .debug_bounds("thumbnail-failed-card")
        .expect("failed thumbnail card");
    let failed_primary = cx
        .debug_bounds("thumbnail-failed-primary")
        .expect("failed thumbnail first line");
    let failed_secondary = cx
        .debug_bounds("thumbnail-failed-secondary")
        .expect("failed thumbnail second line");
    assert!(failed_card.contains(&failed_primary.center()));
    assert!(failed_card.contains(&failed_secondary.center()));
    assert!(failed_primary.center().y < failed_secondary.center().y);
    view.update(cx, |view, _| {
        assert!(view.visuals.thumbnail_queue.is_empty());
        assert!(view.visuals.thumbnails.iter().any(|(key, state)| {
            key.path == image_path
                && matches!(state, EntryThumbnailState::Ready(path) if path == &cached_image)
        }));
    });

    remove_fixture(&directory);
}

#[gpui::test]
fn grid_thumbnail_cache_holds_every_visible_cell_without_reloading(cx: &mut TestAppContext) {
    let resources = fixture_dir();
    let entries: Vec<_> = (0..600)
        .map(|index| absolute_entry(PathBuf::from("fixture").join(format!("photo-{index}.png"))))
        .collect();
    let services = NativeServices::new(ResourcePaths::test(&resources));
    let (view, cx) =
        cx.add_window_view(|_, cx| DirectoryWindow::new(PathBuf::from("fixture"), services, cx));
    view.update(cx, |view, cx| {
        view.visuals.thumbnail_loading_enabled = true;
        view.settings.appearance.grid_min_width = 120;
        view.browser.set_view_mode(ViewMode::Grid);
        view.browser.replace_entries(entries);
        view.listing.state = ListingState::Ready;
        cx.notify();
    });
    let size = gpui::size(px(2400.0), px(1600.0));
    cx.simulate_resize(size);
    let draw = |cx: &mut gpui::VisualTestContext| {
        cx.draw(gpui::point(px(0.0), px(0.0)), size, |_, _| {
            view.clone().into_element()
        });
    };
    draw(cx);
    let (visible, cached) = view.update(cx, |view, _| {
        let visible = view.last_rendered_items;
        assert!(
            visible > ENTRY_THUMBNAIL_CACHE_LIMIT,
            "the grid must show more cells ({visible}) than the minimum cache size"
        );
        assert!(view.visuals.thumbnails.capacity() >= visible * 2);
        // Every visible cell keeps its entry: none was evicted to make room.
        assert!(view.visuals.thumbnails.len() >= visible);
        (visible, view.visuals.thumbnails.len())
    });
    // Redrawing the same cells finds them all cached: nothing is re-queued.
    draw(cx);
    view.update(cx, |view, _| {
        assert_eq!(view.last_rendered_items, visible);
        assert_eq!(view.visuals.thumbnails.len(), cached);
        assert!(view.visuals.thumbnail_queue.len() + view.visuals.thumbnail_active <= cached);
        // Loads that finish after this are discarded without redrawing.
        view.clear_entry_visuals();
    });
    remove_fixture(&resources);
}

#[gpui::test]
fn grid_resize_reflows_columns_and_keyboard_navigation_uses_live_rows(cx: &mut TestAppContext) {
    let directory = fixture_dir();
    let entries = (0..20)
        .map(|index| absolute_entry(directory.join(format!("{index:02}.txt"))))
        .collect();
    let services = NativeServices::new(ResourcePaths::test(&directory));
    let (view, cx) =
        cx.add_window_view(|_, cx| DirectoryWindow::new(directory.clone(), services, cx));
    view.update(cx, |view, cx| {
        view.browser.set_view_mode(ViewMode::Grid);
        view.browser.replace_entries(entries);
        view.listing.state = ListingState::Ready;
        cx.notify();
    });

    let window = cx.windows()[0];
    cx.simulate_window_resize(window, gpui::size(px(800.0), px(600.0)));
    cx.run_until_parked();
    cx.draw(
        gpui::point(px(0.0), px(0.0)),
        gpui::size(px(800.0), px(600.0)),
        |_, _| view.clone().into_element(),
    );
    view.update(cx, |view, cx| {
        assert_eq!(view.layout.grid_columns, 3);
        view.select_next(cx);
        view.select_next(cx);
        assert_eq!(
            view.browser.selected_path(),
            Some(directory.join("03.txt").as_path())
        );
    });

    cx.simulate_window_resize(window, gpui::size(px(1200.0), px(720.0)));
    cx.run_until_parked();
    cx.draw(
        gpui::point(px(0.0), px(0.0)),
        gpui::size(px(1200.0), px(720.0)),
        |_, _| view.clone().into_element(),
    );
    view.update(cx, |view, cx| {
        assert_eq!(view.layout.grid_columns, 6);
        view.select_next(cx);
        assert_eq!(
            view.browser.selected_path(),
            Some(directory.join("09.txt").as_path())
        );
        view.column_left(cx);
        assert_eq!(
            view.browser.selected_path(),
            Some(directory.join("08.txt").as_path())
        );
        view.column_right(cx);
        assert_eq!(
            view.browser.selected_path(),
            Some(directory.join("09.txt").as_path())
        );
        view.select_next_range(cx);
        assert_eq!(
            view.browser.selected_path(),
            Some(directory.join("15.txt").as_path())
        );
        assert_eq!(view.browser.selection_count(), 7);

        view.settings.appearance.grid_min_width = 260;
        cx.notify();
    });
    cx.run_until_parked();
    cx.draw(
        gpui::point(px(0.0), px(0.0)),
        gpui::size(px(1200.0), px(720.0)),
        |_, _| view.clone().into_element(),
    );
    view.update(cx, |view, _| assert_eq!(view.layout.grid_columns, 3));

    remove_fixture(&directory);
}

#[gpui::test]
fn grid_pointer_marquee_selects_adds_clears_and_cancels_on_resize(cx: &mut TestAppContext) {
    let directory = fixture_dir();
    let entries: Vec<_> = (0..20)
        .map(|index| absolute_entry(directory.join(format!("{index:02}.txt"))))
        .collect();
    let services = NativeServices::new(ResourcePaths::test(&directory));
    let (view, window) =
        cx.add_window_view(|_, cx| DirectoryWindow::new(directory.clone(), services, cx));
    view.update(window, |view, cx| {
        view.browser.set_view_mode(ViewMode::Grid);
        view.browser.replace_entries(entries);
        view.listing.state = ListingState::Ready;
        cx.notify();
    });
    window.simulate_resize(gpui::size(px(800.0), px(600.0)));
    window.run_until_parked();

    let surface = window
        .debug_bounds("grid-marquee-surface")
        .expect("rendered Grid marquee surface");
    let start = gpui::point(surface.left() + px(2.0), surface.top() + px(60.0));
    let end = gpui::point(surface.left() + px(300.0), surface.top() + px(100.0));
    window.simulate_mouse_down(start, MouseButton::Left, gpui::Modifiers::default());
    window.simulate_mouse_move(end, Some(MouseButton::Left), gpui::Modifiers::default());
    view.update(window, |view, _| {
        assert!(
            view.pointer
                .selection_marquee
                .as_ref()
                .is_some_and(|drag| drag.activated)
        );
        assert_eq!(view.browser.selection_count(), 2);
        assert!(view.browser.is_selected(&directory.join("00.txt")));
        assert!(view.browser.is_selected(&directory.join("01.txt")));
    });
    window.run_until_parked();
    assert!(window.debug_bounds("selection-marquee-overlay").is_some());
    window.simulate_mouse_up(end, MouseButton::Left, gpui::Modifiers::default());
    view.update(window, |view, _| {
        assert!(view.pointer.selection_marquee.is_none());
        assert_eq!(view.browser.selection_count(), 2);
    });

    view.update(window, |view, cx| {
        view.browser.select(directory.join("02.txt"));
        cx.notify();
    });
    let additive = gpui::Modifiers {
        control: true,
        ..gpui::Modifiers::default()
    };
    window.simulate_mouse_down(start, MouseButton::Left, additive);
    window.simulate_mouse_move(end, Some(MouseButton::Left), additive);
    window.simulate_mouse_up(end, MouseButton::Left, additive);
    view.update(window, |view, _| {
        assert_eq!(view.browser.selection_count(), 3);
        assert!(view.browser.is_selected(&directory.join("02.txt")));
    });

    window.simulate_mouse_down(start, MouseButton::Left, gpui::Modifiers::default());
    window.simulate_mouse_up(start, MouseButton::Left, gpui::Modifiers::default());
    view.update(window, |view, _| {
        assert_eq!(view.browser.selection_count(), 0);
        assert!(view.pointer.selection_marquee.is_none());
    });

    let scroll_handle = view.update(window, |view, _| {
        view.listing.scroll_handle.0.borrow().base_handle.clone()
    });
    scroll_handle.set_offset(gpui::point(px(0.0), px(0.0)));
    let edge_start = gpui::point(surface.left() + px(2.0), surface.top() + px(100.0));
    let edge_end = gpui::point(surface.left() + px(2.0), surface.bottom() - px(2.0));
    window.simulate_mouse_down(edge_start, MouseButton::Left, gpui::Modifiers::default());
    window.simulate_mouse_move(
        edge_end,
        Some(MouseButton::Left),
        gpui::Modifiers::default(),
    );
    assert_eq!(scroll_handle.offset().y, px(-10.0));
    window.simulate_mouse_up(edge_end, MouseButton::Left, gpui::Modifiers::default());
    scroll_handle.set_offset(gpui::point(px(0.0), px(0.0)));

    window.simulate_mouse_down(start, MouseButton::Left, gpui::Modifiers::default());
    window.simulate_mouse_move(
        gpui::point(surface.left() + px(100.0), surface.top() + px(100.0)),
        Some(MouseButton::Left),
        gpui::Modifiers::default(),
    );
    view.update(window, |view, _| {
        assert!(view.pointer.selection_marquee.is_some())
    });
    window.simulate_resize(gpui::size(px(1200.0), px(720.0)));
    window.run_until_parked();
    window.draw(
        gpui::point(px(0.0), px(0.0)),
        gpui::size(px(1200.0), px(720.0)),
        |_, _| view.clone().into_element(),
    );
    view.update(window, |view, _| {
        assert_eq!(view.layout.grid_columns, 6);
        assert!(view.pointer.selection_marquee.is_none());
    });

    remove_fixture(&directory);
}

#[gpui::test]
fn listing_views_share_bounded_native_icon_loading_and_keep_fallbacks(cx: &mut TestAppContext) {
    let directory = fixture_dir();
    let folder = directory.join("folder");
    let first_text = directory.join("first.txt");
    let second_text = directory.join("second.txt");
    let executable = directory.join("tool.exe");
    fs::create_dir(&folder).unwrap();
    fs::write(&first_text, "one").unwrap();
    fs::write(&second_text, "two").unwrap();
    fs::write(&executable, "not a real executable").unwrap();

    let mut entries = vec![
        absolute_entry(folder),
        absolute_entry(first_text),
        absolute_entry(second_text),
        absolute_entry(executable),
    ];
    entries[0].is_dir = true;
    entries[1].size = 3;
    entries[2].size = 3;
    entries[3].size = 21;
    let services = NativeServices::new(ResourcePaths::test(&directory));
    let (view, cx) =
        cx.add_window_view(|_, cx| DirectoryWindow::new(directory.clone(), services, cx));
    view.update(cx, |view, cx| {
        view.visuals.icon_loading_enabled = true;
        view.browser.replace_entries(entries.clone());
        view.listing.state = ListingState::Ready;
        cx.notify();
    });

    for _ in 0..2 {
        cx.draw(
            gpui::point(px(0.0), px(0.0)),
            gpui::size(px(800.0), px(600.0)),
            |_, _| view.clone().into_element(),
        );
    }
    let icon_loading_deadline = Instant::now() + Duration::from_secs(35);
    while Instant::now() < icon_loading_deadline {
        cx.run_until_parked();
        if view.update(cx, |view, _| {
            view.visuals.icon_active == 0
                && view.visuals.icon_queue.is_empty()
                && view
                    .visuals
                    .icons
                    .values()
                    .all(|icon| matches!(icon, EntryIconState::Ready(_)))
        }) {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }

    view.update(cx, |view, _| {
        assert_eq!(view.visuals.icons.len(), 3, "text icons should deduplicate");
        assert!(view.visuals.icons.len() <= ENTRY_ICON_CACHE_LIMIT);
        assert!(
            view.visuals.icons.values().all(|icon| match icon {
                EntryIconState::Ready(Some(path)) => path.is_file(),
                EntryIconState::Ready(None) => true,
                EntryIconState::Loading => false,
            }),
            "icon loading should finish with a valid native artifact or fallback"
        );
    });

    view.update(cx, |view, cx| {
        view.browser.set_view_mode(ViewMode::Grid);
        cx.notify();
    });
    cx.draw(
        gpui::point(px(0.0), px(0.0)),
        gpui::size(px(800.0), px(600.0)),
        |_, _| view.clone().into_element(),
    );
    view.update(cx, |view, cx| {
        view.browser.set_view_mode(ViewMode::Column);
        view.column_view.columns = ColumnState::new(&directory);
        assert!(view.column_view.columns.apply_listed(&directory, entries));
        cx.notify();
    });
    cx.draw(
        gpui::point(px(0.0), px(0.0)),
        gpui::size(px(800.0), px(600.0)),
        |_, _| view.clone().into_element(),
    );
    view.update(cx, |view, _| assert_eq!(view.visuals.icons.len(), 3));

    remove_fixture(&directory);
}

#[test]
fn fallback_file_icon_pack_covers_every_semantic_family() {
    let cases = [
        ("photo.jpeg", FallbackFileIconKind::Image, "IMG"),
        ("song.flac", FallbackFileIconKind::Audio, "AUD"),
        ("movie.mov", FallbackFileIconKind::Video, "VID"),
        ("bundle.7z", FallbackFileIconKind::Archive, "ZIP"),
        ("source.rs", FallbackFileIconKind::Code, "DEV"),
        ("manual.pdf", FallbackFileIconKind::Pdf, "PDF"),
        ("letter.docx", FallbackFileIconKind::Document, "DOC"),
        ("budget.xlsx", FallbackFileIconKind::Spreadsheet, "XLS"),
        ("deck.pptx", FallbackFileIconKind::Presentation, "PPT"),
        ("notes.txt", FallbackFileIconKind::Generic, "TXT"),
        ("LICENSE", FallbackFileIconKind::Generic, "FILE"),
    ];

    for (name, expected_kind, expected_label) in cases {
        let spec = fallback_file_icon_spec(Path::new(name), true);
        assert_eq!(spec.kind, expected_kind, "wrong icon family for {name}");
        assert_eq!(spec.label, expected_label, "wrong icon label for {name}");
    }
}

#[gpui::test]
fn fallback_icon_pack_renders_every_family_in_the_listing(cx: &mut TestAppContext) {
    let root = PathBuf::from("fallback-icon-pack");
    let mut entries = vec![
        absolute_entry(root.join("folder")),
        absolute_entry(root.join("photo.jpeg")),
        absolute_entry(root.join("song.flac")),
        absolute_entry(root.join("movie.mov")),
        absolute_entry(root.join("bundle.7z")),
        absolute_entry(root.join("source.rs")),
        absolute_entry(root.join("manual.pdf")),
        absolute_entry(root.join("letter.docx")),
        absolute_entry(root.join("budget.xlsx")),
        absolute_entry(root.join("deck.pptx")),
        absolute_entry(root.join("notes.txt")),
    ];
    entries[0].is_dir = true;

    let (view, window) = cx.add_window_view(|window, cx| {
        let mut view = DirectoryWindow::new(root, NativeServices::default(), cx);
        view.visuals.icon_loading_enabled = false;
        view.browser.replace_entries(entries);
        view.listing.state = ListingState::Ready;
        window.focus(&view.focus_handle, cx);
        view
    });
    window.simulate_resize(gpui::size(px(900.0), px(720.0)));
    window.run_until_parked();

    for (family, selector) in [
        ("folder", "fallback-icon-folder"),
        ("image", "fallback-icon-image"),
        ("audio", "fallback-icon-audio"),
        ("video", "fallback-icon-video"),
        ("archive", "fallback-icon-archive"),
        ("code", "fallback-icon-code"),
        ("pdf", "fallback-icon-pdf"),
        ("document", "fallback-icon-document"),
        ("spreadsheet", "fallback-icon-spreadsheet"),
        ("presentation", "fallback-icon-presentation"),
        ("generic", "fallback-icon-generic"),
    ] {
        assert!(
            window.debug_bounds(selector).is_some(),
            "missing rendered fallback icon family {family}"
        );
    }

    drop(view);
}

#[gpui::test]
fn restored_column_mode_starts_column_listings_instead_of_list_loading(cx: &mut TestAppContext) {
    let relative_root = PathBuf::from(format!(
        "explorie-column-start-{}-{}",
        std::process::id(),
        Uuid::new_v4()
    ));
    let relative = (1..=7).fold(relative_root.clone(), |path, index| {
        path.join(format!("level-{index}"))
    });
    fs::create_dir_all(&relative).unwrap();
    fs::write(relative.join("visible.txt"), "visible").unwrap();
    let services = NativeServices::new(ResourcePaths::test(&relative_root));
    let (view, cx) =
        cx.add_window_view(|_, cx| DirectoryWindow::new(relative.clone(), services, cx));
    view.update(cx, |view, cx| {
        view.browser.set_view_mode(ViewMode::Column);
        view.start_listing(cx);
    });

    let poll_deadline = Instant::now() + POLL_TIMEOUT;
    while Instant::now() < poll_deadline {
        cx.run_until_parked();
        if view.update(cx, |view, _| {
            view.column_view
                .columns
                .columns()
                .last()
                .is_some_and(|column| {
                    !column.loading()
                        && column
                            .visible_entries(&view.browser)
                            .iter()
                            .any(|entry| entry.path.ends_with("visible.txt"))
                })
        }) {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }

    view.update(cx, |view, _| {
        let column = view.column_view.columns.columns().last().unwrap();
        assert!(!column.loading());
        assert!(
            column
                .visible_entries(&view.browser)
                .iter()
                .any(|entry| entry.path.ends_with("visible.txt"))
        );
    });
    for _ in 0..2 {
        cx.draw(
            gpui::point(px(0.0), px(0.0)),
            gpui::size(px(800.0), px(600.0)),
            |_, _| view.clone().into_element(),
        );
    }
    view.update(cx, |view, _| {
            let offset = view.column_view.strip_scroll.offset();
            let max_offset = view.column_view.strip_scroll.max_offset();
            let bounds = view.column_view.strip_scroll.bounds();
            let first = view.column_view.strip_scroll.bounds_for_item(0);
            let last = view
                .column_view.strip_scroll
                .bounds_for_item(view.column_view.columns.columns().len() - 1);
            assert!(
                offset.x < px(0.0),
                "restored Column view should reveal its active leaf: offset={offset:?}, max={max_offset:?}, bounds={bounds:?}, first={first:?}, last={last:?}, attempts={}",
                view.column_view.scroll_to_leaf_attempts
            );
        });
    remove_fixture(&relative_root);
}

#[gpui::test]
fn hundred_thousand_selected_entries_render_without_building_drag_payloads(
    cx: &mut TestAppContext,
) {
    let entries: Vec<_> = (0..100_000)
        .map(|index| FileEntry {
            id: Uuid::new_v4(),
            path: PathBuf::from("fixture").join(format!("file-{index:05}.txt")),
            size: index,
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
        })
        .collect();
    let (view, cx) = cx.add_window_view(|_, cx| {
        DirectoryWindow::new(PathBuf::from("fixture"), NativeServices::default(), cx)
    });
    view.update(cx, |view, cx| {
        view.browser.replace_entries(entries);
        view.browser.select_all();
        view.browser.set_sort(SortKey::Size);
        assert_eq!(view.browser.selection_count(), 100_000);
        view.listing.state = ListingState::Ready;
        cx.notify();
    });

    for mode in [ViewMode::List, ViewMode::Grid] {
        view.update(cx, |view, cx| {
            view.browser.set_view_mode(mode);
            cx.notify();
        });
        MULTI_FILE_DRAG_BUILDS.with(|count| count.set(0));
        cx.draw(
            gpui::point(px(0.0), px(0.0)),
            gpui::size(px(800.0), px(600.0)),
            |_, _| view.clone().into_element(),
        );
        view.update(cx, |view, _| {
            assert_eq!(view.browser.selection_count(), 100_000);
            assert!(
                (1..200).contains(&view.last_rendered_items),
                "{mode:?} rendered {} items",
                view.last_rendered_items
            );
        });
        assert_eq!(MULTI_FILE_DRAG_BUILDS.with(Cell::get), 0);
    }
}

#[gpui::test]
#[ignore = "explicit large-selection native render benchmark"]
fn records_large_selection_render_baselines(cx: &mut TestAppContext) {
    for count in [10_000, 100_000] {
        for mode in [ViewMode::List, ViewMode::Grid] {
            let entries = (0..count)
                .map(|index| {
                    absolute_entry(PathBuf::from("fixture").join(format!("file-{index:06}.txt")))
                })
                .collect();
            let (view, window) = cx.add_window_view(|_, cx| {
                DirectoryWindow::new(PathBuf::from("fixture"), NativeServices::default(), cx)
            });
            view.update(window, |view, cx| {
                view.browser.replace_entries(entries);
                view.browser.set_view_mode(mode);
                view.browser.select_all();
                view.listing.state = ListingState::Ready;
                cx.notify();
            });
            MULTI_FILE_DRAG_BUILDS.with(|count| count.set(0));
            let started = Instant::now();
            window.draw(
                point(px(0.0), px(0.0)),
                gpui::size(px(800.0), px(600.0)),
                |_, _| view.clone().into_element(),
            );
            let first_draw = started.elapsed();
            let mut scroll_draws = Vec::new();
            for index in [100, 200, 300] {
                view.update(window, |view, cx| {
                    view.listing
                        .scroll_handle
                        .scroll_to_item_strict(index, ScrollStrategy::Top);
                    cx.notify();
                });
                let started = Instant::now();
                window.draw(
                    point(px(0.0), px(0.0)),
                    gpui::size(px(800.0), px(600.0)),
                    |_, _| view.clone().into_element(),
                );
                scroll_draws.push(started.elapsed());
                view.update(window, |view, _| {
                    assert!(view.listing.scroll_handle.0.borrow().base_handle.offset().y < px(0.0));
                });
            }
            view.update(window, |view, _| {
                assert_eq!(view.browser.selection_count(), count)
            });
            assert_eq!(MULTI_FILE_DRAG_BUILDS.with(Cell::get), 0);
            eprintln!(
                "{count} selected | {mode:?} | first draw {first_draw:.2?} | scroll draws {scroll_draws:.2?}"
            );

            // One selected row near the end: the status bar resolves the
            // selected entry on every frame.
            view.update(window, |view, cx| {
                view.browser
                    .select(PathBuf::from("fixture").join(format!("file-{:06}.txt", count - 1)));
                cx.notify();
            });
            let mut single_draws = Vec::new();
            for _ in 0..3 {
                view.update(window, |_, cx| cx.notify());
                let started = Instant::now();
                window.draw(
                    point(px(0.0), px(0.0)),
                    gpui::size(px(800.0), px(600.0)),
                    |_, _| view.clone().into_element(),
                );
                single_draws.push(started.elapsed());
            }
            eprintln!("{count} entries, 1 selected | {mode:?} | redraws {single_draws:.2?}");
        }
    }
}

/// Run with `cargo test --locked -p explorie-gpui records_column_view_render_baselines
/// --release -- --ignored --nocapture`. EXPLORIE_BENCH_COUNTS sets the entries per column.
#[gpui::test]
#[ignore = "explicit column-view native render benchmark"]
fn records_column_view_render_baselines(cx: &mut TestAppContext) {
    let counts =
        std::env::var("EXPLORIE_BENCH_COUNTS").unwrap_or_else(|_| "10000,100000".to_string());
    for count in counts
        .split(',')
        .map(|count| count.parse::<usize>().unwrap())
    {
        let root = PathBuf::from("fixture");
        let leaf = root.join("leaf");
        let mut parent_entries: Vec<_> = (0..count)
            .map(|index| {
                let mut entry = absolute_entry(root.join(format!("folder-{index}")));
                entry.is_dir = true;
                entry
            })
            .collect();
        let mut leaf_folder = absolute_entry(leaf.clone());
        leaf_folder.is_dir = true;
        parent_entries.push(leaf_folder);
        let leaf_entries: Vec<_> = (0..count)
            .map(|index| {
                let mut entry = absolute_entry(leaf.join(format!("file-{index}.txt")));
                entry.size = (index % 1_000) as u64;
                entry
            })
            .collect();
        let selected = leaf.join(format!("file-{}.txt", count - 1));
        let (view, window) = cx.add_window_view(|_, cx| {
            DirectoryWindow::new(leaf.clone(), NativeServices::default(), cx)
        });
        view.update(window, |view, cx| {
            view.browser.set_view_mode(ViewMode::Column);
            view.column_view.columns = ColumnState::new(&leaf);
            assert!(view.column_view.columns.apply_listed(&root, parent_entries));
            assert!(
                view.column_view
                    .columns
                    .apply_listed(&leaf, leaf_entries.clone())
            );
            view.column_view
                .scroll_handles
                .resize_with(2, UniformListScrollHandle::new);
            view.browser.replace_entries(leaf_entries);
            view.browser.select(selected.clone());
            view.sync_column_selection_from_browser();
            view.listing.state = ListingState::Ready;
            cx.notify();
        });
        let started = Instant::now();
        window.draw(
            point(px(0.0), px(0.0)),
            gpui::size(px(1200.0), px(800.0)),
            |_, _| view.clone().into_element(),
        );
        let first_draw = started.elapsed();
        let mut idle_draws = Vec::new();
        for _ in 0..3 {
            view.update(window, |_, cx| cx.notify());
            let started = Instant::now();
            window.draw(
                point(px(0.0), px(0.0)),
                gpui::size(px(1200.0), px(800.0)),
                |_, _| view.clone().into_element(),
            );
            idle_draws.push(started.elapsed());
        }
        let mut scroll_draws = Vec::new();
        for index in [100, 200, 300] {
            view.update(window, |view, cx| {
                view.column_view.scroll_handles[1]
                    .scroll_to_item_strict(index, ScrollStrategy::Top);
                cx.notify();
            });
            let started = Instant::now();
            window.draw(
                point(px(0.0), px(0.0)),
                gpui::size(px(1200.0), px(800.0)),
                |_, _| view.clone().into_element(),
            );
            scroll_draws.push(started.elapsed());
        }
        view.update(window, |view, _| {
            assert_eq!(view.effective_selected_paths(), vec![selected.clone()]);
        });
        eprintln!(
            "{count} per column | Column | first draw {first_draw:.2?} | idle redraws {idle_draws:.2?} | scroll draws {scroll_draws:.2?}"
        );
    }
}

#[gpui::test]
fn column_vertical_scroll_does_not_move_the_horizontal_strip(cx: &mut TestAppContext) {
    let root = PathBuf::from("column-scroll");
    let child = root.join("child");
    let leaf = child.join("leaf");
    let mut child_entry = absolute_entry(child.clone());
    child_entry.is_dir = true;
    let mut leaf_entry = absolute_entry(leaf.clone());
    leaf_entry.is_dir = true;
    let leaf_entries = (0..100)
        .map(|index| absolute_entry(leaf.join(format!("{index:03}.txt"))))
        .collect::<Vec<_>>();
    let (view, window) = cx.add_window_view(|window, cx| {
        let mut view = DirectoryWindow::new(leaf.clone(), NativeServices::default(), cx);
        view.browser.set_view_mode(ViewMode::Column);
        view.browser.replace_entries(leaf_entries.clone());
        view.column_view.columns = ColumnState::new(&leaf);
        assert!(
            view.column_view
                .columns
                .apply_listed(&root, vec![child_entry])
        );
        assert!(
            view.column_view
                .columns
                .apply_listed(&child, vec![leaf_entry])
        );
        assert!(view.column_view.columns.apply_listed(&leaf, leaf_entries));
        view.column_view.scroll_handles = view
            .column_view
            .columns
            .columns()
            .iter()
            .map(|_| UniformListScrollHandle::new())
            .collect();
        view.column_view.scroll_to_leaf_attempts = 0;
        view.listing.state = ListingState::Ready;
        window.focus(&view.focus_handle, cx);
        view
    });
    window.simulate_resize(gpui::size(px(800.0), px(600.0)));
    window.run_until_parked();
    assert!(window.debug_bounds("column-entry-selected-0-0").is_some());
    assert!(window.debug_bounds("column-entry-selected-1-0").is_some());

    let strip = view.update(window, |view, _| view.column_view.strip_scroll.clone());
    assert!(strip.max_offset().x > px(0.0));
    let start_x = px(-(f32::from(strip.max_offset().x) / 2.0));
    strip.set_offset(gpui::point(start_x, px(0.0)));
    let column_bounds = window.debug_bounds("column-marquee-surface-2").unwrap();
    window.simulate_event(gpui::ScrollWheelEvent {
        position: column_bounds.center(),
        delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.0), px(-120.0))),
        ..Default::default()
    });

    assert_eq!(strip.offset().x, start_x);
}

#[gpui::test]
fn column_keyboard_navigation_repaints_the_selection_indicator(cx: &mut TestAppContext) {
    cx.update(|cx| {
        cx.bind_keys([KeyBinding::new("down", SelectNext, Some("browser"))]);
    });
    let root = PathBuf::from("column-keyboard");
    let first = absolute_entry(root.join("a.txt"));
    let second = absolute_entry(root.join("b.txt"));
    let entries = vec![first.clone(), second.clone()];
    let (view, window) = cx.add_window_view(|window, cx| {
        let mut view = DirectoryWindow::new(root.clone(), NativeServices::default(), cx);
        view.browser.set_view_mode(ViewMode::Column);
        view.browser.replace_entries(entries.clone());
        view.browser.select(first.path.clone());
        view.column_view.columns = ColumnState::new(&root);
        assert!(view.column_view.columns.apply_listed(&root, entries));
        view.column_view.scroll_handles = vec![UniformListScrollHandle::new()];
        view.sync_column_selection_from_browser();
        view.settings.view.show_preview_panel = false;
        view.preview.state = PreviewState::Closed;
        view.listing.state = ListingState::Ready;
        window.focus(&view.focus_handle, cx);
        view
    });
    window.simulate_resize(gpui::size(px(800.0), px(600.0)));
    window.run_until_parked();
    assert!(window.debug_bounds("column-entry-selected-0-0").is_some());

    window.simulate_keystrokes("down");
    window.run_until_parked();

    view.update(window, |view, _| {
        assert_eq!(view.browser.selected_path(), Some(second.path.as_path()));
        assert!(view.column_view.selection.contains(&second.path));
    });
    assert!(window.debug_bounds("column-entry-selected-0-0").is_none());
    assert!(window.debug_bounds("column-entry-selected-0-1").is_some());
}

#[gpui::test]
fn visible_hidden_items_keep_a_dimmed_content_state_in_every_view(cx: &mut TestAppContext) {
    let root = PathBuf::from("hidden-item-state");
    let mut hidden = absolute_entry(root.join(".secret.txt"));
    hidden.hidden = true;
    let (view, window) = cx.add_window_view(|window, cx| {
        let mut view = DirectoryWindow::new(root.clone(), NativeServices::default(), cx);
        view.browser
            .apply_common_preferences(true, false, EntryFilter::All);
        view.browser.replace_entries(vec![hidden.clone()]);
        view.listing.state = ListingState::Ready;
        window.focus(&view.focus_handle, cx);
        view
    });
    window.simulate_resize(gpui::size(px(900.0), px(640.0)));
    window.run_until_parked();
    assert!(window.debug_bounds("list-hidden-entry-0").is_some());

    view.update(window, |view, cx| {
        view.browser.set_view_mode(ViewMode::Grid);
        cx.notify();
    });
    window.run_until_parked();
    assert!(window.debug_bounds("grid-hidden-entry-0").is_some());

    view.update(window, |view, cx| {
        view.browser.set_view_mode(ViewMode::Column);
        view.column_view.columns = ColumnState::new(&root);
        assert!(view.column_view.columns.apply_listed(&root, vec![hidden]));
        view.column_view.scroll_handles = vec![UniformListScrollHandle::new()];
        cx.notify();
    });
    window.run_until_parked();
    assert!(window.debug_bounds("column-hidden-entry-0-0").is_some());
}
