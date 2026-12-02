// SPDX-License-Identifier: MPL-2.0

//! Read-only tools exposed to the model, contained to the project root.

use ignore::WalkBuilder;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

const MAX_RESULT: usize = 12_000;

pub fn definitions() -> Vec<Value> {
    vec![
        json!({
            "type": "function",
            "function": {
                "name": "file.read",
                "description": "Read a text file inside the project. Returns numbered lines.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "path": {"type": "string", "description": "Path relative to the project root"},
                        "start": {"type": "integer", "description": "First line (1-based, optional)"},
                        "end": {"type": "integer", "description": "Last line (inclusive, optional)"}
                    },
                    "required": ["path"]
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "dir.list",
                "description": "List files and directories inside the project.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "path": {"type": "string", "description": "Directory relative to the root; defaults to the root"},
                        "depth": {"type": "integer", "description": "Recursion depth, 1-3 (default 1)"}
                    }
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "file.write",
                "description": "Replace a file's contents. The user reviews a diff and must approve before anything changes. Prefer file.patch for small edits.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "path": {"type": "string", "description": "Path relative to the project root"},
                        "content": {"type": "string", "description": "The complete new file contents"},
                        "reason": {"type": "string", "description": "One line explaining why"}
                    },
                    "required": ["path", "content"]
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "file.patch",
                "description": "Replace one exact fragment in a file. The search text must appear exactly once. The user reviews a diff and must approve.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "path": {"type": "string", "description": "Path relative to the project root"},
                        "search": {"type": "string", "description": "Exact text to replace; must be unique in the file"},
                        "replace": {"type": "string", "description": "Replacement text"},
                        "reason": {"type": "string", "description": "One line explaining why"}
                    },
                    "required": ["path", "search", "replace"]
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "rag.search",
                "description": "Semantic search over the project index. Use it to find relevant code by meaning when you do not know the file name.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "query": {"type": "string", "description": "What you are looking for"},
                        "top_k": {"type": "integer", "description": "How many hits, 1-10 (default 4)"}
                    },
                    "required": ["query"]
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "search.text",
                "description": "Search for a case-insensitive text fragment across project files. Returns path:line matches.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "query": {"type": "string", "description": "Text to look for"},
                        "glob": {"type": "string", "description": "Optional filename filter such as *.rs"}
                    },
                    "required": ["query"]
                }
            }
        }),
    ]
}

pub struct WritePlan {
    pub path: PathBuf,
    pub old: String,
    pub new: String,
    pub diff: String,
    pub reason: String,
}

pub fn is_write_tool(name: &str) -> bool {
    matches!(name, "file.write" | "file.patch")
}

const SECRET_NAMES: [&str; 4] = [".env", "id_rsa", "id_ed25519", "credentials"];

