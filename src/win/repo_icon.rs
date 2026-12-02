//! Dynamic per-repository `.ico` discovery for tab icons and bulk shortcuts.
//!
//! When a pane's working directory is inside a repository (or any folder that carries a `.ico`),
//! Nyx looks for the repo's icon once per working directory and caches the result so the tab strip
//! never touches the filesystem during rendering.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};

use rustc_hash::FxHashMap;

/// Maximum ancestor levels to climb when looking for a `.git` repository root.
const MAX_ANCESTOR_DEPTH: usize = 16;

/// Maximum directory depth below the repo root to search for `.ico` files.
/// Depth 0 is the root itself, depth 1 is e.g. `assets/`, depth 2 is e.g. `src-tauri/icons/`.
const MAX_SEARCH_DEPTH: usize = 3;

/// Hard cap on directories read per lookup so a huge non-repo tree never stalls the UI thread.
const MAX_DIRS_VISITED: usize = 64;

/// Directory names that never hold a repository's own icon and can be enormous.
const SKIP_DIRS: &[&str] = &[
    ".git",
    "target",
    "node_modules",
    "vendor",
    ".venv",
    "venv",
    "__pycache__",
    "dist",
    "out",
    ".next",
    ".nuxt",
    ".svelte-kit",
    ".cache",
    "pkg",
    "coverage",
    "tmp",
    "temp",
    "obj",
    "bin",
    "debug",
    "release",
    "stage",
    "review-harness",
    "gloriaTools",
];

/// Cached icon and repository/folder title resolved for a working directory.
#[derive(Debug, Clone, Default)]
struct CachedInfo {
    icon: Option<String>,
    title: Option<String>,
}

/// Cache of resolved `file:<path>` icon specs and repo titles keyed by raw working directory string.
#[derive(Default)]
pub struct Cache {
    by_cwd: FxHashMap<String, CachedInfo>,
}

impl Cache {
    /// Return the `file:<path>` icon spec for `cwd`, searching disk only on a cache miss.
    #[allow(dead_code)]
    pub fn icon_for(&mut self, cwd: &str) -> Option<&str> {
        self.info_for(cwd).0
    }

    /// Return `(icon_spec, repo_or_folder_title)` for `cwd`, searching disk only on a cache miss.
    pub fn info_for(&mut self, cwd: &str) -> (Option<&str>, Option<&str>) {
        let key = cwd.trim();
        if key.is_empty() {
            return (None, None);
        }
        if !self.by_cwd.contains_key(key) {
            let (icon_path, title) = find_info_for_cwd(key);
            let info = CachedInfo {
                icon: icon_path.map(|p| format!("file:{}", p.display())),
                title,
            };
            self.by_cwd.insert(key.to_owned(), info);
        }
        match self.by_cwd.get(key) {
            Some(info) => (info.icon.as_deref(), info.title.as_deref()),
            None => (None, None),
        }
    }

    /// Drop cached lookups (for example, if the user opens settings to refresh icons).
    #[allow(dead_code)]
    pub fn clear(&mut self) {
        self.by_cwd.clear();
    }
}

/// Convert a shell-reported CWD string (Windows, long-path, or WSL `/mnt/<drive>/...`) into a
/// local Windows `PathBuf`.
pub fn normalize_cwd(raw: &str) -> Option<PathBuf> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let stripped = trimmed.strip_prefix(r"\\?\").unwrap_or(trimmed);

    // WSL mount path: `/mnt/c/Users/you/...` -> `C:\Users\you\...`
    if let Some(rest) = stripped.strip_prefix("/mnt/") {
        let bytes = rest.as_bytes();
        if !bytes.is_empty() && (bytes[0] as char).is_ascii_alphabetic() {
            if bytes.len() == 1 {
                let drive = (bytes[0] as char).to_ascii_uppercase();
                return Some(PathBuf::from(format!("{drive}:\\")));
            }
            if bytes[1] == b'/' {
                let drive = (bytes[0] as char).to_ascii_uppercase();
                let tail = rest[2..].replace('/', "\\");
                return Some(PathBuf::from(format!("{drive}:\\{tail}")));
            }
        }
    }

    // MSYS/Git Bash drive path: `/c/Users/you/...` -> `C:\Users\you\...`
    if let Some(rest) = stripped.strip_prefix('/') {
        let bytes = rest.as_bytes();
        if bytes.len() >= 2 && (bytes[0] as char).is_ascii_alphabetic() && bytes[1] == b'/' {
            let drive = (bytes[0] as char).to_ascii_uppercase();
            let tail = rest[2..].replace('/', "\\");
            return Some(PathBuf::from(format!("{drive}:\\{tail}")));
        }
    }

    Some(PathBuf::from(stripped))
}

