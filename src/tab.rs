// SPDX-License-Identifier: MPL-2.0

//! Tabs hosted by the centre pane: code documents and image previews.

use crate::editor;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

const MAX_EDIT_BYTES: u64 = 4 * 1024 * 1024;

const IMAGE_EXTS: [&str; 7] = ["png", "jpg", "jpeg", "gif", "bmp", "webp", "svg"];

pub struct Doc {
    pub path: PathBuf,
    pub buffer: editor::Buffer,
    pub dirty: bool,
    pub mtime: Option<SystemTime>,
}

pub enum Tab {
    Code {
        doc: Doc,
    },
    Image {
        path: PathBuf,
        handle: cosmic::widget::image::Handle,
        dims: (u32, u32),
        zoom: f32,
    },
}

impl Tab {
    pub fn path(&self) -> &Path {
        match self {
            Self::Code { doc } => &doc.path,
            Self::Image { path, .. } => path,
        }
    }

    pub fn title(&self) -> String {
        self.path()
            .file_name()
            .map(|name| name.to_string_lossy().to_string())
            .unwrap_or_else(|| self.path().display().to_string())
    }

    pub fn tooltip(&self) -> String {
        self.path().display().to_string()
    }

    pub fn icon(&self) -> &'static str {
        match self {
            Self::Code { .. } => "text-x-generic-symbolic",
            Self::Image { .. } => "image-x-generic-symbolic",
        }
    }

    pub fn is_dirty(&self) -> bool {
        matches!(self, Self::Code { doc } if doc.dirty)
    }

    pub fn is_code(&self) -> bool {
        matches!(self, Self::Code { .. })
    }

    pub fn doc_mut(&mut self) -> Option<&mut Doc> {
        match self {
            Self::Code { doc } => Some(doc),
            Self::Image { .. } => None,
        }
    }

    pub fn doc(&self) -> Option<&Doc> {
        match self {
            Self::Code { doc } => Some(doc),
            Self::Image { .. } => None,
        }
    }
}

/// Load a tab from a path, choosing the code or image view.
pub fn load(path: &Path) -> Result<Tab, String> {
    if is_image(path) {
        let handle = cosmic::widget::image::Handle::from_path(path);
        let dims = image::image_dimensions(path).unwrap_or((1280, 720));
        return Ok(Tab::Image {
            path: path.to_path_buf(),
            handle,
            dims,
            zoom: 0.0,
        });
    }

    let meta = std::fs::metadata(path).map_err(|why| format!("{why}"))?;
    if meta.len() > MAX_EDIT_BYTES {
        return Err(format!(
            "{:.1} MB is larger than the {:.0} MB editing limit",
            meta.len() as f64 / 1_048_576.0,
            MAX_EDIT_BYTES as f64 / 1_048_576.0
        ));
    }

    let text =
        std::fs::read_to_string(path).map_err(|why| format!("binary or unreadable ({why})"))?;

    Ok(Tab::Code {
        doc: Doc {
            path: path.to_path_buf(),
            buffer: editor::Buffer::from_text(&text),
            dirty: false,
            mtime: meta.modified().ok(),
        },
    })
}

pub fn is_image(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .map(|ext| IMAGE_EXTS.contains(&ext.to_lowercase().as_str()))
        .unwrap_or(false)
}

/// Save a code document.
pub fn save(doc: &mut Doc) -> Result<(), String> {
    std::fs::write(&doc.path, doc.buffer.text()).map_err(|why| why.to_string())?;
    doc.dirty = false;
    doc.mtime = std::fs::metadata(&doc.path)
        .ok()
        .and_then(|meta| meta.modified().ok());
    Ok(())
}

/// Re-read a clean document when it changes on disk.
pub fn reload_if_clean(doc: &mut Doc) {
    if doc.dirty {
        return;
    }
    let Ok(meta) = std::fs::metadata(&doc.path) else {
        return;
    };
    let mtime = meta.modified().ok();
    if mtime == doc.mtime || meta.len() > MAX_EDIT_BYTES {
        return;
    }
    if let Ok(text) = std::fs::read_to_string(&doc.path) {
        doc.buffer = editor::Buffer::from_text(&text);
        doc.mtime = mtime;
    }
}
