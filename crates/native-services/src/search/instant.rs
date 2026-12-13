//! Opt-in, local filename snapshots. Querying never contacts indexed volumes.
mod live;
use super::*;
use crate::CancellationToken;
use crate::listing::{is_hidden_or_system, is_link_or_reparse_point};
use crate::{WatchSubscription, WatcherEvent, WatcherState};
use std::collections::{BTreeMap, BinaryHeap};
use std::io::Write;

const MAX_PATHS: usize = 250_000;
const MAX_BYTES: usize = 32 * 1024 * 1024;
const MAX_ROOTS: usize = 16;
const MAX_HISTORY: usize = 12;
const MAX_RESULTS: usize = 100;

pub enum InstantAction {
    Query,
    Index(PathBuf),
    Remove(PathBuf),
    ClearHistory,
    Clear,
    Resolve(PathBuf),
}

#[derive(Default)]
pub struct InstantResults {
    pub roots: Vec<RootSummary>,
    pub history: Vec<String>,
    pub paths: Vec<PathBuf>,
    pub target: Option<(PathBuf, bool)>,
}

pub struct RootSummary {
    pub path: PathBuf,
    pub count: usize,
    pub indexed: u64,
    pub partial: bool,
    pub watching: bool,
}

#[derive(Clone, Serialize, Deserialize)]
struct Root {
    path: PathBuf,
    indexed: u64,
    partial: bool,
    #[serde(
        serialize_with = "serialize_paths",
        deserialize_with = "deserialize_paths"
    )]
    paths: BTreeMap<PathBuf, String>,
    #[serde(skip)]
    bytes: usize,
}

// Keep the original on-disk path array. The ordered map makes inserts and
// removals logarithmic and keeps a directory's descendants contiguous.
fn serialize_paths<S: serde::Serializer>(
    paths: &BTreeMap<PathBuf, String>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    serializer.collect_seq(paths.keys())
}

fn deserialize_paths<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<BTreeMap<PathBuf, String>, D::Error> {
    Ok(Vec::<PathBuf>::deserialize(deserializer)?
        .into_iter()
        .map(index_entry)
        .collect())
}

fn index_entry(path: PathBuf) -> (PathBuf, String) {
    let name = path
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .to_lowercase();
    (path, name)
}

#[derive(Default)]
pub(super) struct InstantState {
    catalog: Mutex<Option<Catalog>>,
    // Do not publish a scan after another window removed or cleared its root.
    revision: AtomicU64,
}

#[derive(Default)]
struct Catalog {
    roots: Vec<Arc<Root>>,
    history: Vec<String>,
    watches: HashMap<PathBuf, WatchSubscription>,
    flush_pending: bool,
}

fn checked(token: &CancellationToken) -> ServiceResult<()> {
    if token.is_cancelled() {
        return Err(ServiceError::new(ErrorCode::Cancelled, "Search cancelled"));
    }
    Ok(())
}

fn read<T: serde::de::DeserializeOwned + Default>(path: &Path, limit: usize) -> ServiceResult<T> {
    let file = match fs::File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(T::default()),
        Err(error) => return Err(error.into()),
    };
    let mut bytes = Vec::new();
    file.take(limit as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() <= limit
        && let Ok(data) = serde_json::from_slice(&bytes)
    {
        return Ok(data);
    }
    Err(ServiceError::new(
        ErrorCode::InvalidInput,
        "Unreadable Instant Search data. Clear the index and history to start again.",
    ))
}

fn save(path: &Path, value: &impl Serialize, limit: usize) -> ServiceResult<()> {
    let bytes = serde_json::to_vec(value).map_err(io::Error::other)?;
    if bytes.len() > limit {
        return Err(ServiceError::new(
            ErrorCode::InvalidInput,
            "Index full. Remove a root or choose a smaller folder.",
        ));
    }
    let parent = path.parent().expect("cache file has a parent");
    fs::create_dir_all(parent)?;
    let mut file = tempfile::NamedTempFile::new_in(parent)?;
    file.write_all(&bytes)?;
    file.as_file().sync_all()?;
    file.persist(path).map_err(|error| error.error)?;
    Ok(())
}

