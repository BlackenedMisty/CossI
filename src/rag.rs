// SPDX-License-Identifier: MPL-2.0

//! Per-project vector index built with the CPU lane's embedding model.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

const CHUNK_CHARS: usize = 1200;
const OVERLAP: usize = 200;
const MAX_FILE_BYTES: u64 = 524_288;

const EXTENSIONS: [&str; 20] = [
    "rs", "go", "py", "js", "ts", "tsx", "jsx", "md", "json", "toml", "yaml", "yml", "css", "html",
    "sh", "sql", "c", "h", "cpp", "java",
];

#[derive(Clone, Serialize, Deserialize)]
pub struct Chunk {
    pub path: String,
    pub start_line: usize,
    pub end_line: usize,
    pub text: String,
}

#[derive(Serialize, Deserialize)]
struct Meta {
    model: String,
    dims: usize,
    chunks: usize,
    indexed_at: String,
    files: BTreeMap<String, String>,
}

#[derive(Clone)]
pub struct RagIndex {
    pub chunks: Vec<Chunk>,
    pub vectors: Vec<Vec<f32>>,
    pub model: String,
    pub dims: usize,
    pub dir: PathBuf,
}

impl std::fmt::Debug for RagIndex {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RagIndex")
            .field("chunks", &self.chunks.len())
            .field("dims", &self.dims)
            .field("model", &self.model)
            .finish()
    }
}

pub fn index_dir(root: &Path) -> Option<PathBuf> {
    let data = dirs::data_dir()?.join("cossi").join("index");
    let canonical = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    let mut hasher = Sha256::new();
    hasher.update(canonical.display().to_string().as_bytes());
    let digest = hasher.finalize();
    Some(data.join(format!("{:x}", digest)[..16].to_string()))
}

pub fn load(root: &Path) -> Option<RagIndex> {
    let dir = index_dir(root)?;
    let meta: Meta =
        serde_json::from_str(&std::fs::read_to_string(dir.join("meta.json")).ok()?).ok()?;
    let raw = std::fs::read(dir.join("vectors.bin")).ok()?;
    let mut vectors = Vec::with_capacity(meta.chunks);
    let stride = meta.dims * 4;
    for index in 0..meta.chunks {
        let start = index * stride;
        let end = start + stride;
        if end > raw.len() {
            break;
        }
        let mut values = Vec::with_capacity(meta.dims);
        for slot in raw[start..end].chunks_exact(4) {
            values.push(f32::from_le_bytes([slot[0], slot[1], slot[2], slot[3]]));
        }
        vectors.push(values);
    }

    let chunks = std::fs::read_to_string(dir.join("chunks.jsonl"))
        .ok()?
        .lines()
        .filter_map(|line| serde_json::from_str::<Chunk>(line).ok())
        .collect::<Vec<_>>();

    if chunks.len() != vectors.len() || chunks.is_empty() {
        return None;
    }

    Some(RagIndex {
        chunks,
        vectors,
        model: meta.model,
        dims: meta.dims,
        dir,
    })
}

