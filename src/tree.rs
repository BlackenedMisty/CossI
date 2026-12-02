// SPDX-License-Identifier: MPL-2.0

//! A flatten-and-expand directory tree for the explorer pane.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

/// Directories that are never useful in a source tree and are expensive to walk.
pub const SKIP_DIRS: [&str; 9] = [
    ".git",
    "target",
    "node_modules",
    ".venv",
    "venv",
    "dist",
    ".next",
    "__pycache__",
    ".pytest_cache",
];

pub fn skipped(name: &str) -> bool {
    SKIP_DIRS.contains(&name)
}

#[derive(Debug, Clone)]
pub struct Entry {
    pub path: PathBuf,
    pub name: String,
    pub is_dir: bool,
    pub depth: usize,
    pub expanded: bool,
    /// True when the directory has no visible children.
    pub empty_dir: bool,
}

fn read_children(dir: &Path, depth: usize) -> Vec<Entry> {
    let Ok(read) = fs::read_dir(dir) else {
        return Vec::new();
    };

    let mut entries: Vec<Entry> = read
        .filter_map(Result::ok)
        .filter_map(|item| {
            let name = item.file_name().to_string_lossy().to_string();
            if name.starts_with('.') && name != ".gitignore" && name != ".env.example" {
                return None;
            }
            let path = item.path();
            let file_type = item.file_type().ok()?;
            let is_dir = file_type.is_dir();
            if is_dir && skipped(&name) {
                return None;
            }
            Some(Entry {
                path,
                name,
                is_dir,
                depth,
                expanded: false,
                empty_dir: false,
            })
        })
        .collect();

    // Directories first, then case-insensitive name.
    entries.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });

    entries
}

#[derive(Debug)]
pub struct Tree {
    pub root: PathBuf,
    pub entries: Vec<Entry>,
    pub selected: Option<PathBuf>,
}

impl Tree {
    pub fn load(root: PathBuf) -> Self {
        let mut tree = Self {
            entries: read_children(&root, 0),
            root,
            selected: None,
        };
        // Mark empty dirs once, so the chevron can be hidden.
        for index in 0..tree.entries.len() {
            tree.refresh_empty(index);
        }
        tree
    }

    fn refresh_empty(&mut self, index: usize) {
        if index >= self.entries.len() {
            return;
        }
        let entry = &mut self.entries[index];
        if entry.is_dir {
            entry.empty_dir = match fs::read_dir(&entry.path) {
                Ok(read) => !read.filter_map(Result::ok).any(|item| {
                    let name = item.file_name().to_string_lossy().to_string();
                    !(name.starts_with('.') && name != ".gitignore")
                        && !(item
                            .file_type()
                            .map(|kind| kind.is_dir())
                            .unwrap_or(false)
                            && skipped(&name))
                }),
                Err(_) => true,
            };
        }
    }

    /// Expand or collapse a directory in place.
    pub fn toggle(&mut self, path: &Path) {
        let Some(index) = self.entries.iter().position(|entry| entry.path == path) else {
            return;
        };
        if !self.entries[index].is_dir {
            return;
        }

        if self.entries[index].expanded {
            self.entries[index].expanded = false;
            let depth = self.entries[index].depth;
            let mut end = index + 1;
            while end < self.entries.len() && self.entries[end].depth > depth {
                end += 1;
            }
            self.entries.drain(index + 1..end);
        } else {
            self.entries[index].expanded = true;
            let depth = self.entries[index].depth;
            let path = self.entries[index].path.clone();
            let mut children = read_children(&path, depth + 1);
            for child in &mut children {
                if child.is_dir {
                    let probe = child.path.clone();
                    child.empty_dir = match fs::read_dir(&probe) {
                        Ok(read) => !read.filter_map(Result::ok).any(|item| {
                            let name = item.file_name().to_string_lossy().to_string();
                            !name.starts_with('.')
                        }),
                        Err(_) => true,
                    };
                }
            }
            self.entries.splice(index + 1..index + 1, children);
        }
    }

    /// Reveal a path by expanding its ancestors.
    #[allow(dead_code)]
    pub fn reveal(&mut self, target: &Path) {
        let mut ancestor = target.parent();
        let mut to_open = Vec::new();
        while let Some(dir) = ancestor {
            if !dir.starts_with(&self.root) || dir == self.root {
                break;
            }
            to_open.push(dir.to_path_buf());
            ancestor = dir.parent();
        }
        for dir in to_open.into_iter().rev() {
            if let Some(index) = self.entries.iter().position(|entry| entry.path == dir)
                && !self.entries[index].expanded
            {
                self.toggle(&dir);
            }
        }
    }

    /// Rebuild the tree from disk while keeping expanded folders and selection.
    pub fn reload_preserving(&mut self) {
        let expanded: HashSet<PathBuf> = self
            .entries
            .iter()
            .filter(|entry| entry.expanded)
            .map(|entry| entry.path.clone())
            .collect();
        let selected = self.selected.clone();

        self.entries = read_children(&self.root, 0);
        for index in 0..self.entries.len() {
            self.refresh_empty(index);
        }

        let mut ordered: Vec<PathBuf> = expanded.into_iter().collect();
        ordered.sort_by_key(|path| path.components().count());
        for path in ordered {
            self.toggle(&path);
        }

        self.selected = selected;
    }

    pub fn select(&mut self, path: PathBuf) {
        self.selected = Some(path);
    }

    /// Count of direct children, used in the status bar.
    pub fn top_level_count(&self) -> usize {
        self.entries.iter().filter(|entry| entry.depth == 0).count()
    }
}
