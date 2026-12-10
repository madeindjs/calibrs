//! Watch library roots and report which library changed (debounced).

use crate::Result;
use crate::model::Id;
use notify_debouncer_full::notify::{RecommendedWatcher, RecursiveMode};
use notify_debouncer_full::{DebounceEventResult, Debouncer, RecommendedCache, new_debouncer};
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::time::Duration;

/// Keeps the OS watcher alive; dropping it stops watching.
pub struct LibraryWatcher {
    _debouncer: Debouncer<RecommendedWatcher, RecommendedCache>,
}

/// Map changed paths to the ids of the libraries containing them.
pub fn libraries_for(
    roots: &[(Id, PathBuf)],
    paths: impl IntoIterator<Item = PathBuf>,
) -> BTreeSet<Id> {
    let mut ids = BTreeSet::new();
    for p in paths {
        if let Some((id, _)) = roots
            .iter()
            .filter(|(_, root)| p.starts_with(root))
            .max_by_key(|(_, root)| root.components().count())
        {
            ids.insert(*id);
        }
    }
    ids
}

/// Start watching `roots`; `on_change` is called with each changed library id.
pub fn watch(
    roots: Vec<(Id, PathBuf)>,
    on_change: impl Fn(Id) + Send + 'static,
) -> Result<LibraryWatcher> {
    let watched = roots.clone();
    let mut debouncer = new_debouncer(
        Duration::from_secs(2),
        None,
        move |res: DebounceEventResult| {
            if let Ok(events) = res {
                let paths = events.into_iter().flat_map(|e| e.event.paths);
                for id in libraries_for(&watched, paths) {
                    on_change(id);
                }
            }
        },
    )
    .map_err(|e| crate::Error::Config(e.to_string()))?;
    for (_, root) in &roots {
        if root.is_dir()
            && let Err(e) = debouncer.watch(root, RecursiveMode::Recursive)
        {
            tracing::warn!("cannot watch {}: {e}", root.display());
        }
    }
    Ok(LibraryWatcher {
        _debouncer: debouncer,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_paths_to_most_specific_library() {
        let roots = vec![
            (1, PathBuf::from("/a")),
            (2, PathBuf::from("/a/manga")),
            (3, PathBuf::from("/b")),
        ];
        let ids = libraries_for(
            &roots,
            [PathBuf::from("/a/manga/x.cbz"), PathBuf::from("/c/y")],
        );
        assert_eq!(ids.into_iter().collect::<Vec<_>>(), [2]);
    }
}