/// Validate a write and build the diff that will be shown for approval.
pub fn prepare_write(root: &Path, name: &str, args: &Value) -> Result<WritePlan, String> {
    let relative = args.get("path").and_then(Value::as_str).unwrap_or("");
    if relative.is_empty() {
        return Err("path is required".into());
    }

    let root_canon = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    let target = root_canon.join(relative);
    let parent = target.parent().ok_or("path has no parent")?;
    // The parent may not exist yet for a new file; validate the nearest
    // existing ancestor instead, and create the rest on apply.
    let mut ancestor = parent;
    while !ancestor.exists() {
        ancestor = ancestor.parent().ok_or("path is outside the project")?;
    }
    let ancestor_canon = ancestor
        .canonicalize()
        .map_err(|why| format!("{relative}: {why}"))?;
    if !ancestor_canon.starts_with(&root_canon) {
        return Err("path is outside the project".into());
    }

    let file_name = target
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_default();
    let lower = file_name.to_lowercase();
    if SECRET_NAMES.iter().any(|secret| lower == *secret)
        || lower.ends_with(".pem")
        || lower.ends_with(".key")
        || lower.ends_with(".p12")
    {
        return Err("refusing to write to a secret-like file".into());
    }
    if relative.split('/').any(|part| part == ".git") {
        return Err("refusing to write inside .git".into());
    }

    let old = std::fs::read_to_string(&target).unwrap_or_default();
    let reason = args
        .get("reason")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();

    let new = match name {
        "file.write" => args
            .get("content")
            .and_then(Value::as_str)
            .ok_or("content is required")?
            .to_string(),
        "file.patch" => {
            let search = args
                .get("search")
                .and_then(Value::as_str)
                .ok_or("search is required")?;
            let replace = args
                .get("replace")
                .and_then(Value::as_str)
                .ok_or("replace is required")?;
            let count = old.matches(search).count();
            if count == 0 {
                return Err("search text not found in the file".into());
            }
            if count > 1 {
                return Err(format!(
                    "search text appears {count} times; include more context"
                ));
            }
            old.replacen(search, replace, 1)
        }
        other => return Err(format!("not a write tool: {other}")),
    };

    if new == old {
        return Err("the edit would not change the file".into());
    }

    let diff = similar::TextDiff::from_lines(&old, &new)
        .unified_diff()
        .context_radius(3)
        .header(&format!("a/{relative}"), &format!("b/{relative}"))
        .to_string();

    Ok(WritePlan {
        path: target,
        old,
        new,
        diff,
        reason,
    })
}

pub fn apply(plan: &WritePlan) -> Result<(), String> {
    if let Some(parent) = plan.path.parent() {
        std::fs::create_dir_all(parent).map_err(|why| why.to_string())?;
    }
    let temp = plan.path.with_extension("cossi-tmp");
    std::fs::write(&temp, &plan.new).map_err(|why| why.to_string())?;
    std::fs::rename(&temp, &plan.path).map_err(|why| why.to_string())?;
    Ok(())
}

pub fn audit(plan: &WritePlan, approved: bool) {
    let Some(dir) = dirs::data_dir().map(|dir| dir.join("cossi")) else {
        return;
    };
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    let entry = serde_json::json!({
        "ts": chrono::Utc::now().to_rfc3339(),
        "path": plan.path.display().to_string(),
        "approved": approved,
        "reason": plan.reason,
        "bytes_before": plan.old.len(),
        "bytes_after": plan.new.len(),
    });
    use std::io::Write;
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("audit.jsonl"))
    {
        let _ = writeln!(file, "{entry}");
    }
}

pub fn execute(root: &Path, name: &str, args: &Value) -> String {
    let result = match name {
        "file.read" => file_read(root, args),
        "dir.list" => dir_list(root, args),
        "search.text" => search_text(root, args),
        other => Err(format!("unknown tool: {other}")),
    };

    match result {
        Ok(text) => truncate(text),
        Err(why) => format!("error: {why}"),
    }
}

fn truncate(text: String) -> String {
    if text.len() <= MAX_RESULT {
        return text;
    }
    let mut cut = MAX_RESULT;
    while !text.is_char_boundary(cut) && cut > 0 {
        cut -= 1;
    }
    format!("{}\n… truncated", &text[..cut])
}

fn resolve(root: &Path, relative: &str) -> Result<PathBuf, String> {
    let root_canon = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    let candidate = if relative.trim().is_empty() {
        root_canon.clone()
    } else {
        root_canon.join(relative)
    };
    let canonical = candidate
        .canonicalize()
        .map_err(|_| format!("no such path: {relative}"))?;
    if !canonical.starts_with(&root_canon) {
        return Err("path is outside the project".into());
    }
    Ok(canonical)
}

