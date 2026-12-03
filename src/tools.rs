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
                "description": "Read a text file inside the project. Returns numbered lines. Reading is permission-gated: the owner is asked once, then the approval is remembered in global config; secret-like files stay denied.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "path": {"type": "string", "description": "Path relative to the project root"},
                        "start": {"type": "integer", "description": "First line (1-based, optional)"},
                        "end": {"type": "integer", "description": "Last line (inclusive, optional)"},
                        "reason": {"type": "string", "description": "One line explaining why you need this file"}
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
                "name": "shell.exec",
                "description": "Run a command in the project after the user approves it. There is no shell: pipes and redirection are not interpreted. Pass argv as an array; commands that need a shell can use [\"sh\", \"-c\", \"…\"]. Interactive prompts will fail.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "argv": {
                            "type": "array",
                            "items": {"type": "string"},
                            "description": "Program and arguments, for example [\"cargo\", \"test\"]"
                        },
                        "command": {"type": "string", "description": "Alternatively a command line split on spaces; quotes are supported"},
                        "cwd": {"type": "string", "description": "Working directory relative to the project root"},
                        "timeout_secs": {"type": "integer", "description": "Kill after this many seconds (default 120, max 600)"},
                        "reason": {"type": "string", "description": "One line explaining why"}
                    }
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "git.status",
                "description": "Show short git status for the project.",
                "parameters": {"type": "object", "properties": {}}
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "git.diff",
                "description": "Show the current git diff, optionally limited to one path or staged. While file reads are gated, only file-level stats are returned.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "path": {"type": "string", "description": "Optional path relative to the project root"},
                        "staged": {"type": "boolean", "description": "Show staged changes instead of unstaged"}
                    }
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "git.add",
                "description": "Stage files for commit. The user approves the exact command first.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "paths": {
                            "type": "array",
                            "items": {"type": "string"},
                            "description": "Paths relative to the project root; omit to stage every change"
                        },
                        "reason": {"type": "string", "description": "One line explaining why"}
                    }
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "git.commit",
                "description": "Create a git commit. Paths are staged first when given. The user approves the exact commands first.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "message": {"type": "string", "description": "Commit message"},
                        "paths": {
                            "type": "array",
                            "items": {"type": "string"},
                            "description": "Optional paths to stage before committing; omit to commit what is already staged"
                        },
                        "reason": {"type": "string", "description": "One line explaining why"}
                    },
                    "required": ["message"]
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "git.push",
                "description": "Push commits to a remote. The user approves the exact command first. Credential prompts are disabled, so this fails fast instead of hanging.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "remote": {"type": "string", "description": "Remote name or URL; defaults to the branch upstream or origin"},
                        "branch": {"type": "string", "description": "Branch to push; defaults to the current branch"},
                        "set_upstream": {"type": "boolean", "description": "Also set the upstream for the branch"},
                        "reason": {"type": "string", "description": "One line explaining why"}
                    }
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "knowledge.search",
                "description": "Search the agent knowledge base (system knowledge, skills, NAS/POP setup, plans.md, embeddings) AND project knowledge. Use this before telling the owner you can't do something or asking them. Returns locations/snippets.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "query": {"type": "string", "description": "What you need to know (e.g. how to start comfyUI on nas, avoid overloading models, web search, ports)"},
                        "top_k": {"type": "integer", "description": "Max results (1-10, default 4)"}
                    },
                    "required": ["query"]
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "knowledge.get",
                "description": "Fetch a specific knowledge document (e.g. plans.md, AGENTS.md, SKILL.md, NAS/POP runbook) by path or id from the knowledge base.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "path": {"type": "string", "description": "Knowledge doc path or id"}
                    },
                    "required": ["path"]
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "web.search",
                "description": "Normal web search via DuckDuckGo (Instant Answer API). Use to find out why something is failing, look up docs, before asking the owner. Returns titles, URLs and snippets.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "query": {"type": "string", "description": "Search query"},
                        "limit": {"type": "integer", "description": "Max results 1-10 (default 5)"}
                    },
                    "required": ["query"]
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "web.fetch",
                "description": "Fetch a web page (http/https) and return its text, truncated. Use after web.search to read a specific page.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "url": {"type": "string", "description": "Absolute http(s) URL"}
                    },
                    "required": ["url"]
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "web.crawl",
                "description": "Study a site deeply: runs gpt-crawler (deep=true, default) into the knowledge base; set deep=false for the built-in shallow same-host crawl. Build mode only. Returns paths + sizes of saved knowledge docs.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "url": {"type": "string", "description": "Starting http(s) URL"},
                        "max_pages": {"type": "integer", "description": "Max pages 1-100 (default 20 for deep, 5 for shallow)"},
                        "deep": {"type": "boolean", "description": "Use gpt-crawler deep crawl (default true); false = built-in shallow crawl"},
                        "selector": {"type": "string", "description": "CSS selector for deep crawl (default body)"},
                        "match": {"type": "string", "description": "URL glob to follow for deep crawl"}
                    },
                    "required": ["url"]
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "system.check",
                "description": "Hard-coded system check: scan known ports (ollama/ComfyUI/DAZ/apps2) and list loaded Ollama models per lane. Call BEFORE starting/loading models to avoid overloading NAS/POP and overwriting ports.",
                "parameters": {
                    "type": "object",
                    "properties": {},
                    "required": []
                }
            }
        }),
        json!({
            "type": "function",
            "function": {
                "name": "rag.search",
                "description": "Semantic search over the project index. Returns file locations only while file reads are gated; use file.read to open a hit.",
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
                "description": "Search for a case-insensitive text fragment across project files. Returns path:line matches; file contents require file.read approval.",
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

/// A read the model asked for. Nothing is read until the permission policy
/// allows it or the owner approves it.
pub struct ReadPlan {
    pub path: PathBuf,
    pub relative: String,
    pub start: usize,
    pub end: Option<usize>,
    pub reason: String,
}

/// Validate a read without touching the file contents.
pub fn prepare_read(root: &Path, args: &Value) -> Result<ReadPlan, String> {
    let relative = args.get("path").and_then(Value::as_str).unwrap_or("");
    if relative.is_empty() {
        return Err("path is required".into());
    }
    let resolved = resolve(root, relative)?;
    let meta = std::fs::metadata(&resolved).map_err(|why| why.to_string())?;
    if meta.is_dir() {
        return Err(format!("{relative} is a directory"));
    }
    if meta.len() > 1_048_576 {
        return Err("file is larger than 1 MB".into());
    }
    let start = args.get("start").and_then(Value::as_u64).unwrap_or(1) as usize;
    let end = args.get("end").and_then(Value::as_u64).map(|v| v as usize);
    let reason = args
        .get("reason")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let root_canon = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    let relative = resolved
        .strip_prefix(&root_canon)
        .map(|path| path.display().to_string().replace('\\', "/"))
        .unwrap_or_else(|_| relative.to_string());

    Ok(ReadPlan {
        path: resolved,
        relative,
        start: start.max(1),
        end,
        reason,
    })
}

pub fn read_plan(plan: &ReadPlan) -> Result<String, String> {
    let text = std::fs::read_to_string(&plan.path)
        .map_err(|why| format!("could not read {}: {why}", plan.path.display()))?;
    let lines: Vec<&str> = text.lines().collect();
    let total = lines.len();
    let first = plan.start.max(1);
    let last = plan.end.unwrap_or(first + 199).min(total.max(first));

    let mut out = format!("{} ({total} lines)\n", plan.relative);
    for index in first..=last {
        if index > total {
            break;
        }
        out.push_str(&format!("{:>5}| {}\n", index, lines[index - 1]));
    }
    Ok(out)
}

pub fn is_write_tool(name: &str) -> bool {
    matches!(name, "file.write" | "file.patch")
}

#[derive(Clone, Debug)]
pub enum ActionKind {
    Exec,
    GitAdd,
    GitCommit,
    GitPush,
}

#[derive(Clone, Debug)]
pub struct CommandSpec {
    pub program: String,
    pub args: Vec<String>,
}

/// A command the model proposed. Nothing runs until the user approves it.
#[derive(Clone, Debug)]
pub struct ActionPlan {
    pub tool: String,
    pub kind: ActionKind,
    pub steps: Vec<CommandSpec>,
    pub cwd: PathBuf,
    pub timeout_secs: u64,
    pub detail: String,
    pub reason: String,
}

impl ActionPlan {
    pub fn title(&self) -> &'static str {
        match self.kind {
            ActionKind::Exec => "Run this command?",
            ActionKind::GitAdd => "Stage these files?",
            ActionKind::GitCommit => "Create this commit?",
            ActionKind::GitPush => "Push to a remote?",
        }
    }

    pub fn confirm_label(&self) -> &'static str {
        match self.kind {
            ActionKind::Exec => "Run",
            ActionKind::GitAdd => "Stage",
            ActionKind::GitCommit => "Commit",
            ActionKind::GitPush => "Push",
        }
    }
}

pub fn is_action_tool(name: &str) -> bool {
    matches!(name, "shell.exec" | "git.add" | "git.commit" | "git.push")
}

/// Tools that change the project, the repository, or the remote.
pub fn is_gated_tool(name: &str) -> bool {
    is_write_tool(name) || is_action_tool(name)
}

/// Validate an action and build the exact argv that will be shown for approval.
pub fn prepare_action(root: &Path, name: &str, args: &Value) -> Result<ActionPlan, String> {
    let root_canon = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    let reason = args
        .get("reason")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();

    let mut plan = match name {
        "shell.exec" => {
            let argv = exec_argv(args)?;
            let cwd = match args
                .get("cwd")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty())
            {
                Some(dir) => {
                    let path = resolve(&root_canon, dir)?;
                    if !path.is_dir() {
                        return Err(format!("cwd is not a directory: {dir}"));
                    }
                    path
                }
                None => root_canon.clone(),
            };
            let timeout_secs = args
                .get("timeout_secs")
                .and_then(Value::as_u64)
                .unwrap_or(120)
                .clamp(1, 600);
            let steps = vec![CommandSpec {
                program: argv[0].clone(),
                args: argv[1..].to_vec(),
            }];
            ActionPlan {
                tool: name.into(),
                kind: ActionKind::Exec,
                steps,
                cwd,
                timeout_secs,
                detail: String::new(),
                reason: reason.clone(),
            }
        }
        "git.add" => {
            let paths = paths_arg(args)?;
            let step = if paths.is_empty() {
                CommandSpec {
                    program: "git".into(),
                    args: vec!["add".into(), "-A".into()],
                }
            } else {
                let mut list = vec!["add".into(), "--".into()];
                list.extend(paths);
                CommandSpec {
                    program: "git".into(),
                    args: list,
                }
            };
            ActionPlan {
                tool: name.into(),
                kind: ActionKind::GitAdd,
                steps: vec![step],
                cwd: root_canon.clone(),
                timeout_secs: 60,
                detail: String::new(),
                reason: reason.clone(),
            }
        }
        "git.commit" => {
            let message = args
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string();
            if message.is_empty() {
                return Err("message is required".into());
            }
            if message.len() > 4096 {
                return Err("commit message is too long (max 4096 bytes)".into());
            }
            if message.contains('\0') {
                return Err("commit message contains a NUL byte".into());
            }
            let paths = paths_arg(args)?;
            let mut steps = Vec::new();
            if !paths.is_empty() {
                let mut list = vec!["add".into(), "--".into()];
                list.extend(paths);
                steps.push(CommandSpec {
                    program: "git".into(),
                    args: list,
                });
            }
            steps.push(CommandSpec {
                program: "git".into(),
                args: vec!["commit".into(), "-m".into(), message],
            });
            ActionPlan {
                tool: name.into(),
                kind: ActionKind::GitCommit,
                steps,
                cwd: root_canon.clone(),
                timeout_secs: 120,
                detail: String::new(),
                reason: reason.clone(),
            }
        }
        "git.push" => {
            let mut remote = args
                .get("remote")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_string);
            let mut branch = args
                .get("branch")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_string);
            let set_upstream = args
                .get("set_upstream")
                .and_then(Value::as_bool)
                .unwrap_or(false);

            if let Some(value) = &remote {
                validate_remote(value)?;
            }
            if let Some(value) = &branch {
                validate_branch(value)?;
            }

            let remotes = git_read(&root_canon, &["remote"]).unwrap_or_default();
            let has_remote = !remotes.trim().is_empty();
            if remote.is_none() && !has_remote {
                return Err(
                    "no git remote is configured; add one first or pass remote explicitly".into(),
                );
            }

            if remote.is_none() && branch.is_some() {
                let value = branch.clone().unwrap_or_default();
                let configured =
                    git_read(&root_canon, &["config", &format!("branch.{value}.remote")])
                        .unwrap_or_default();
                let resolved = if configured.trim().is_empty() {
                    "origin".to_string()
                } else {
                    configured.trim().to_string()
                };
                validate_remote(&resolved)?;
                remote = Some(resolved);
            }

            if remote.is_some() && branch.is_none() {
                let current = git_read(&root_canon, &["rev-parse", "--abbrev-ref", "HEAD"])
                    .unwrap_or_default();
                let current = current.trim();
                if current.is_empty() || current == "HEAD" {
                    return Err("cannot push: HEAD is detached".into());
                }
                validate_branch(current)?;
                branch = Some(current.to_string());
            }

            if set_upstream && (remote.is_none() || branch.is_none()) {
                return Err("set_upstream needs a remote and a branch".into());
            }

            let mut list = vec!["push".to_string()];
            if set_upstream {
                list.push("--set-upstream".into());
            }
            if let Some(value) = &remote {
                list.push(value.clone());
            }
            if let Some(value) = &branch {
                list.push(value.clone());
            }

            ActionPlan {
                tool: name.into(),
                kind: ActionKind::GitPush,
                steps: vec![CommandSpec {
                    program: "git".into(),
                    args: list,
                }],
                cwd: root_canon.clone(),
                timeout_secs: 300,
                detail: String::new(),
                reason: reason.clone(),
            }
        }
        other => return Err(format!("not an action tool: {other}")),
    };

    let mut detail = String::new();
    for step in &plan.steps {
        detail.push_str(&format!("$ {}\n", render_command(step)));
    }
    detail.push_str(&format!("cwd: {}\n", plan.cwd.display()));
    detail.push_str(&format!("timeout: {}s", plan.timeout_secs));
    if matches!(plan.kind, ActionKind::GitPush) {
        detail.push_str("\nnote: network operation; git credential prompts are disabled");
    }
    plan.detail = detail;
    Ok(plan)
}

