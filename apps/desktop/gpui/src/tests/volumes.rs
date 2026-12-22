use super::*;

/// Locations with `home`, the startup disk and the given extra volumes.
fn locations_with_volumes(home: &Path, volumes: &[(&Path, &str, bool)]) -> SystemLocations {
    let startup_disk = if cfg!(windows) { "C:\\" } else { "/" };
    let mut listed = vec![explorie_native_services::VolumeLocation {
        path: startup_disk.to_string(),
        name: "Macintosh HD".to_string(),
        ejectable: false,
    }];
    listed.extend(volumes.iter().map(|(path, name, ejectable)| {
        explorie_native_services::VolumeLocation {
            path: path.display().to_string(),
            name: name.to_string(),
            ejectable: *ejectable,
        }
    }));
    SystemLocations {
        desktop: None,
        documents: None,
        downloads: None,
        music: None,
        pictures: None,
        videos: None,
        home: Some(home.display().to_string()),
        drives: listed.iter().map(|volume| volume.path.clone()).collect(),
        volumes: listed,
    }
}

#[gpui::test]
fn the_eject_button_leaves_the_volume_and_reports_why_it_stayed(cx: &mut TestAppContext) {
    let directory = fixture_dir();
    let installer = directory.join("Installer");
    let inside = installer.join("Contents");
    let backup = directory.join("Backup");
    fs::create_dir_all(&inside).unwrap();
    fs::create_dir(&backup).unwrap();
    let services = NativeServices::new(ResourcePaths::test(&directory));
    let (view, window) =
        cx.add_window_view(|_, cx| DirectoryWindow::new(directory.clone(), services, cx));
    window.simulate_resize(gpui::size(px(1_024.0), px(768.0)));
    view.update(window, |view, cx| {
        view.system.locations = Some(locations_with_volumes(
            &directory,
            &[(&installer, "Installer", true), (&backup, "Backup", false)],
        ));
        view.navigate_to(inside.clone(), cx);
    });
    window.run_until_parked();

    let locations = view.read_with(window, |view, _| view.sidebar_locations().unwrap());
    let index_of = |path: &Path| {
        locations
            .iter()
            .position(|(_, location, _)| location == path)
            .unwrap()
    };
    let eject_selector =
        |index: usize| &*Box::leak(format!("eject-location-{index}").into_boxed_str());
    let installer_index = index_of(&installer);
    assert!(
        window
            .debug_bounds(eject_selector(index_of(&backup)))
            .is_none(),
        "a volume that can't be ejected has no eject button"
    );
    assert!(
        (0..locations.len())
            .filter(|index| *index != installer_index)
            .all(|index| window.debug_bounds(eject_selector(index)).is_none())
    );
    let eject = window
        .debug_bounds(eject_selector(installer_index))
        .expect("the disk image has an eject button")
        .center();
    window.simulate_click(eject, gpui::Modifiers::default());
    view.update(window, |view, _| {
        // The window lets go of the volume rather than open it.
        assert_eq!(view.browser.path(), directory);
    });

    // Not a mounted volume, so the eject is refused; the window says why.
    wait_for_view(&view, window, "the eject to finish", |view| {
        view.system.ejecting.is_empty()
    });
    view.update(window, |view, _| {
        let toast = view.toasts.current.as_ref().expect("a toast explains");
        assert_eq!(toast.kind, ToastKind::Warning);
        assert!(
            toast.message.contains("no longer mounted"),
            "{}",
            toast.message
        );
    });
    remove_fixture(&directory);
}

#[gpui::test]
fn a_folder_on_a_volume_that_went_away_returns_home(cx: &mut TestAppContext) {
    let directory = fixture_dir();
    let stick = directory.join("Stick");
    let inside = stick.join("Photos");
    fs::create_dir_all(&inside).unwrap();
    let services = NativeServices::new(ResourcePaths::test(&directory));
    let (view, window) =
        cx.add_window_view(|_, cx| DirectoryWindow::new(directory.clone(), services, cx));
    view.update(window, |view, cx| {
        view.system.locations = Some(locations_with_volumes(
            &directory,
            &[(&stick, "Stick", true)],
        ));
        view.navigate_to(inside.clone(), cx);
        // A volume list that still has the folder's volume changes nothing.
        view.apply_system_locations(
            locations_with_volumes(&directory, &[(&stick, "Stick", true)]),
            cx,
        );
        assert_eq!(view.browser.path(), inside);
    });

    // Unmounted, but its folder is still reachable: nothing to leave.
    view.update(window, |view, cx| {
        view.apply_system_locations(locations_with_volumes(&directory, &[]), cx);
        assert_eq!(view.browser.path(), inside);
        assert_eq!(view.sidebar_locations().unwrap().len(), 2);
    });

    view.update(window, |view, _| {
        view.system.locations = Some(locations_with_volumes(
            &directory,
            &[(&stick, "Stick", true)],
        ));
    });
    fs::remove_dir_all(&stick).unwrap();
    view.update(window, |view, cx| {
        view.apply_system_locations(locations_with_volumes(&directory, &[]), cx);
        assert_eq!(view.browser.path(), directory);
    });
    remove_fixture(&directory);
}

#[test]
fn volume_labels_follow_the_platform_file_manager() {
    use explorie_native_services::VolumeLocation;
    let unnamed = VolumeLocation {
        path: "/Volumes/Untitled".to_string(),
        name: "  ".to_string(),
        ejectable: false,
    };
    assert_eq!(volume_label(&unnamed), "/Volumes/Untitled");
    #[cfg(not(windows))]
    assert_eq!(
        volume_label(&VolumeLocation {
            path: "/".to_string(),
            name: "Macintosh HD".to_string(),
            ejectable: false,
        }),
        "Macintosh HD"
    );
    #[cfg(windows)]
    assert_eq!(
        volume_label(&VolumeLocation {
            path: "C:\\".to_string(),
            name: "Local Disk".to_string(),
            ejectable: false,
        }),
        "Local Disk (C:)"
    );
}
