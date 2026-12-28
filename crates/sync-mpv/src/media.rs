//! Finds a local copy of a file that another member added.
//!
//! Members rarely have byte-identical file names. A match first tries the exact
//! name, then the name without case and punctuation, as Syncplay does. If several
//! files match, one with the expected size wins.

use std::collections::VecDeque;
use std::fs;
use std::path::{Path, PathBuf};

/// How deep the search goes below each media folder.
const MAX_DEPTH: usize = 6;

/// How many directory entries the search reads at most, so that a huge folder
/// does not stall the app.
const MAX_ENTRIES: usize = 100_000;

/// Returns the letters and digits of a name in lowercase.
pub fn normalize(name: &str) -> String {
    name.chars()
        .filter(|character| character.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// Searches `folders` for a file called `name`.
///
/// This reads the disk, so call it away from the user interface thread.
pub fn find(folders: &[PathBuf], name: &str, size: Option<u64>) -> Option<PathBuf> {
    let wanted = normalize(name);
    if wanted.is_empty() {
        return None;
    }
    let mut best: Option<(u8, PathBuf)> = None;
    let mut queue: VecDeque<(PathBuf, usize)> =
        folders.iter().map(|folder| (folder.clone(), 0)).collect();
    let mut entries_read = 0;

    while let Some((folder, depth)) = queue.pop_front() {
        let Ok(entries) = fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries.flatten() {
            entries_read += 1;
            if entries_read > MAX_ENTRIES {
                return best.map(|(_, path)| path);
            }
            let file_name = entry.file_name();
            let file_name = file_name.to_string_lossy();
            if file_name.starts_with('.') {
                continue;
            }
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let path = entry.path();
            if kind.is_dir() {
                if depth < MAX_DEPTH {
                    queue.push_back((path, depth + 1));
                }
                continue;
            }
            let score = score(&file_name, name, &wanted, size, &path);
            let is_better = match &best {
                Some((best_score, _)) => score > *best_score,
                None => score > 0,
            };
            if is_better {
                best = Some((score, path));
            }
            if score == PERFECT {
                return best.map(|(_, path)| path);
            }
        }
    }
    best.map(|(_, path)| path)
}

const PERFECT: u8 = 4;

/// Rates how well a file matches: 0 for no match, up to [`PERFECT`].
fn score(file_name: &str, name: &str, normalized: &str, size: Option<u64>, path: &Path) -> u8 {
    let name_score = if file_name == name {
        2
    } else if file_name.eq_ignore_ascii_case(name) || normalize(file_name) == normalized {
        1
    } else {
        return 0;
    };
    let size_matches = match size {
        Some(size) => fs::metadata(path).is_ok_and(|metadata| metadata.len() == size),
        None => false,
    };
    if size_matches {
        name_score + 2
    } else {
        name_score
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TempFolder(PathBuf);

    impl TempFolder {
        fn new(label: &str) -> std::io::Result<TempFolder> {
            let path =
                std::env::temp_dir().join(format!("sync-mpv-test-{label}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path)?;
            Ok(TempFolder(path))
        }
    }

    impl Drop for TempFolder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn normalize_drops_case_and_punctuation() {
        assert_eq!(
            normalize("[Group] Show - 01 (1080p).mkv"),
            "groupshow011080pmkv"
        );
        assert_eq!(normalize("show_01.MKV"), normalize("Show 01.mkv"));
    }

    #[test]
    fn find_prefers_the_exact_name_and_the_right_size() -> std::io::Result<()> {
        let folder = TempFolder::new("find")?;
        let nested = folder.0.join("Season 1");
        fs::create_dir_all(&nested)?;
        fs::write(folder.0.join("show.01.mkv"), b"short")?;
        fs::write(nested.join("Show 01.mkv"), b"the right size")?;

        let by_size = find(std::slice::from_ref(&folder.0), "Show 01.mkv", Some(14));
        let by_name = find(std::slice::from_ref(&folder.0), "show.01.mkv", None);
        let missing = find(std::slice::from_ref(&folder.0), "Show 02.mkv", None);

        assert_eq!(by_size, Some(nested.join("Show 01.mkv")));
        assert_eq!(by_name, Some(folder.0.join("show.01.mkv")));
        assert_eq!(missing, None);
        Ok(())
    }

    #[test]
    fn hidden_folders_are_skipped() -> std::io::Result<()> {
        let folder = TempFolder::new("hidden")?;
        let hidden = folder.0.join(".trash");
        fs::create_dir_all(&hidden)?;
        fs::write(hidden.join("movie.mkv"), b"x")?;

        assert_eq!(
            find(std::slice::from_ref(&folder.0), "movie.mkv", None),
            None
        );
        Ok(())
    }
}