fn exec_argv(args: &Value) -> Result<Vec<String>, String> {
    let argv: Vec<String> = if let Some(list) = args.get("argv").and_then(Value::as_array) {
        let mut argv = Vec::new();
        for item in list {
            let value = item
                .as_str()
                .ok_or("argv entries must be strings")?
                .to_string();
            argv.push(value);
        }
        argv
    } else if let Some(command) = args.get("command").and_then(Value::as_str) {
        split_command(command)?
    } else {
        return Err("argv or command is required".into());
    };

    if argv.is_empty() || argv[0].trim().is_empty() {
        return Err("the program name is empty".into());
    }
    if argv.iter().any(|value| value.contains('\0')) {
        return Err("a command argument contains a NUL byte".into());
    }
    if argv.len() > 256 {
        return Err("too many arguments (max 256)".into());
    }
    Ok(argv)
}

/// Split a command line without invoking a shell. Operators are rejected so
/// the preview cannot hide extra commands.
fn split_command(input: &str) -> Result<Vec<String>, String> {
    let chars: Vec<char> = input.chars().collect();
    let mut out = Vec::new();
    let mut current = String::new();
    let mut double = false;
    let mut started = false;
    let mut index = 0;

    while index < chars.len() {
        let ch = chars[index];
        if double {
            if ch == '"' {
                double = false;
            } else if ch == '\\' && index + 1 < chars.len() {
                index += 1;
                current.push(chars[index]);
            } else {
                current.push(ch);
            }
        } else {
            match ch {
                '"' => {
                    double = true;
                    started = true;
                }
                '\'' => {
                    index += 1;
                    while index < chars.len() && chars[index] != '\'' {
                        current.push(chars[index]);
                        index += 1;
                    }
                    if index >= chars.len() {
                        return Err("unterminated single quote".into());
                    }
                    started = true;
                }
                '\\' => {
                    if index + 1 < chars.len() {
                        index += 1;
                        current.push(chars[index]);
                        started = true;
                    }
                }
                '|' | ';' | '&' | '>' | '<' | '`' | '\n' | '\r' => {
                    return Err(format!(
                        "shell operator `{ch}` is not supported; pass argv, or wrap the line in sh -c"
                    ));
                }
                '$' if chars.get(index + 1) == Some(&'(') => {
                    return Err("command substitution is not supported; pass argv instead".into());
                }
                value if value.is_whitespace() => {
                    if started {
                        out.push(std::mem::take(&mut current));
                        started = false;
                    }
                }
                value => {
                    current.push(value);
                    started = true;
                }
            }
        }
        index += 1;
    }

    if double {
        return Err("unterminated double quote".into());
    }
    if started {
        out.push(current);
    }
    if out.is_empty() {
        return Err("command is empty".into());
    }
    Ok(out)
}

