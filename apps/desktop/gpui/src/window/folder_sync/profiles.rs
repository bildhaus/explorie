//! Save only the ordered folder pair. Every preview and selection is ephemeral.
use serde::{Deserialize, Serialize};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub(super) struct Profile {
    pub source: PathBuf,
    pub destination: PathBuf,
}

pub(super) enum Edit {
    List,
    Save(Profile),
    Remove(Profile),
}

pub(super) fn update(config_dir: &Path, edit: Edit) -> io::Result<Vec<Profile>> {
    // Windows share a config folder. Always merge against the latest file.
    static LOCK: Mutex<()> = Mutex::new(());
    let _lock = LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let path = config_dir.join("sync-profiles-v1.json");
    let mut profiles: Vec<Profile> = match std::fs::read(&path) {
        Ok(bytes) => serde_json::from_slice(&bytes)?,
        Err(error) if error.kind() == io::ErrorKind::NotFound => Vec::new(),
        Err(error) => return Err(error),
    };
    match edit {
        Edit::List => return Ok(profiles),
        Edit::Save(pair) if !profiles.contains(&pair) => profiles.insert(0, pair),
        Edit::Save(_) => return Ok(profiles),
        Edit::Remove(pair) => profiles.retain(|p| *p != pair),
    }
    crate::session::atomic_write(&path, &serde_json::to_vec_pretty(&profiles)?)?;
    Ok(profiles)
}