fn collect_chunks(root: &Path) -> (Vec<Chunk>, BTreeMap<String, String>) {
    let mut chunks = Vec::new();
    let mut files = BTreeMap::new();

    for entry in ignore::WalkBuilder::new(root)
        .hidden(false)
        .git_ignore(true)
        .build()
        .filter_map(Result::ok)
    {
        if !entry.file_type().is_some_and(|kind| kind.is_file()) {
            continue;
        }
        let path = entry.path();
        let extension = path
            .extension()
            .and_then(|ext| ext.to_str())
            .unwrap_or("")
            .to_lowercase();
        if !EXTENSIONS.contains(&extension.as_str()) {
            continue;
        }
        let Ok(meta) = entry.metadata() else { continue };
        if meta.len() > MAX_FILE_BYTES {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(path) else {
            continue;
        };
        if text.trim().is_empty() {
            continue;
        }

        let relative = path
            .strip_prefix(root)
            .unwrap_or(path)
            .display()
            .to_string();
        files.insert(
            relative.clone(),
            format!("{:x}", Sha256::digest(text.as_bytes())),
        );

        let mut offset = 0;
        while offset < text.len() {
            let mut end = (offset + CHUNK_CHARS).min(text.len());
            while end > offset && !text.is_char_boundary(end) {
                end -= 1;
            }
            if end == offset {
                break;
            }
            let body = &text[offset..end];
            if !body.trim().is_empty() {
                let start_line = text[..offset].matches('\n').count() + 1;
                let end_line = start_line + body.matches('\n').count();
                chunks.push(Chunk {
                    path: relative.clone(),
                    start_line,
                    end_line,
                    text: body.to_string(),
                });
            }
            if end >= text.len() {
                break;
            }
            let mut next = (end).saturating_sub(OVERLAP);
            while next > offset && !text.is_char_boundary(next) {
                next -= 1;
            }
            offset = if next > offset { next } else { end };
        }
    }

    (chunks, files)
}

pub async fn build(
    root: PathBuf,
    endpoint: String,
    model: String,
    force: bool,
) -> Result<RagIndex, String> {
    let Some(dir) = index_dir(&root) else {
        return Err("no data directory".into());
    };
    std::fs::create_dir_all(&dir).map_err(|why| why.to_string())?;

    let (chunks, files) = collect_chunks(&root);

    if !force
        && let Ok(raw) = std::fs::read_to_string(dir.join("meta.json"))
        && let Ok(meta) = serde_json::from_str::<Meta>(&raw)
        && meta.model == model
        && meta.files == files
        && let Some(index) = load(&root)
    {
        return Ok(index);
    }

    if chunks.is_empty() {
        return Err("no indexable files found".into());
    }

    let client = reqwest::Client::new();
    let mut vectors: Vec<Vec<f32>> = Vec::with_capacity(chunks.len());

    for batch in chunks.chunks(16) {
        let inputs: Vec<&str> = batch.iter().map(|chunk| chunk.text.as_str()).collect();
        let response = client
            .post(format!("{}/api/embed", endpoint.trim_end_matches('/')))
            .json(&serde_json::json!({
                "model": model,
                "input": inputs,
                "options": { "num_ctx": 512 }
            }))
            .timeout(std::time::Duration::from_secs(180))
            .send()
            .await
            .map_err(|why| why.to_string())?;

        if !response.status().is_success() {
            return Err(format!("embedding failed: HTTP {}", response.status()));
        }

        let value: serde_json::Value = response.json().await.map_err(|why| why.to_string())?;
        let embeddings = value
            .get("embeddings")
            .and_then(|value| value.as_array())
            .ok_or("no embeddings in response")?;

        for embedding in embeddings {
            let vector: Vec<f32> = embedding
                .as_array()
                .map(|values| {
                    values
                        .iter()
                        .filter_map(|value| value.as_f64().map(|value| value as f32))
                        .collect()
                })
                .unwrap_or_default();
            vectors.push(vector);
        }
    }

    if vectors.len() != chunks.len() {
        return Err(format!(
            "embedding count mismatch: {} chunks, {} vectors",
            chunks.len(),
            vectors.len()
        ));
    }

    let dims = vectors.first().map(Vec::len).unwrap_or(0);

    let mut bytes = Vec::with_capacity(chunks.len() * dims * 4);
    for vector in &vectors {
        for value in vector {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
    }
    std::fs::write(dir.join("vectors.bin"), bytes).map_err(|why| why.to_string())?;

    let mut jsonl = String::new();
    for chunk in &chunks {
        jsonl.push_str(&serde_json::to_string(chunk).map_err(|why| why.to_string())?);
        jsonl.push('\n');
    }
    std::fs::write(dir.join("chunks.jsonl"), jsonl).map_err(|why| why.to_string())?;

    let meta = Meta {
        model: model.clone(),
        dims,
        chunks: chunks.len(),
        indexed_at: chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string(),
        files,
    };
    std::fs::write(
        dir.join("meta.json"),
        serde_json::to_string_pretty(&meta).map_err(|why| why.to_string())?,
    )
    .map_err(|why| why.to_string())?;

    Ok(RagIndex {
        chunks,
        vectors,
        model,
        dims,
        dir,
    })
}

pub fn embed_blocking(endpoint: &str, model: &str, text: &str) -> Result<Vec<f32>, String> {
    let client = reqwest::blocking::Client::builder()
        .timeout(std::time::Duration::from_secs(20))
        .build()
        .map_err(|why| why.to_string())?;
    let value: serde_json::Value = client
        .post(format!("{}/api/embed", endpoint.trim_end_matches('/')))
        .json(&serde_json::json!({
            "model": model,
            "input": [text],
            "options": { "num_ctx": 512 }
        }))
        .send()
        .map_err(|why| why.to_string())?
        .json()
        .map_err(|why| why.to_string())?;

    value
        .get("embeddings")
        .and_then(|value| value.as_array())
        .and_then(|value| value.first())
        .and_then(|value| value.as_array())
        .map(|values| {
            values
                .iter()
                .filter_map(|value| value.as_f64().map(|value| value as f32))
                .collect()
        })
        .ok_or_else(|| "no embedding returned".to_string())
}

/// Cosine similarity plus a small keyword boost, so exact identifiers win ties.
pub fn search_with(
    index: &RagIndex,
    query_vector: &[f32],
    query: &str,
    k: usize,
) -> Vec<(f32, usize)> {
    let words: Vec<String> = query
        .to_lowercase()
        .split(|character: char| !character.is_alphanumeric() && character != '_')
        .filter(|word| word.len() >= 3)
        .map(str::to_string)
        .collect();

    let query_norm = norm(query_vector);
    let mut scored: Vec<(f32, usize)> = index
        .vectors
        .iter()
        .enumerate()
        .map(|(slot, vector)| {
            let cosine = if vector.len() == query_vector.len() && query_norm > 0.0 {
                dot(vector, query_vector) / (norm(vector) * query_norm + 1e-9)
            } else {
                0.0
            };

            let lower = index.chunks[slot].text.to_lowercase();
            let hits = words
                .iter()
                .filter(|word| lower.contains(word.as_str()))
                .count();
            let boost = (hits as f32 * 0.04).min(0.24);

            (cosine + boost, slot)
        })
        .collect();

    scored.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    scored.truncate(k.max(1));
    scored
}

fn dot(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

fn norm(a: &[f32]) -> f32 {
    dot(a, a).sqrt()
}
