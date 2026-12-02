// SPDX-License-Identifier: MPL-2.0

//! Filesystem watching for the explorer and open documents.

use notify::{RecursiveMode, Watcher as _};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, mpsc};

/// Keeps the underlying `notify` watcher alive for as long as the app runs.
pub struct FsWatcher {
    pub rx: Arc<Mutex<mpsc::Receiver<()>>>,
    _watcher: notify::RecommendedWatcher,
}

pub fn spawn(root: PathBuf) -> Option<FsWatcher> {
    let (tx, rx) = mpsc::channel::<()>();
    let tx = Mutex::new(tx);

    let mut watcher = notify::recommended_watcher(
        move |result: notify::Result<notify::Event>| {
            let Ok(event) = result else { return };
            if event.kind.is_modify()
                || event.kind.is_create()
                || event.kind.is_remove()
                || matches!(event.kind, notify::EventKind::Any)
            {
                if let Ok(guard) = tx.lock() {
                    let _ = guard.send(());
                }
            }
        },
    )
    .ok()?;

    watcher.watch(&root, RecursiveMode::Recursive).ok()?;

    Some(FsWatcher {
        rx: Arc::new(Mutex::new(rx)),
        _watcher: watcher,
    })
}

impl FsWatcher {
    /// Drain pending events, returning true if anything changed.
    pub fn drain(&self) -> bool {
        let Ok(receiver) = self.rx.lock() else {
            return false;
        };
        let mut changed = false;
        while receiver.try_recv().is_ok() {
            changed = true;
        }
        changed
    }
}

/// Parse `git status --porcelain=v1 -z` into a path -> code map.
pub async fn git_status(root: PathBuf) -> std::collections::HashMap<PathBuf, String> {
    use std::collections::HashMap;

    let output = tokio::process::Command::new("git")
        .arg("-C")
        .arg(&root)
        .args(["status", "--porcelain=v1", "-z"])
        .output()
        .await;

    let mut map = HashMap::new();
    let Ok(output) = output else { return map };
    if !output.status.success() {
        return map;
    }

    let raw = String::from_utf8_lossy(&output.stdout);
    let mut parts = raw.split('\0');
    while let Some(entry) = parts.next() {
        if entry.len() < 4 {
            continue;
        }
        let code = entry[..2].to_string();
        let path = &entry[3..];
        map.insert(root.join(path), code);
    }
    map
}
