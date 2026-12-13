//! Keep opted-in filename snapshots current without polling or recrawling roots.
use super::*;
use std::path::Component;
use std::time::Duration;

const PATCH_LIMIT: usize = 4096;

fn watchable(path: &Path) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;
        let Some(drive) = path.ancestors().last() else {
            return false;
        };
        let wide: Vec<_> = drive.as_os_str().encode_wide().chain(Some(0)).collect();
        // SAFETY: wide is a NUL-terminated volume root. Accept removable,
        // fixed and RAM disks only, never network shares.
        if !matches!(unsafe { GetDriveTypeW(wide.as_ptr()) }, 2 | 3 | 6) {
            return false;
        }
    }
    #[cfg(target_os = "macos")]
    if !path.to_str().is_some_and(crate::eject::is_local_volume) {
        return false;
    }
    local_item(path).is_ok_and(|item| item.is_dir())
}

// Recheck every component. A former folder may now be a link, hidden,
// or a cloud placeholder; do not follow it even for a nested event.
fn visible(root: &Path, path: &Path) -> io::Result<Option<bool>> {
    let mut current = root.to_path_buf();
    let mut folder = true;
    local_item(root)?;
    for part in path
        .strip_prefix(root)
        .map_err(io::Error::other)?
        .components()
    {
        let Component::Normal(name) = part else {
            return Ok(None);
        };
        if name.as_encoded_bytes().starts_with(b".") || name.to_str().is_none() {
            return Ok(None);
        }
        current.push(name);
        let metadata = match current.symlink_metadata() {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            other => other?,
        };
        if is_hidden_or_system(&metadata)
            || is_link_or_reparse_point(&metadata)
            || explorie_core::is_cloud_placeholder(&metadata)
            || !(metadata.is_file() || metadata.is_dir())
        {
            return Ok(None);
        }
        folder = metadata.is_dir();
    }
    Ok(Some(folder))
}

#[derive(Default)]
struct Patch {
    removed: Vec<PathBuf>,
    added: BTreeMap<PathBuf, String>,
    partial: bool,
}

impl Patch {
    fn collect(root: &Path, paths: &[PathBuf], known: &HashSet<PathBuf>) -> Self {
        let mut patch = Self::default();
        for path in paths {
            if path == root || patch.added.len() >= PATCH_LIMIT {
                patch.partial = true;
                break;
            }
            if patch.added.contains_key(path) {
                continue;
            }
            match visible(root, path) {
                Err(_) => patch.partial = true,
                Ok(None) => patch.removed.push(path.clone()),
                Ok(Some(dir)) if !known.contains(path) => {
                    let (path, name) = index_entry(path.clone());
                    patch.added.insert(path.clone(), name);
                    if dir {
                        // Moving in a directory often produces only its top-level event.
                        match Root::scan_limited(
                            path,
                            &CancellationToken::new(),
                            PATCH_LIMIT - patch.added.len(),
                        ) {
                            Ok(mut subtree) => {
                                patch.partial |= subtree.partial;
                                patch.added.append(&mut subtree.paths);
                            }
                            Err(_) => patch.partial = true,
                        }
                    }
                }
                Ok(Some(_)) => {} // Content edits do not affect filename searches.
            }
        }
        patch
    }

    fn apply(self, catalog: &mut Catalog, path: &Path) -> bool {
        let Some(index) = catalog.roots.iter().position(|root| root.path == path) else {
            return false;
        };
        let mut count = MAX_PATHS;
        let mut bytes = MAX_BYTES;
        for (i, other) in catalog.roots.iter().enumerate() {
            if i != index {
                count -= other.paths.len();
                bytes = bytes.saturating_sub(other.bytes);
            }
        }
        let root = Arc::make_mut(&mut catalog.roots[index]);
        let mut changed = self.partial && !root.partial;
        root.partial |= self.partial;
        for path in self.removed {
            let removed = root
                .paths
                .range(path.clone()..)
                .take_while(|(key, _)| key.starts_with(&path))
                .map(|(key, _)| key.clone())
                .collect::<Vec<_>>();
            changed |= !removed.is_empty();
            for key in removed {
                root.paths.remove(&key);
                root.bytes -= key.as_os_str().len();
            }
        }
        for (path, name) in self.added {
            let size = path.as_os_str().len();
            if root.paths.len() >= count || root.bytes + size > bytes {
                changed |= !root.partial;
                root.partial = true;
                break;
            }
            if root.paths.insert(path, name).is_none() {
                root.bytes += size;
                changed = true;
            }
        }
        if changed {
            root.indexed = millis(SystemTime::now());
        }
        changed
    }
}

impl InstantState {
    pub(super) fn watch(
        self: &Arc<Self>,
        watcher: &crate::WatcherService,
        path: &Path,
        index: &Path,
        events: &ServiceEvents,
    ) -> Option<WatchSubscription> {
        if !watchable(path) {
            return None;
        }
        let state = Arc::downgrade(self);
        let root = path.to_path_buf();
        let index = index.to_path_buf();
        let events = events.clone();
        watcher
            .watch_index(
                root.clone(),
                Box::new(move |event| {
                    if let Some(state) = state.upgrade() {
                        state.changed(&root, event, &index, &events);
                    }
                }),
            )
            .ok()
    }