fn file_read(root: &Path, args: &Value) -> Result<String, String> {
    let path = args.get("path").and_then(Value::as_str).unwrap_or("");
    if path.is_empty() {
        return Err("path is required".into());
    }
    let start = args.get("start").and_then(Value::as_u64).unwrap_or(1) as usize;
    let end = args.get("end").and_then(Value::as_u64).map(|v| v as usize);

    let resolved = resolve(root, path)?;
    let meta = std::fs::metadata(&resolved).map_err(|why| why.to_string())?;
    if meta.len() > 1_048_576 {
        return Err("file is larger than 1 MB".into());
    }
    let text = std::fs::read_to_string(&resolved)
        .map_err(|_| "file is binary or unreadable".to_string())?;

    let lines: Vec<&str> = text.lines().collect();
    let total = lines.len();
    let first = start.max(1);
    let last = end.unwrap_or(first + 199).min(total.max(first));

    let mut out = format!("{path} ({total} lines)\n");
    for index in first..=last {
        if index > total {
            break;
        }
        out.push_str(&format!("{:>5}| {}\n", index, lines[index - 1]));
    }
    Ok(out)
}

fn dir_list(root: &Path, args: &Value) -> Result<String, String> {
    let relative = args.get("path").and_then(Value::as_str).unwrap_or("");
    let depth = args
        .get("depth")
        .and_then(Value::as_u64)
        .unwrap_or(1)
        .clamp(1, 3) as usize;

    let base = resolve(root, relative)?;
    let mut out = String::new();
    let mut count = 0;

    for entry in WalkBuilder::new(&base)
        .max_depth(Some(depth))
        .hidden(false)
        .git_ignore(true)
        .build()
        .filter_map(Result::ok)
        .skip(1)
    {
        if count >= 200 {
            out.push_str("… truncated\n");
            break;
        }
        let path = entry.path();
        let Ok(stripped) = path.strip_prefix(&base) else {
            continue;
        };
        let mut line = stripped.display().to_string();
        if entry.file_type().is_some_and(|kind| kind.is_dir()) {
            line.push('/');
        }
        out.push_str(&line);
        out.push('\n');
        count += 1;
    }

    if out.is_empty() {
        out.push_str("(empty)\n");
    }
    Ok(out)
}

fn search_text(root: &Path, args: &Value) -> Result<String, String> {
    let query = args
        .get("query")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_lowercase();
    if query.is_empty() {
        return Err("query is required".into());
    }
    let glob = args.get("glob").and_then(Value::as_str);

    let mut out = String::new();
    let mut hits = 0;

    for entry in WalkBuilder::new(root)
        .hidden(false)
        .git_ignore(true)
        .build()
        .filter_map(Result::ok)
    {
        if hits >= 40 {
            break;
        }
        if !entry.file_type().is_some_and(|kind| kind.is_file()) {
            continue;
        }
        let path = entry.path();
        if let Some(glob) = glob
            && !matches_glob(glob, &path.to_string_lossy())
        {
            continue;
        }
        let Ok(meta) = entry.metadata() else { continue };
        if meta.len() > 524_288 {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(path) else {
            continue;
        };
        let relative = path.strip_prefix(root).unwrap_or(path).display();
        for (index, line) in text.lines().enumerate() {
            if hits >= 40 {
                break;
            }
            if line.to_lowercase().contains(&query) {
                hits += 1;
                let trimmed: String = line.trim().chars().take(200).collect();
                out.push_str(&format!("{relative}:{}: {trimmed}\n", index + 1));
            }
        }
    }

    if out.is_empty() {
        out.push_str("no matches\n");
    }
    Ok(out)
}

fn matches_glob(pattern: &str, value: &str) -> bool {
    let pattern = pattern.trim();
    if pattern.is_empty() {
        return true;
    }
    if pattern.starts_with('*') && pattern[1..].find('*').is_none() {
        return value.ends_with(&pattern[1..]);
    }

    // Tiny wildcard matcher: `*` and `?`. Enough for filename filters.
    let p: Vec<char> = pattern.chars().collect();
    let v: Vec<char> = value.chars().collect();
    let (mut pi, mut vi) = (0usize, 0usize);
    let (mut star, mut mark) = (None, 0usize);

    while vi < v.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == v[vi]) {
            pi += 1;
            vi += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            mark = vi;
            pi += 1;
        } else if let Some(star_index) = star {
            pi = star_index + 1;
            mark += 1;
            vi = mark;
        } else {
            return false;
        }
    }

    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}