fn paths_arg(args: &Value) -> Result<Vec<String>, String> {
    let Some(items) = args.get("paths") else {
        return Ok(Vec::new());
    };
    if items.is_null() {
        return Ok(Vec::new());
    }
    let list = items
        .as_array()
        .ok_or("paths must be an array of strings")?;
    if list.len() > 200 {
        return Err("too many paths (max 200)".into());
    }
    let mut out = Vec::new();
    for item in list {
        let raw = item.as_str().ok_or("paths must be strings")?;
        if raw.trim().is_empty() {
            continue;
        }
        out.push(validate_rel_path(raw)?);
    }
    Ok(out)
}

fn validate_rel_path(raw: &str) -> Result<String, String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Err("path is empty".into());
    }
    if raw.starts_with('-') {
        return Err(format!("path looks like an option: {raw}"));
    }
    let path = Path::new(raw);
    if path.is_absolute() {
        return Err(format!("path must be relative to the project: {raw}"));
    }
    for component in path.components() {
        match component {
            std::path::Component::Normal(part) => {
                if part == std::ffi::OsStr::new(".git") {
                    return Err("refusing to touch .git".into());
                }
            }
            std::path::Component::CurDir => {}
            _ => return Err(format!("path escapes the project: {raw}")),
        }
    }
    Ok(raw.to_string())
}

