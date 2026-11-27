//! A folder, turned into the sources a design could be read from.
//!
//! Moved here from the window (`rtlscope-gui`'s `gather_sources`) when RTLScope
//! went into Decision Hub, so the screen there and the command line read a
//! folder the same way.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// What a folder turned out to hold.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Gathered {
    /// Every `.sv` and `.v` under it, in a fixed order.
    pub sources: Vec<PathBuf>,
    /// Directories holding headers, for the include path.
    pub includes: Vec<PathBuf>,
    /// Directories deliberately not walked, named so the reader can see they
    /// were left out rather than missed.
    pub skipped: Vec<String>,
}

/// Directories not walked.
///
/// `rtlscope-sim` is where RTLScope writes its own generated harnesses, and
/// `sim_build` is where cocotb builds: sweeping either back in hands the
/// elaborator a second definition of every module. Hidden folders, `target`
/// and `node_modules` hold nothing anybody wrote as a design.
pub fn skip_this(name: &str) -> bool {
    name.starts_with('.')
        || matches!(name, "rtlscope-sim" | "sim_build" | "target" | "node_modules")
}

/// Everything under a folder that a design could be read from.
///
/// Headers are not sources: a `.svh` is meant to be pulled in by an `include`,
/// so the header is left out and its directory offered as an include path.
/// The order is sorted, because a design read twice has to come out the same
/// both times — the module the elaborator picks as the top depends on it.
pub fn gather(root: &Path) -> Gathered {
    let mut found = Gathered::default();
    let mut includes = BTreeSet::new();
    let mut stack = vec![root.to_path_buf()];

    while let Some(directory) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&directory) else { continue };
        let mut here: Vec<PathBuf> = entries.filter_map(|entry| Some(entry.ok()?.path())).collect();
        here.sort();
        for path in here {
            if path.is_dir() {
                let name =
                    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                match skip_this(&name) {
                    true => found.skipped.push(name),
                    false => stack.push(path),
                }
                continue;
            }
            let extension = path.extension().map(|it| it.to_string_lossy().to_ascii_lowercase());
            match extension.as_deref() {
                Some("sv" | "v") => found.sources.push(path),
                Some("svh" | "vh") => {
                    if let Some(parent) = path.parent() {
                        includes.insert(parent.to_path_buf());
                    }
                }
                _ => {}
            }
        }
    }

    found.sources.sort();
    found.skipped.sort();
    found.skipped.dedup();
    found.includes = includes.into_iter().collect();
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("rtlscope-gather-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn sources_come_sorted_and_headers_become_include_dirs() {
        let dir = scratch("sorted");
        std::fs::create_dir_all(dir.join("inc")).unwrap();
        std::fs::write(dir.join("b.sv"), "").unwrap();
        std::fs::write(dir.join("a.v"), "").unwrap();
        std::fs::write(dir.join("inc/defs.svh"), "").unwrap();
        let found = gather(&dir);
        assert_eq!(found.sources, vec![dir.join("a.v"), dir.join("b.sv")]);
        assert_eq!(found.includes, vec![dir.join("inc")]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn build_folders_are_named_as_skipped() {
        let dir = scratch("skipped");
        for sub in ["sim_build", "rtlscope-sim", ".git"] {
            std::fs::create_dir_all(dir.join(sub)).unwrap();
            std::fs::write(dir.join(sub).join("x.sv"), "").unwrap();
        }
        let found = gather(&dir);
        assert!(found.sources.is_empty());
        assert_eq!(found.skipped, vec![".git", "rtlscope-sim", "sim_build"]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