    fn changed(
        self: &Arc<Self>,
        path: &Path,
        event: &WatcherEvent,
        index: &Path,
        events: &ServiceEvents,
    ) {
        let registered = |catalog: &Catalog| {
            catalog
                .watches
                .get(path)
                .is_some_and(|watch| watch.id() == event.registration_id)
        };
        let known = {
            let guard = self
                .catalog
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let Some(catalog) = guard.as_ref().filter(|c| registered(c)) else {
                return;
            };
            let Some(root) = catalog.roots.iter().find(|root| root.path == path) else {
                return;
            };
            event
                .paths
                .iter()
                .filter(|key| root.paths.contains_key(*key))
                .cloned()
                .collect()
        };
        let patch = Patch::collect(path, &event.paths, &known);
        let mut guard = self
            .catalog
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(catalog) = guard.as_mut().filter(|c| registered(c)) else {
            return;
        };
        if event.state != WatcherState::Changed {
            catalog.watches.remove(path);
            events.publish(ServiceEvent::InstantIndexChanged);
            return;
        }
        if !patch.apply(catalog, path) {
            return;
        }
        events.publish(ServiceEvent::InstantIndexChanged);
        // Apply in memory immediately; checkpoint at most once per burst.
        // Re-read the live catalog under the same lock as Clear and Remove.
        if catalog.flush_pending {
            return;
        }
        catalog.flush_pending = true;
        let state = Arc::downgrade(self);
        let index = index.to_path_buf();
        let events = events.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(2));
            let Some(state) = state.upgrade() else {
                return;
            };
            let mut guard = state
                .catalog
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let Some(catalog) = guard.as_mut().filter(|c| c.flush_pending) else {
                return;
            };
            catalog.flush_pending = false;
            if save(
                &index,
                &catalog.roots.iter().map(Arc::as_ref).collect::<Vec<_>>(),
                MAX_BYTES,
            )
            .is_err()
            {
                for root in &mut catalog.roots {
                    Arc::make_mut(root).partial = true;
                }
                events.publish(ServiceEvent::InstantIndexChanged);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ResourcePaths;
    use std::time::Instant;

    #[test]
    fn recursive_watcher_tracks_live_filenames_and_clear_stops_it() {
        let temp = tempfile::tempdir().unwrap();
        let resources = ResourcePaths::test(temp.path());
        let index = resources.cache_dir.join("instant-search-v1.json");
        let service = SearchService::new(ServiceContext::new(resources));
        let run = |action| {
            service
                .instant_search(action, "report".to_string())
                .wait()
                .unwrap()
        };
        let root = temp.path().join("watched");
        let nested = root.join("nested");
        fs::create_dir_all(&nested).unwrap();
        assert_eq!(service.watcher.registration_count(), 0);
        assert!(run(InstantAction::Index(root.clone())).roots[0].watching);
        let wait = |expected: &[PathBuf]| {
            let until = Instant::now() + Duration::from_secs(6);
            loop {
                let hits = run(InstantAction::Query).paths;
                if hits == expected {
                    return;
                }
                assert!(
                    Instant::now() < until,
                    "expected {expected:?}, got {hits:?}"
                );
                std::thread::sleep(Duration::from_millis(50));
            }
        };
        let report = nested.join("report.pdf");
        fs::write(&report, "value").unwrap();
        fs::write(nested.join(".report"), "hidden").unwrap();
        wait(std::slice::from_ref(&report));
        let renamed = root.join("reports-final.pdf");
        fs::rename(&report, &renamed).unwrap();
        wait(std::slice::from_ref(&renamed));
        fs::remove_file(renamed).unwrap();
        wait(&[]);
        run(InstantAction::Clear);
        assert_eq!(service.watcher.registration_count(), 0);
        fs::write(report, "new").unwrap();
        std::thread::sleep(Duration::from_millis(2150));
        assert!(!index.exists());
        assert!(run(InstantAction::Query).roots.is_empty());
    }

    #[test]
    fn moved_subtrees_patch_only_changed_paths_and_overflow_requests_refresh() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().to_path_buf();
        let folder = root.join("folder");
        let mut catalog = Catalog::default();
        let mut snapshot = Root::scan(root.clone(), &CancellationToken::new()).unwrap();
        for n in 0..100_000 {
            let (key, value) = index_entry(root.join(format!("original-{n}")));
            snapshot.bytes += key.as_os_str().len();
            snapshot.paths.insert(key, value);
        }
        catalog.roots.push(Arc::new(snapshot));
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("note.txt"), "hidden contents").unwrap();
        fs::write(folder.join(".hidden"), "ignore").unwrap();
        let changed = std::slice::from_ref(&folder);
        let start = Instant::now();
        assert!(Patch::collect(&root, changed, &HashSet::new()).apply(&mut catalog, &root));
        assert_eq!(catalog.roots[0].paths.len(), 100_002);
        fs::remove_dir_all(&folder).unwrap();
        assert!(Patch::collect(&root, changed, &HashSet::new()).apply(&mut catalog, &root));
        assert_eq!(catalog.roots[0].paths.len(), 100_000);
        eprintln!("100k index, two subtree patches: {:?}", start.elapsed());
        assert!(
            Patch::collect(&root, std::slice::from_ref(&root), &HashSet::new())
                .apply(&mut catalog, &root)
        );
        assert!(catalog.roots[0].partial);
    }
}
