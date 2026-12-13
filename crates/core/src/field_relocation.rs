//! Keep filename-keyed fields attached to items as their paths change.

use super::{
    CustomFieldsDocument, EXPLORIE_SCHEMA_ENTRY, custom_fields_write_lock,
    invalidate_custom_fields_cache, is_link_metadata, write_custom_fields_bytes,
};
use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::Path;

fn read_sidecar(dir: &Path) -> io::Result<Option<Vec<u8>>> {
    let path = dir.join(".explorie.json");
    match fs::symlink_metadata(&path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
        Ok(metadata) if metadata.is_file() && !is_link_metadata(&metadata) => {
            fs::read(path).map(Some)
        }
        Ok(_) => Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("Expected a regular file at {}", path.display()),
        )),
    }
}

struct Edit<'a> {
    dir: &'a Path,
    original: Option<Vec<u8>>,
    updated: Vec<u8>,
    received: bool,
}

impl Edit<'_> {
    fn restore(&self) -> io::Result<()> {
        let current = read_sidecar(self.dir)?;
        if current == self.original {
            return Ok(());
        }
        if current.as_ref() != Some(&self.updated) {
            return Err(io::Error::other(
                "custom fields changed during the operation",
            ));
        }
        if let Some(bytes) = &self.original {
            write_custom_fields_bytes(self.dir, bytes)
        } else {
            let path = self.dir.join(".explorie.json");
            fs::remove_file(&path)?;
            invalidate_custom_fields_cache(&path);
            Ok(())
        }
    }
}

struct Document {
    original: Option<Vec<u8>>,
    fields: CustomFieldsDocument,
    removed: bool,
    received: bool,
}

fn document_for<'a, 'b>(
    documents: &'a mut HashMap<&'b Path, Document>,
    path: &'b Path,
) -> io::Result<&'a mut Document> {
    use std::collections::hash_map::Entry;
    let dir = path
        .parent()
        .ok_or_else(|| io::Error::other("Missing item parent"))?;
    match documents.entry(dir) {
        Entry::Occupied(entry) => Ok(entry.into_mut()),
        Entry::Vacant(entry) => {
            let original = read_sidecar(dir)?;
            let fields =
                serde_json::from_slice(original.as_deref().unwrap_or(b"{}")).map_err(|error| {
                    io::Error::new(
                        io::ErrorKind::InvalidData,
                        format!("Invalid {}: {error}", dir.join(".explorie.json").display()),
                    )
                })?;
            Ok(entry.insert(Document {
                original,
                fields,
                removed: false,
                received: false,
            }))
        }
    }
}

/// Publish sidecar changes and a short filesystem commit together. Callers
/// must stage large copies before entering and leave paths unchanged on error.
/// All source fields are removed before any insertion so swaps work too.
pub fn with_relocated_custom_fields<'a>(
    pairs: impl IntoIterator<Item = (&'a Path, &'a Path)>,
    commit: impl FnOnce() -> io::Result<()>,
) -> io::Result<()> {
    let _guard = custom_fields_write_lock()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut documents = HashMap::new();
    let mut transfers = Vec::new();
    for (source, target) in pairs {
        let doc = document_for(&mut documents, source)?;
        let source_name = source.file_name().and_then(|name| name.to_str());
        let moved = source_name
            .filter(|name| *name != EXPLORIE_SCHEMA_ENTRY)
            .and_then(|name| doc.fields.remove(name));
        doc.removed |= moved.is_some();
        transfers.push((target, moved));
    }

    for (target, moved) in transfers {
        let doc = document_for(&mut documents, target)?;
        let name = target.file_name().and_then(|name| name.to_str());
        if name.is_some_and(|name| {
            name != EXPLORIE_SCHEMA_ENTRY
                && doc
                    .fields
                    .get(name)
                    .is_some_and(|fields| !fields.is_empty())
        }) {
            return Err(io::Error::other(format!(
                "{} already has custom fields. Choose another name to preserve them.",
                target.display()
            )));
        }
        if let Some(moved) = moved {
            let name = name
                .filter(|name| {
                    *name != EXPLORIE_SCHEMA_ENTRY && !name.eq_ignore_ascii_case(".explorie.json")
                })
                .ok_or_else(|| io::Error::other("Destination name cannot store custom fields"))?;
            doc.fields.insert(name.to_owned(), moved);
            doc.received = true;
        }
    }

    let mut edits = Vec::new();
    for (dir, doc) in documents {
        if doc.removed || doc.received {
            edits.push(Edit {
                dir,
                original: doc.original,
                updated: serde_json::to_vec_pretty(&doc.fields)?,
                received: doc.received,
            });
        }
    }

    // For a cross-folder move, publish the destination before removing the
    // source fields. On rollback restore the source before undoing that copy.
    edits.sort_by_key(|edit| !edit.received);
    let mut attempted = 0;
    let result = edits
        .iter()
        .try_for_each(|edit| {
            if read_sidecar(edit.dir)? != edit.original {
                return Err(io::Error::other(format!(
                    "{} changed during the operation",
                    edit.dir.join(".explorie.json").display()
                )));
            }
            attempted += 1;
            write_custom_fields_bytes(edit.dir, &edit.updated)
        })
        .and_then(|()| commit());
    if let Err(mut cause) = result {
        for edit in edits[..attempted].iter().rev() {
            if let Err(error) = edit.restore() {
                cause = io::Error::other(format!(
                    "{cause}. Could not restore {}: {error}",
                    edit.dir.join(".explorie.json").display()
                ));
                // Keep the destination's copy if the source could not be restored.
                if !edit.received {
                    break;
                }
            }
        }
        return Err(cause);
    }
    Ok(())
}