/// Find the best `.ico` file for a working directory.
///
/// If `cwd` is inside a Git repository, searches from the repository root so navigating into
/// `src/` or `assets/` keeps showing the repository's icon. Otherwise searches `cwd` itself.
#[cfg(test)]
pub fn find_for_cwd(cwd: &str) -> Option<PathBuf> {
    find_info_for_cwd(cwd).0
}

/// Find `(icon_path, repo_or_folder_title)` for `cwd`.
///
/// A title is returned when `cwd` is inside a Git repository (using the repo root folder name)
/// or when `cwd` itself carries a `.ico` file (using `cwd`'s folder name). Ordinary directories
/// with neither return `(None, None)` so the tab keeps the shell's own title.
pub fn find_info_for_cwd(cwd: &str) -> (Option<PathBuf>, Option<String>) {
    let Some(dir) = normalize_cwd(cwd) else {
        return (None, None);
    };
    if !dir.is_dir() {
        return (None, None);
    }
    if let Some(root) = find_repo_root(&dir) {
        let title = folder_title(&root);
        let icon = find_in_dir(&root);
        return (icon, title);
    }
    let icon = find_in_dir(&dir);
    let title = if icon.is_some() {
        folder_title(&dir)
    } else {
        None
    };
    (icon, title)
}

fn folder_title(path: &Path) -> Option<String> {
    path.file_name()
        .map(|n| n.to_string_lossy().trim().to_owned())
        .filter(|s| !s.is_empty())
}

/// Climb up from `dir` looking for a `.git` directory or file (worktree/submodule).
fn find_repo_root(dir: &Path) -> Option<PathBuf> {
    let mut current = Some(dir);
    for _ in 0..=MAX_ANCESTOR_DEPTH {
        let candidate = current?;
        if candidate.join(".git").exists() {
            return Some(candidate.to_path_buf());
        }
        current = candidate.parent();
    }
    None
}

/// Search `root` (bounded BFS) for the best `.ico` file representing that folder/repository.
pub fn find_in_dir(root: &Path) -> Option<PathBuf> {
    if !root.is_dir() {
        return None;
    }
    let repo_name = root
        .file_name()
        .map(|n| n.to_string_lossy().to_ascii_lowercase());

    let mut queue: VecDeque<(PathBuf, usize)> = VecDeque::new();
    queue.push_back((root.to_path_buf(), 0));

    let mut visited = 0usize;
    let mut best: Option<((u8, usize, String), PathBuf)> = None;

    while let Some((dir, depth)) = queue.pop_front() {
        if visited >= MAX_DIRS_VISITED {
            break;
        }
        visited += 1;

        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };

        let mut subdirs = Vec::new();
        for entry in entries.flatten() {
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            let path = entry.path();
            if ft.is_file() {
                if path
                    .extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("ico"))
                {
                    let rank = rank_ico(&path, depth, repo_name.as_deref());
                    let replace = match &best {
                        None => true,
                        Some((best_rank, _)) => rank < *best_rank,
                    };
                    if replace {
                        best = Some((rank, path));
                    }
                }
            } else if ft.is_dir() && depth < MAX_SEARCH_DEPTH {
                let name = entry.file_name();
                let name_str = name.to_string_lossy();
                if !should_skip_dir(&name_str) {
                    subdirs.push(path);
                }
            }
        }

        // Deterministic traversal order when approaching MAX_DIRS_VISITED.
        subdirs.sort();
        for sub in subdirs {
            queue.push_back((sub, depth + 1));
        }
    }

    best.map(|(_, path)| path)
}

