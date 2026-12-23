//! Tabs of different files that have the same name (`mod.rs` in two folders) get the end of
//! their path in the tab bar, as other editors do: just enough of it to tell them apart.

use std::path::Path;

/// For each path, what to write in the place of its file name: the last folders and the
/// name (`foo/mod.rs`), but only for a path whose file name another path in `paths` shares,
/// and only as many folders as it takes to differ from those. `None` for the others, and
/// for a tab that has no path. The same path twice (two tabs of one file) is one file, so it
/// needs no folders.
pub(super) fn distinguishing_tails(paths: &[Option<&Path>]) -> Vec<Option<String>> {
    paths
        .iter()
        .map(|path| path.and_then(|path| tail(path, paths)))
        .collect()
}

fn tail(path: &Path, all: &[Option<&Path>]) -> Option<String> {
    let name = path.file_name()?;
    let others: Vec<&Path> = all
        .iter()
        .flatten()
        .copied()
        .filter(|other| *other != path && other.file_name() == Some(name))
        .collect();
    if others.is_empty() {
        return None;
    }
    let parts = components_of(path);
    for depth in 2..=parts.len() {
        let mine = &parts[parts.len() - depth..];
        let taken = others.iter().any(|other| {
            let theirs = components_of(other);
            theirs.len() >= depth && theirs[theirs.len() - depth..] == *mine
        });
        if !taken {
            return Some(mine.join("/"));
        }
    }
    // Every folder of it is shared (a relative path inside another): all of it.
    Some(parts.join("/"))
}

fn components_of(path: &Path) -> Vec<String> {
    path.components()
        .filter_map(|part| match part {
            std::path::Component::Normal(part) => Some(part.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect()
}
