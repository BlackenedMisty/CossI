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