fn validate_remote(value: &str) -> Result<(), String> {
    if value.starts_with('-') {
        return Err("remote must not start with a dash".into());
    }
    if value.contains("::") {
        return Err("git remote helpers are not allowed; use a name or an https/ssh URL".into());
    }
    if value.len() > 2048 {
        return Err("remote is too long".into());
    }
    let allowed = value
        .chars()
        .all(|ch| ch.is_ascii_alphanumeric() || "._/@:~+-%".contains(ch));
    if !allowed {
        return Err(format!("remote contains unsupported characters: {value}"));
    }
    Ok(())
}

fn validate_branch(value: &str) -> Result<(), String> {
    if value.starts_with('-') {
        return Err("branch must not start with a dash".into());
    }
    if value.len() > 255 {
        return Err("branch name is too long".into());
    }
    if value.contains("..") {
        return Err("branch name must not contain `..`".into());
    }
    if value.starts_with('/') || value.ends_with('/') || value.ends_with('.') {
        return Err("branch name has an invalid start or end".into());
    }
    let allowed = value
        .chars()
        .all(|ch| ch.is_ascii_alphanumeric() || "._/-".contains(ch));
    if !allowed {
        return Err(format!(
            "branch name contains unsupported characters: {value}"
        ));
    }
    Ok(())
}

fn quote(value: &str) -> String {
    let plain = !value.is_empty()
        && value
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || "._/-=:@".contains(ch));
    if plain {
        value.to_string()
    } else {
        format!("'{}'", value.replace('\'', "'\\''"))
    }
}

fn render_command(step: &CommandSpec) -> String {
    let mut out = quote(&step.program);
    for arg in &step.args {
        out.push(' ');
        out.push_str(&quote(arg));
    }
    out
}

/// Run an approved action. Audit is written here so the outcome travels with it.
pub async fn run_action(plan: ActionPlan) -> String {
    use std::process::Stdio;

    let mut report = String::new();
    let mut failed = false;

    for step in &plan.steps {
        report.push_str(&format!("$ {}\n", render_command(step)));
        let mut command = tokio::process::Command::new(&step.program);
        command
            .args(&step.args)
            .current_dir(&plan.cwd)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_PAGER", "cat")
            .env("PAGER", "cat")
            .env("NO_COLOR", "1")
            .env("TERM", "dumb");
        if step.program == "git" && std::env::var_os("GIT_SSH_COMMAND").is_none() {
            command.env("GIT_SSH_COMMAND", "ssh -o BatchMode=yes");
        }

        let run = command.output();
        match tokio::time::timeout(std::time::Duration::from_secs(plan.timeout_secs), run).await {
            Ok(Ok(output)) => {
                let mut text = String::from_utf8_lossy(&output.stdout).to_string();
                let stderr = String::from_utf8_lossy(&output.stderr);
                if !stderr.trim().is_empty() {
                    if !text.is_empty() && !text.ends_with('\n') {
                        text.push('\n');
                    }
                    text.push_str(stderr.trim_end());
                    text.push('\n');
                }
                if text.trim().is_empty() {
                    text.push_str("(no output)\n");
                }
                report.push_str(&text);
                if !output.status.success() {
                    let code = output
                        .status
                        .code()
                        .map(|code| code.to_string())
                        .unwrap_or_else(|| "signal".into());
                    report.push_str(&format!("exit status: {code}\n"));
                    failed = true;
                    break;
                }
            }
            Ok(Err(why)) => {
                report.push_str(&format!("error: could not run {} ({why})\n", step.program));
                failed = true;
                break;
            }
            Err(_) => {
                report.push_str(&format!("error: timed out after {}s\n", plan.timeout_secs));
                failed = true;
                break;
            }
        }
    }

    audit_action(&plan, true, if failed { "failed" } else { "ok" });
    truncate(report.trim_end().to_string())
}