fn remove(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

fn local_item(path: &Path) -> io::Result<fs::Metadata> {
    let metadata = path.symlink_metadata()?;
    if is_link_or_reparse_point(&metadata) || explorie_core::is_cloud_placeholder(&metadata) {
        return Err(io::Error::other("Skipped a link or cloud placeholder"));
    }
    Ok(metadata)
}

impl Root {
    fn scan(path: PathBuf, token: &CancellationToken) -> ServiceResult<Self> {
        Self::scan_limited(path, token, MAX_PATHS)
    }

    fn scan_limited(path: PathBuf, token: &CancellationToken, limit: usize) -> ServiceResult<Self> {
        if !path.is_absolute() || path.to_str().is_none() || !local_item(&path)?.is_dir() {
            return Err(ServiceError::new(
                ErrorCode::InvalidInput,
                "Choose a local folder to index",
            ));
        }
        let mut pending = VecDeque::from([path.clone()]);
        let mut partial = false;
        let mut paths = BTreeMap::new();
        let mut bytes = 0;
        'walk: while let Some(dir) = pending.pop_front() {
            checked(token)?;
            let entries = match fs::read_dir(&dir) {
                Ok(entries) => entries,
                Err(error) if dir == path => return Err(error.into()),
                Err(_) => {
                    partial = true;
                    continue;
                }
            };
            for entry in entries {
                checked(token)?;
                let Ok(entry) = entry else {
                    partial = true;
                    continue;
                };
                let child = entry.path();
                let Ok(metadata) = local_item(&child) else {
                    continue;
                };
                if is_hidden_or_system(&metadata)
                    || entry.file_name().as_encoded_bytes().starts_with(b".")
                    || child.to_str().is_none()
                {
                    continue;
                }
                if paths.len() == limit || bytes + child.as_os_str().len() > MAX_BYTES {
                    partial = true;
                    break 'walk;
                }
                if metadata.is_dir() {
                    pending.push_back(child.clone());
                } else if !metadata.is_file() {
                    continue;
                }
                bytes += child.as_os_str().len();
                let (path, name) = index_entry(child);
                paths.insert(path, name);
            }
        }
        Ok(Self {
            path,
            indexed: millis(SystemTime::now()),
            partial,
            paths,
            bytes,
        })
    }
}

/// Prefer exact, prefix and contiguous matches, then tight subsequences.
fn score(name: &str, query: &str) -> Option<(u8, usize, usize)> {
    if let Some(offset) = name.find(query) {
        let rank = if name == query {
            0
        } else if offset == 0 {
            1
        } else {
            2
        };
        return Some((rank, offset, name.len()));
    }
    let mut suffix = name;
    for ch in query.chars() {
        let end = suffix.find(ch)? + ch.len_utf8();
        suffix = &suffix[end..];
    }
    Some((3, name.len() - suffix.len(), name.len()))
}

impl Catalog {
    fn load(index: &Path, recent: &Path) -> ServiceResult<Self> {
        let roots: Vec<Root> = read(index, MAX_BYTES)?;
        let history: Vec<String> = read(recent, 32 * 1024)?;
        if roots.len() > MAX_ROOTS
            || roots.iter().map(|root| root.paths.len()).sum::<usize>() > MAX_PATHS
            || history.len() > MAX_HISTORY
            || roots.iter().any(|root| {
                !root.path.is_absolute()
                    || root.paths.keys().any(|path| {
                        !path.starts_with(&root.path)
                            || path
                                .components()
                                .any(|part| part == std::path::Component::ParentDir)
                    })
            })
        {
            return Err(ServiceError::new(
                ErrorCode::InvalidInput,
                "Invalid Instant Search cache. Clear the index and history to start again.",
            ));
        }
        let roots = roots
            .into_iter()
            .map(|mut root| {
                root.bytes = root.paths.keys().map(|path| path.as_os_str().len()).sum();
                Arc::new(root)
            })
            .collect();
        Ok(Self {
            roots,
            history,
            ..Default::default()
        })
    }

    fn find(&self, query: &str, token: &CancellationToken) -> ServiceResult<InstantResults> {
        let mut results = InstantResults {
            history: self.history.clone(),
            ..Default::default()
        };
        let query = query.trim().to_lowercase();
        let mut best = BinaryHeap::new();
        for root in &self.roots {
            results.roots.push(RootSummary {
                path: root.path.clone(),
                count: root.paths.len(),
                indexed: root.indexed,
                partial: root.partial,
                watching: self.watches.contains_key(&root.path),
            });
            if query.is_empty() {
                continue;
            }
            for (path, name) in &root.paths {
                checked(token)?;
                if let Some(rank) = score(name, &query) {
                    let hit = (rank, path);
                    if best.len() < MAX_RESULTS {
                        best.push(hit);
                    } else if best.peek().is_some_and(|last| hit < *last) {
                        best.pop();
                        best.push(hit);
                    }
                }
            }
        }
        results.paths = best
            .into_sorted_vec()
            .into_iter()
            .map(|(_, path)| path.clone())
            .collect();
        Ok(results)
    }
}