fn should_skip_dir(name: &str) -> bool {
    name.starts_with('.')
        || SKIP_DIRS
            .iter()
            .any(|skip| skip.eq_ignore_ascii_case(name))
}

fn rank_ico(path: &Path, depth: usize, repo_name: Option<&str>) -> (u8, usize, String) {
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();

    let tier = if repo_name.is_some_and(|r| r == stem) {
        0
    } else if matches!(stem.as_str(), "icon" | "app" | "logo" | "favicon") {
        1
    } else {
        2
    };

    (tier, depth, path.to_string_lossy().to_ascii_lowercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "nyx-repo-icon-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    #[test]
    fn finds_repo_icon_from_nested_subdirectory_via_git_root() {
        let root = temp_dir("nested");
        let repo = root.join("Draco");
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        std::fs::create_dir_all(repo.join("assets")).unwrap();
        std::fs::create_dir_all(repo.join("src/ui")).unwrap();
        let ico = repo.join("assets/Draco.ico");
        std::fs::write(&ico, b"fake-ico").unwrap();

        let nested = repo.join("src/ui");
        assert_eq!(find_for_cwd(&nested.to_string_lossy()), Some(ico));

        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn prefers_repo_named_ico_over_generic_and_other_icons() {
        let root = temp_dir("rank");
        let repo = root.join("Draco");
        std::fs::create_dir_all(repo.join("assets")).unwrap();
        std::fs::write(repo.join("other.ico"), b"a").unwrap();
        std::fs::write(repo.join("icon.ico"), b"b").unwrap();
        let draco = repo.join("assets/Draco.ico");
        std::fs::write(&draco, b"c").unwrap();

        assert_eq!(find_in_dir(&repo), Some(draco));

        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn find_info_for_cwd_returns_repo_title_for_git_repo_and_icon_folder() {
        let root = temp_dir("title");
        let repo = root.join("Draco");
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        std::fs::create_dir_all(repo.join("src")).unwrap();

        let (icon, title) = find_info_for_cwd(&repo.join("src").to_string_lossy());
        assert!(icon.is_none());
        assert_eq!(title.as_deref(), Some("Draco"));

        let plain = root.join("PlainFolder");
        std::fs::create_dir_all(&plain).unwrap();
        assert_eq!(find_info_for_cwd(&plain.to_string_lossy()), (None, None));

        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn skips_build_and_hidden_directories() {
        let root = temp_dir("skip");
        let repo = root.join("EmptyRepo");
        std::fs::create_dir_all(repo.join("target/release")).unwrap();
        std::fs::create_dir_all(repo.join("node_modules/pkg")).unwrap();
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        std::fs::write(repo.join("target/release/EmptyRepo.ico"), b"a").unwrap();
        std::fs::write(repo.join("node_modules/pkg/icon.ico"), b"b").unwrap();
        std::fs::write(repo.join(".git/icon.ico"), b"c").unwrap();

        assert_eq!(find_in_dir(&repo), None);

        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn normalizes_wsl_and_msys_drive_paths() {
        assert_eq!(
            normalize_cwd("/mnt/c/Users/you/Desktop/projectGloria/Draco"),
            Some(PathBuf::from(r"C:\Users\you\Desktop\projectGloria\Draco"))
        );
        assert_eq!(
            normalize_cwd("/d/repos/Nyx"),
            Some(PathBuf::from(r"D:\repos\Nyx"))
        );
        assert_eq!(
            normalize_cwd(r"\\?\C:\Users\you\Desktop\Nyx"),
            Some(PathBuf::from(r"C:\Users\you\Desktop\Nyx"))
        );
    }
}