pub fn audit_action(plan: &ActionPlan, approved: bool, outcome: &str) {
    if cfg!(test) {
        return;
    }
    let Some(dir) = dirs::data_dir().map(|dir| dir.join("cossi")) else {
        return;
    };
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    let entry = serde_json::json!({
        "ts": chrono::Utc::now().to_rfc3339(),
        "tool": plan.tool,
        "detail": plan.detail,
        "approved": approved,
        "reason": plan.reason,
        "result": outcome.chars().take(300).collect::<String>(),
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

pub fn audit_read(
    assistant: &str,
    relative: &str,
    start: usize,
    end: Option<usize>,
    policy: &str,
    decision: &str,
    reason: &str,
) {
    if cfg!(test) {
        return;
    }
    let Some(dir) = dirs::data_dir().map(|dir| dir.join("cossi")) else {
        return;
    };
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    let entry = serde_json::json!({
        "ts": chrono::Utc::now().to_rfc3339(),
        "kind": "read",
        "tool": "file.read",
        "assistant": assistant,
        "path": relative,
        "lines": match end { Some(end) => format!("{start}-{end}"), None => start.to_string() },
        "policy": policy,
        "decision": decision,
        "reason": reason,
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

/// Run a local read-only git command and return stdout.
fn git_read(root: &Path, args: &[&str]) -> Result<String, String> {
    let output = std::process::Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_PAGER", "cat")
        .env("NO_COLOR", "1")
        .output()
        .map_err(|why| why.to_string())?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!("git failed: {}", stderr.trim()));
    }
    Ok(String::from_utf8_lossy(&output.stdout).to_string())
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
    if cfg!(test) {
        return;
    }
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
        "git.status" => git_status(root),
        "git.diff" => git_diff(root, args),
        "web.search" => web_search(args),
        "web.fetch" => web_fetch(args),
        "web.crawl" => web_crawl(args),
        "system.check" => system_check(args),
        other => Err(format!("unknown tool: {other}")),
    };

    match result {
        Ok(text) => truncate(text),
        Err(why) => format!("error: {why}"),
    }
}

fn http_client() -> Result<reqwest::blocking::Client, String> {
    reqwest::blocking::Client::builder()
        .timeout(std::time::Duration::from_secs(15))
        .user_agent("CossI/0.1 (local coding assistant)")
        .build()
        .map_err(|why| format!("could not build http client: {why}"))
}

fn plain_text(html: &str) -> String {
    let mut s = html.to_string();
    for tag in ["script", "style", "noscript"] {
        loop {
            let lower = s.to_lowercase();
            let Some(start) = lower.find(&format!("<{tag}")) else {
                break;
            };
            let Some(open) = lower[start..].find('>') else {
                break;
            };
            let body = start + open + 1;
            let Some(close) = lower[body..].find(&format!("</{tag}")) else {
                break;
            };
            let end = (body + close + tag.len() + 3).min(s.len());
            s.replace_range(start..end, "");
        }
    }
    let mut out = String::new();
    let mut in_tag = false;
    for c in s.chars() {
        match c {
            '<' => in_tag = true,
            '>' => {
                in_tag = false;
                out.push('\n');
            }
            _ if !in_tag => out.push(c),
            _ => {}
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn safe_url(raw: &str) -> Result<reqwest::Url, String> {
    let url = reqwest::Url::parse(raw).map_err(|why| format!("invalid url: {why}"))?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err("only http/https urls are allowed".into());
    }
    Ok(url)
}

/// DuckDuckGo "normal search" (Instant Answer API — real values, no scraping).
fn web_search(args: &Value) -> Result<String, String> {
    let q = args
        .get("query")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    if q.is_empty() {
        return Err("query is required".into());
    }
    let limit = args
        .get("limit")
        .and_then(Value::as_u64)
        .unwrap_or(5)
        .clamp(1, 10) as usize;
    let url = reqwest::Url::parse_with_params(
        "https://api.duckduckgo.com/",
        &[
            ("q", q),
            ("format", "json"),
            ("no_html", "1"),
            ("skip_disambig", "1"),
        ],
    )
    .map_err(|why| format!("bad search url: {why}"))?;
    let v: serde_json::Value = http_client()?
        .get(url)
        .send()
        .map_err(|why| format!("search request failed: {why}"))?
        .json()
        .map_err(|why| format!("search response invalid: {why}"))?;
    let mut out = format!("web.search (DuckDuckGo): {q}\n");
    let heading = v.get("Heading").and_then(Value::as_str).unwrap_or("");
    let abstract_text = v.get("AbstractText").and_then(Value::as_str).unwrap_or("");
    let abstract_url = v.get("AbstractURL").and_then(Value::as_str).unwrap_or("");
    if !abstract_text.is_empty() {
        out.push_str(&format!("- {heading}: {abstract_text} {abstract_url}\n"));
    }
    let mut n = 0usize;
    if let Some(topics) = v.get("RelatedTopics").and_then(Value::as_array) {
        for t in topics {
            if n >= limit {
                break;
            }
            let text = t.get("Text").and_then(Value::as_str).unwrap_or("");
            let first_url = t.get("FirstURL").and_then(Value::as_str).unwrap_or("");
            if text.is_empty() && first_url.is_empty() {
                continue;
            }
            if let Some(sub) = t.get("Topics").and_then(Value::as_array) {
                for st in sub {
                    if n >= limit {
                        break;
                    }
                    let st_text = st.get("Text").and_then(Value::as_str).unwrap_or("");
                    let st_url = st.get("FirstURL").and_then(Value::as_str).unwrap_or("");
                    if !st_text.is_empty() || !st_url.is_empty() {
                        out.push_str(&format!("- {st_text} {st_url}\n"));
                        n += 1;
                    }
                }
                continue;
            }
            out.push_str(&format!("- {text} {first_url}\n"));
            n += 1;
        }
    }
    if n == 0 && abstract_text.is_empty() {
        out.push_str("no instant-answer results; use web.fetch on a docs URL or web.crawl to study a site.\n");
    }
    Ok(out)
}

fn web_fetch(args: &Value) -> Result<String, String> {
    let raw = args.get("url").and_then(Value::as_str).unwrap_or("");
    if raw.is_empty() {
        return Err("url is required".into());
    }
    let url = safe_url(raw)?;
    let resp = http_client()?
        .get(url.clone())
        .send()
        .map_err(|why| format!("fetch {url} failed: {why}"))?;
    let status = resp.status();
    let body = resp
        .text()
        .map_err(|why| format!("read {url} failed: {why}"))?;
    let text = plain_text(&body);
    let mut cut = 8000.min(text.len());
    while !text.is_char_boundary(cut) && cut > 0 {
        cut -= 1;
    }
    Ok(format!("{} — HTTP {}\n{}\n", url, status, &text[..cut]))
}

/// Shallow same-host crawl -> knowledge docs (gpt-crawler skill for heavy crawls).
fn web_crawl(args: &Value) -> Result<String, String> {
    let raw = args.get("url").and_then(Value::as_str).unwrap_or("");
    if raw.is_empty() {
        return Err("url is required".into());
    }
    let start = safe_url(raw)?;
    let host = start.host_str().unwrap_or("").to_string();
    if host.is_empty() {
        return Err("url has no host".into());
    }
    let max = args
        .get("max_pages")
        .and_then(Value::as_u64)
        .unwrap_or(5)
        .clamp(1, 20) as usize;
    let dir = dirs::data_dir()
        .map(|d| d.join("cossi").join("knowledge").join("crawls"))
        .unwrap_or_else(|| std::path::PathBuf::from(".cossi-knowledge/crawls"));
    std::fs::create_dir_all(&dir).map_err(|why| format!("knowledge dir: {why}"))?;
    let client = http_client()?;
    let mut seen = std::collections::HashSet::new();
    let mut queue = vec![start.clone()];
    let mut saved = Vec::new();
    while let Some(url) = queue.pop() {
        if seen.len() >= max {
            break;
        }
        let key = url.to_string();
        if !seen.insert(key.clone()) {
            continue;
        }
        let body = match client.get(url.clone()).send().and_then(|r| r.text()) {
            Ok(b) => b,
            Err(why) => {
                saved.push(format!("- {url} FAILED: {why}"));
                continue;
            }
        };
        let mut slug: String = url
            .path()
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
            .collect();
        if slug.is_empty() {
            slug = "index".into();
        }
        let file = dir.join(format!(
            "{}-{}.md",
            host.replace('.', "_"),
            &slug[..slug.len().min(40)]
        ));
        let text = plain_text(&body);
        let _ = std::fs::write(&file, format!("# {}\n\n{}\n", url, text));
        saved.push(format!(
            "- {url} -> {} ({} chars)",
            file.display(),
            text.len()
        ));
        // collect same-host links
        for part in body.split("href=\"").skip(1) {
            let Some(end) = part.find('"') else { continue };
            let href = &part[..end];
            if let Ok(next) = url.join(href)
                && next.host_str() == Some(host.as_str())
                && !seen.contains(&next.to_string())
            {
                queue.push(next);
            }
        }
    }
    Ok(format!(
        "web.crawl studied {} page(s) on {host} (gpt-crawler skill available for deep crawls):\n{}",
        seen.len(),
        saved.join("\n")
    ))
}

/// Deep crawl via gpt-crawler (`~/Applications/gpt-crawler-main`).
/// Runs its CLI (`start:cli`) which accepts --url/--match/--selector/
/// --maxPagesToCrawl/--outputFileName WITHOUT editing config.ts.
/// Output lands in the CossI knowledge dir so Message::BuildKnowledge embeds it.
pub fn deep_crawl(args: &Value) -> String {
    let raw = args.get("url").and_then(Value::as_str).unwrap_or("").trim();
    if raw.is_empty() {
        return "error: url is required".into();
    }
    let start = match safe_url(raw) {
        Ok(u) => u,
        Err(why) => return format!("error: {why}"),
    };
    let host = start.host_str().unwrap_or("site").replace('.', "_");
    let max = args
        .get("max_pages")
        .and_then(Value::as_u64)
        .unwrap_or(20)
        .clamp(1, 100);
    let selector = args
        .get("selector")
        .and_then(Value::as_str)
        .unwrap_or("body")
        .to_string();
    let match_pat = args
        .get("match")
        .and_then(Value::as_str)
        .map(str::to_string)
        .unwrap_or_else(|| {
            let mut u = start.clone();
            u.set_path("/");
            u.set_query(None);
            u.set_fragment(None);
            format!("{}**", u)
        });

    let home = match std::env::var("HOME") {
        Ok(h) => h,
        Err(why) => return format!("error: no HOME ({why})"),
    };
    let crawler = std::path::PathBuf::from(&home)
        .join("Applications")
        .join("gpt-crawler-main");
    if !crawler.is_dir() {
        return format!(
            "error: gpt-crawler not found at {} (deep crawl unavailable; use web.crawl with deep:false for the built-in shallow crawl)",
            crawler.display()
        );
    }
    let out_dir = dirs::data_dir()
        .map(|d| d.join("cossi").join("knowledge").join("crawls"))
        .unwrap_or_else(|| std::path::PathBuf::from(".cossi-knowledge/crawls"));
    if let Err(why) = std::fs::create_dir_all(&out_dir) {
        return format!("error: could not create {}: {why}", out_dir.display());
    }
    let slug: String = start
        .path()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    let base = format!(
        "{}-{}-gpt",
        host,
        slug.trim_matches('_').chars().take(30).collect::<String>()
    );
    let output = out_dir.join(format!("{base}.json"));
    let output_str = output.display().to_string();

    let mut cmd = std::process::Command::new("npm");
    cmd.current_dir(&crawler)
        .args([
            "run",
            "start:cli",
            "--",
            "--url",
            raw,
            "--match",
            &match_pat,
            "--selector",
            &selector,
            "--maxPagesToCrawl",
            &max.to_string(),
            "--outputFileName",
            &output_str,
        ])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(why) => return format!("error: could not run gpt-crawler npm start:cli: {why}"),
    };
    // Bounded wait so a stuck crawl cannot hang the app forever.
    let started = std::time::Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) => {}
            Err(why) => return format!("error: gpt-crawler wait failed: {why}"),
        }
        if started.elapsed() > std::time::Duration::from_secs(300) {
            let _ = child.kill();
            return format!("error: gpt-crawler timed out after 300s for {raw}");
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    };
    let waited = match child.wait_with_output() {
        Ok(o) => o,
        Err(why) => return format!("error: gpt-crawler output unreadable: {why}"),
    };
    let stdout = String::from_utf8_lossy(&waited.stdout);
    let stderr = String::from_utf8_lossy(&waited.stderr);
    if !status.success() {
        return format!(
            "error: gpt-crawler exited {status}\nstdout: {}\nstderr: {}",
            stdout.chars().take(1500).collect::<String>(),
            stderr.chars().take(1500).collect::<String>()
        );
    }
    // gpt-crawler appends -1.json (and more if it batches).
    let mut saved = Vec::new();
    if let Ok(entries) = std::fs::read_dir(&out_dir) {
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if name.starts_with(&base) {
                let size = e.metadata().map(|m| m.len()).unwrap_or(0);
                saved.push(format!("- {} ({} bytes)", e.path().display(), size));
            }
        }
    }
    saved.sort();
    if saved.is_empty() {
        return format!(
            "web.crawl (gpt-crawler) finished for {raw} but wrote no output.\nstdout: {}",
            stdout.chars().take(1000).collect::<String>()
        );
    }
    format!(
        "web.crawl (deep gpt-crawler) studied {raw} (match {match_pat}, max {max} pages):\n{}\nRun Build knowledge to embed these docs.",
        saved.join("\n")
    )
}

/// Hard-coded system check: ports + loaded models. Call before loading/starting models.
fn system_check(_args: &Value) -> Result<String, String> {
    use std::net::{SocketAddr, TcpStream};
    let ports: &[(&str, u16)] = &[
        ("ollama-nas (10.0.0.10)", 11434),
        ("ollama-pop-gpu", 11436),
        ("ollama-pop-cpu", 11437),
        ("comfyui-nas", 17864),
        ("daz6 script server", 18811),
        ("daz4 script server", 18812),
        ("nas model registry", 5001),
        ("nas docker registry", 5000),
        ("apps2 backend", 8100),
        ("apps2 frontend", 5090),
        ("apps2 postgres", 5433),
    ];
    let mut out = String::from("system.check — ports (don't overwrite; scan before starting):\n");
    for (label, port) in ports {
        let addrs: Vec<SocketAddr> =
            if *port == 11434 || *port == 17864 || *port == 5001 || *port == 5000 {
                vec![SocketAddr::from(([10, 0, 0, 10], *port))]
            } else {
                vec![SocketAddr::from(([127, 0, 0, 1], *port))]
            };
        let open = addrs
            .iter()
            .any(|a| TcpStream::connect_timeout(a, std::time::Duration::from_millis(200)).is_ok());
        out.push_str(&format!(
            "- {label}: {port} {}\n",
            if open {
                "OPEN (already in use — do NOT rebind)"
            } else {
                "closed"
            }
        ));
    }
    out.push_str("\nsystem.check — loaded Ollama models (don't stack a 36B; unload first):\n");
    let client = http_client()?;
    let lanes: &[(&str, &str)] = &[
        ("pop-gpu", "http://127.0.0.1:11436"),
        ("pop-cpu", "http://127.0.0.1:11437"),
        ("nas", "http://10.0.0.10:11434"),
    ];
    for (label, endpoint) in lanes {
        let url = format!("{}/api/ps", endpoint);
        match client.get(&url).send() {
            Ok(resp) => match resp.json::<serde_json::Value>() {
                Ok(v) => {
                    let models = v
                        .get("models")
                        .and_then(Value::as_array)
                        .cloned()
                        .unwrap_or_default();
                    if models.is_empty() {
                        out.push_str(&format!("- {label}: no models loaded\n"));
                    }
                    for m in models {
                        let name = m.get("name").and_then(Value::as_str).unwrap_or("?");
                        let vram =
                            m.get("size_vram").and_then(Value::as_u64).unwrap_or(0) / 1_073_741_824;
                        out.push_str(&format!("- {label}: {name} ({vram} GB VRAM)\n"));
                        if vram >= 20 {
                            out.push_str(
                                "  !! large model resident: unload before loading another\n",
                            );
                        }
                    }
                }
                Err(why) => out.push_str(&format!("- {label}: /api/ps unreadable ({why})\n")),
            },
            Err(why) => out.push_str(&format!("- {label}: offline ({why})\n")),
        }
    }
    Ok(out)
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
        .map_err(|why| format!("no such path: {relative} ({why})"))?;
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
        .map_err(|why| format!("could not read {}: {why}", resolved.display()))?;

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
    search_inner(root, args, true)
}

/// Search without returning file contents. Used while the read gate is on.
pub fn search_locations(root: &Path, args: &Value) -> Result<String, String> {
    search_inner(root, args, false)
}

fn search_inner(root: &Path, args: &Value, with_text: bool) -> Result<String, String> {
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
                if with_text {
                    let trimmed: String = line.trim().chars().take(200).collect();
                    out.push_str(&format!("{relative}:{}: {trimmed}\n", index + 1));
                } else {
                    out.push_str(&format!("{relative}:{}\n", index + 1));
                }
            }
        }
    }

    if out.is_empty() {
        out.push_str("no matches\n");
    }
    Ok(out)
}