impl SearchService {
    pub fn instant_search(
        &self,
        action: InstantAction,
        query: String,
    ) -> BlockingTask<InstantResults> {
        let state = Arc::clone(&self.instant);
        let watcher = self.watcher.clone();
        let events = self.context.events();
        let cache = self.context.resources().cache_dir.clone();
        let revision = state.revision.load(Ordering::Acquire);
        self.context.spawn_cancellable(move |token| {
            let index = cache.join("instant-search-v1.json");
            let recent = cache.join("instant-history-v1.json");
            let scanned = match &action {
                InstantAction::Index(path) => Some(Root::scan(path.clone(), token)?),
                _ => None,
            };
            let mut catalog = state
                .catalog
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            checked(token)?;
            if matches!(action, InstantAction::Clear) {
                state.revision.fetch_add(1, Ordering::AcqRel);
                *catalog = None;
                remove(&recent)?;
                remove(&index)?;
                events.publish(ServiceEvent::InstantIndexChanged);
                return Ok(InstantResults::default());
            }
            if catalog.is_none() {
                let mut loaded = Catalog::load(&index, &recent)?;
                for root in &loaded.roots {
                    if let Some(watch) = state.watch(&watcher, &root.path, &index, &events) {
                        loaded.watches.insert(root.path.clone(), watch);
                    }
                }
                *catalog = Some(loaded);
            }
            let catalog = catalog.as_mut().expect("initialized above");
            match action {
                InstantAction::Query => {}
                InstantAction::Clear => unreachable!(),
                InstantAction::ClearHistory => {
                    remove(&recent)?;
                    catalog.history.clear();
                    events.publish(ServiceEvent::InstantIndexChanged);
                }
                InstantAction::Index(path) | InstantAction::Remove(path) => {
                    let mut roots = catalog.roots.clone();
                    roots.retain(|root| root.path != path);
                    if let Some(root) = scanned {
                        if state.revision.load(Ordering::Acquire) != revision {
                            return Err(ServiceError::new(
                                ErrorCode::Conflict,
                                "Index changed in another window. Retry the scan.",
                            ));
                        }
                        if roots.iter().any(|existing| {
                            path.starts_with(&existing.path) || existing.path.starts_with(&path)
                        }) {
                            return Err(ServiceError::new(
                                ErrorCode::Conflict,
                                "Choose a folder outside the indexed roots",
                            ));
                        }
                        roots.push(Arc::new(root));
                    }
                    if roots.len() > MAX_ROOTS
                        || roots.iter().map(|root| root.paths.len()).sum::<usize>() > MAX_PATHS
                    {
                        return Err(ServiceError::new(
                            ErrorCode::InvalidInput,
                            "Index full. Remove a root or choose a smaller folder.",
                        ));
                    }
                    save(
                        &index,
                        &roots.iter().map(Arc::as_ref).collect::<Vec<_>>(),
                        MAX_BYTES,
                    )?;
                    state.revision.fetch_add(1, Ordering::AcqRel);
                    catalog.watches.remove(&path);
                    if roots.iter().any(|root| root.path == path)
                        && let Some(watch) = state.watch(&watcher, &path, &index, &events)
                    {
                        catalog.watches.insert(path, watch);
                    }
                    catalog.roots = roots;
                    events.publish(ServiceEvent::InstantIndexChanged);
                }
                InstantAction::Resolve(path) => {
                    let Some(root) = catalog.roots.iter().find(|root| {
                        path.starts_with(&root.path) && root.paths.contains_key(&path)
                    }) else {
                        return Err(ServiceError::new(
                            ErrorCode::NotFound,
                            "Result removed. Search again.",
                        ));
                    };
                    // A former parent may now be a symlink or a cloud-only folder.
                    let unavailable = |_| {
                        ServiceError::new(
                            ErrorCode::NotFound,
                            "Item unavailable. Reconnect the drive or refresh this index.",
                        )
                    };
                    let mut current = root.path.clone();
                    let mut metadata = local_item(&current).map_err(unavailable)?;
                    for part in path.strip_prefix(&current).expect("indexed descendant") {
                        current.push(part);
                        metadata = local_item(&current).map_err(unavailable)?;
                    }
                    checked(token)?;
                    let is_dir = metadata.is_dir();
                    let query = query.trim();
                    if !query.is_empty() && query.len() <= 256 {
                        let mut history = catalog.history.clone();
                        history.retain(|item| !item.eq_ignore_ascii_case(query));
                        history.insert(0, query.to_string());
                        history.truncate(MAX_HISTORY);
                        save(&recent, &history, 32 * 1024)?;
                        catalog.history = history;
                    }
                    return Ok(InstantResults {
                        target: Some((path, is_dir)),
                        ..Default::default()
                    });
                }
            }
            catalog.find(&query, token)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ResourcePaths;

    #[test]
    fn instant_search_persists_fuzzy_hits_refreshes_and_forgets() {
        let temp = tempfile::tempdir().unwrap();
        let resources = ResourcePaths::test(temp.path());
        let cache = resources.cache_dir.clone();
        let new = || SearchService::new(ServiceContext::new(resources.clone()));
        let a = temp.path().join("one");
        let b = temp.path().join("two");
        fs::create_dir(&a).unwrap();
        fs::create_dir(&b).unwrap();
        let report = a.join("Review-Project.txt");
        let exact = b.join("rpj");
        fs::write(&report, "private contents").unwrap();
        fs::write(&exact, "private contents").unwrap();
        fs::write(a.join(".hidden-rpj"), "").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&b, a.join("other")).unwrap();

        let run = |service: &SearchService, action| {
            pollster::block_on(service.instant_search(action, "rpj".into()))
        };
        let service = new();
        assert!(
            run(&service, InstantAction::Query)
                .unwrap()
                .paths
                .is_empty()
        );
        assert!(!cache.exists());
        assert_eq!(
            run(&service, InstantAction::Index(a.clone()))
                .unwrap()
                .paths,
            std::slice::from_ref(&report)
        );
        run(&service, InstantAction::Index(b.clone())).unwrap();
        let reopened = new();
        assert_eq!(
            run(&reopened, InstantAction::Query).unwrap().paths,
            [exact.clone(), report.clone()]
        );
        assert!(
            run(&reopened, InstantAction::Query)
                .unwrap()
                .history
                .is_empty()
        );
        run(&reopened, InstantAction::Resolve(exact.clone())).unwrap();
        assert_eq!(run(&new(), InstantAction::Query).unwrap().history, ["rpj"]);
        fs::remove_file(&exact).unwrap();
        assert!(run(&reopened, InstantAction::Resolve(exact)).is_err());
        assert_eq!(
            run(&reopened, InstantAction::Index(b)).unwrap().paths,
            [report]
        );
        assert!(
            run(&reopened, InstantAction::Remove(a))
                .unwrap()
                .paths
                .is_empty()
        );
        assert!(
            run(&reopened, InstantAction::ClearHistory)
                .unwrap()
                .history
                .is_empty()
        );
        assert!(
            !fs::read_to_string(cache.join("instant-search-v1.json"))
                .unwrap()
                .contains("private contents")
        );
        run(&reopened, InstantAction::Clear).unwrap();
        assert_eq!(fs::read_dir(cache).unwrap().count(), 0);
    }

    #[test]
    fn cancelled_scans_and_damaged_caches_are_recoverable() {
        let temp = tempfile::tempdir().unwrap();
        let token = CancellationToken::new();
        token.cancel();
        assert!(Root::scan(temp.path().to_owned(), &token).is_err());
        let resources = ResourcePaths::test(temp.path());
        let cache = &resources.cache_dir;
        fs::create_dir_all(cache).unwrap();
        fs::write(cache.join("instant-search-v1.json"), "bad").unwrap();
        let service = SearchService::new(ServiceContext::new(resources));
        let run = |action| pollster::block_on(service.instant_search(action, String::new()));
        assert!(run(InstantAction::Query).is_err());
        run(InstantAction::Clear).unwrap();
        assert!(run(InstantAction::Query).unwrap().roots.is_empty());
    }
}