fn git_status(root: &Path) -> Result<String, String> {
    let text = git_read(root, &["status", "--short", "--branch"])?;
    if text.trim().is_empty() {
        return Ok("clean\n".into());
    }
    Ok(text)
}

/// File-level diff only; used while file contents require approval.
pub fn git_diff_stat(root: &Path, args: &Value) -> Result<String, String> {
    let staged = args.get("staged").and_then(Value::as_bool).unwrap_or(false);
    let path = args
        .get("path")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty());

    let mut command = vec!["diff".to_string(), "--stat".to_string()];
    if staged {
        command.push("--staged".into());
    }
    if let Some(path) = path {
        command.push("--".into());
        command.push(validate_rel_path(path)?);
    }
    let refs: Vec<&str> = command.iter().map(String::as_str).collect();
    let text = git_read(root, &refs)?;
    if text.trim().is_empty() {
        return Ok("no changes\n".into());
    }
    Ok(text)
}

fn git_diff(root: &Path, args: &Value) -> Result<String, String> {
    let staged = args.get("staged").and_then(Value::as_bool).unwrap_or(false);
    let path = args
        .get("path")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty());

    let mut command = vec!["diff".to_string()];
    if staged {
        command.push("--staged".into());
    }
    if let Some(path) = path {
        command.push("--".into());
        command.push(validate_rel_path(path)?);
    }
    let refs: Vec<&str> = command.iter().map(String::as_str).collect();
    let text = git_read(root, &refs)?;
    if text.trim().is_empty() {
        return Ok("no changes\n".into());
    }
    Ok(text)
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    fn temp_dir(tag: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!("cossi-{tag}-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&path).unwrap();
        path
    }

    fn git(dir: &Path, args: &[&str]) {
        let status = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .status()
            .unwrap();
        assert!(status.success(), "git {args:?} failed");
    }

    #[test]
    fn splits_quoted_command_lines() {
        let argv = split_command("git commit -m 'hello world' --amend").unwrap();
        assert_eq!(argv, vec!["git", "commit", "-m", "hello world", "--amend"]);

        let argv = split_command(r#"sh -c "echo hi""#).unwrap();
        assert_eq!(argv, vec!["sh", "-c", "echo hi"]);
    }

    #[test]
    fn rejects_shell_operators_and_substitution() {
        assert!(split_command("ls; rm -rf /").is_err());
        assert!(split_command("ls | wc -l").is_err());
        assert!(split_command("echo $(whoami)").is_err());
        assert!(split_command("echo 'unterminated").is_err());
    }

    #[test]
    fn rejects_paths_that_escape_the_project() {
        assert!(validate_rel_path("../secret").is_err());
        assert!(validate_rel_path("/etc/passwd").is_err());
        assert!(validate_rel_path(".git/config").is_err());
        assert!(validate_rel_path("-rf").is_err());
        assert_eq!(validate_rel_path("src/app.rs").unwrap(), "src/app.rs");
    }

    #[test]
    fn exec_preview_is_exact() {
        let root = temp_dir("exec");
        let args = serde_json::json!({
            "argv": ["cargo", "test", "--all"],
            "timeout_secs": 9999,
            "reason": "run tests"
        });
        let plan = prepare_action(&root, "shell.exec", &args).unwrap();
        assert_eq!(plan.timeout_secs, 600);
        assert_eq!(plan.steps.len(), 1);
        assert_eq!(plan.steps[0].program, "cargo");
        assert_eq!(plan.steps[0].args, vec!["test", "--all"]);
        assert!(plan.detail.contains("$ cargo test --all"));
        assert!(plan.detail.contains("timeout: 600s"));

        let bad = serde_json::json!({"command": "ls; whoami"});
        assert!(prepare_action(&root, "shell.exec", &bad).is_err());
    }

    #[test]
    fn commit_and_push_preview_resolves_branch() {
        let root = temp_dir("preview");
        git(&root, &["init", "-b", "master"]);
        git(&root, &["config", "user.name", "Test"]);
        git(&root, &["config", "user.email", "test@example.com"]);
        std::fs::write(root.join("a.txt"), "hello\n").unwrap();
        git(&root, &["add", "a.txt"]);
        git(&root, &["commit", "-m", "seed"]);

        let plan = prepare_action(
            &root,
            "git.commit",
            &serde_json::json!({"message": "second", "paths": ["a.txt"]}),
        )
        .unwrap();
        assert_eq!(plan.steps.len(), 2);
        assert_eq!(plan.steps[0].args[0], "add");
        assert_eq!(plan.steps[1].args, vec!["commit", "-m", "second"]);

        let plan =
            prepare_action(&root, "git.push", &serde_json::json!({"remote": "origin"})).unwrap();
        assert_eq!(plan.steps[0].args, vec!["push", "origin", "master"]);
        assert!(plan.detail.contains("credential prompts are disabled"));

        assert!(prepare_action(&root, "git.push", &serde_json::json!({})).is_err());
        assert!(
            prepare_action(
                &root,
                "git.push",
                &serde_json::json!({"remote": "ext::sh -c id"})
            )
            .is_err()
        );
    }

    #[tokio::test]
    async fn runs_approved_command_and_captures_output() {
        let root = temp_dir("run");
        let plan = prepare_action(
            &root,
            "shell.exec",
            &serde_json::json!({"argv": ["sh", "-c", "echo out; echo err >&2; exit 3"]}),
        )
        .unwrap();
        let result = run_action(plan).await;
        assert!(result.contains("$ sh -c 'echo out; echo err >&2; exit 3'"));
        assert!(result.contains("out"));
        assert!(result.contains("err"));
        assert!(result.contains("exit status: 3"));
    }

    #[tokio::test]
    async fn add_commit_push_against_a_bare_remote() {
        let base = temp_dir("push");
        let work = base.join("work");
        let remote = base.join("remote.git");
        std::fs::create_dir_all(&work).unwrap();

        let status = Command::new("git")
            .args(["init", "--bare", "-b", "master"])
            .arg(&remote)
            .status()
            .unwrap();
        assert!(status.success());

        git(&work, &["init", "-b", "master"]);
        git(&work, &["config", "user.name", "Test"]);
        git(&work, &["config", "user.email", "test@example.com"]);
        std::fs::write(work.join("a.txt"), "hello\n").unwrap();

        let add =
            prepare_action(&work, "git.add", &serde_json::json!({"paths": ["a.txt"]})).unwrap();
        let out = run_action(add).await;
        assert!(out.starts_with("$ git add -- a.txt"), "{out}");

        let commit = prepare_action(
            &work,
            "git.commit",
            &serde_json::json!({"message": "first"}),
        )
        .unwrap();
        let out = run_action(commit).await;
        assert!(out.contains("first"), "{out}");

        let push = prepare_action(
            &work,
            "git.push",
            &serde_json::json!({
                "remote": remote.to_string_lossy(),
                "branch": "master",
                "set_upstream": true
            }),
        )
        .unwrap();
        let out = run_action(push).await;
        assert!(!out.contains("exit status"), "{out}");

        let check = Command::new("git")
            .arg("-C")
            .arg(&remote)
            .args(["rev-parse", "--verify", "master"])
            .status()
            .unwrap();
        assert!(check.success(), "remote has no master branch");
    }
}

#[cfg(test)]
mod web_tests {
    use super::*;

    #[test]
    fn plain_text_strips_scripts_and_tags() {
        let html = "<html><script>bad()</script><body><h1>Hello</h1><p>World &amp; friends</p></body></html>";
        let text = plain_text(html);
        assert!(text.contains("Hello"));
        assert!(text.contains("World"));
        assert!(!text.contains("bad()"));
    }

    #[test]
    fn safe_url_rejects_non_http() {
        assert!(safe_url("file:///etc/passwd").is_err());
        assert!(safe_url("ftp://example.com").is_err());
        assert!(safe_url("https://example.com/x").is_ok());
    }
}

#[cfg(test)]
mod read_tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!("cossi-read-{tag}-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&path).unwrap();
        path
    }

    #[test]
    fn prepare_read_does_not_leak_content_until_asked() {
        let root = temp_dir("plan");
        std::fs::write(root.join("a.txt"), "one\ntwo\nthree\n").unwrap();
        let plan = prepare_read(
            &root,
            &serde_json::json!({"path": "a.txt", "reason": "test"}),
        )
        .unwrap();
        assert_eq!(plan.relative, "a.txt");
        assert_eq!(plan.reason, "test");
        let content = read_plan(&plan).unwrap();
        assert!(content.contains("two"));
        assert!(content.contains("a.txt (3 lines)"));
    }

    #[test]
    fn location_search_hides_the_matching_text() {
        let root = temp_dir("search");
        std::fs::write(root.join("a.txt"), "secret needle here\n").unwrap();
        let out = search_locations(&root, &serde_json::json!({"query": "needle"})).unwrap();
        assert!(out.contains("a.txt:1"));
        assert!(!out.contains("secret"));
    }

    #[test]
    fn read_is_contained_to_the_project() {
        let root = temp_dir("contain");
        assert!(prepare_read(&root, &serde_json::json!({"path": "../etc/passwd"})).is_err());
    }
}
