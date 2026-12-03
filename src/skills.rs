// SPDX-License-Identifier: MPL-2.0

//! A small registry of *working* capabilities.
//!
//! CossI has no external skill loader; instead it ships a short, honest list of
//! capabilities that are guaranteed to work because they are backed by real
//! tools or by the agent loop itself. Per-assistant extra skills are appended
//! from `assistant.skills` (comma separated) and are injected into the system
//! prompt so the model knows what it can rely on.

/// App-level capability mode.
///
/// `Plan` = read-limited tools + approvals; `Build` = full access *inside the
/// project root*. Root-containment, secret-deny, `prepare_*` validation, audit
/// and pause/stop apply in BOTH modes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum AppMode {
    #[default]
    Plan,
    Build,
}

impl AppMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Plan => "Plan",
            Self::Build => "Build",
        }
    }

    pub fn is_build(self) -> bool {
        matches!(self, Self::Build)
    }
}

/// Read-only tools available in Plan mode (no writes / no commands / no git mutations).
pub const READ_ONLY_TOOLS: &[&str] = &[
    "file.read",
    "dir.list",
    "search.text",
    "git.status",
    "git.diff",
    "rag.search",
    "knowledge.search",
    "knowledge.get",
    "web.search",
    "web.fetch",
    "system.check",
];

/// Maximum tool-call rounds per user message before the loop stops.
/// Keep in sync with the cap in `app::advance_tools`.
pub const MAX_TOOL_ROUNDS: u32 = 5;

/// A named, working capability the model can lean on.
pub struct Skill {
    pub name: &'static str,
    pub description: &'static str,
}

/// Skills that always work (given the relevant permission / setup).
pub const WORKING_SKILLS: &[Skill] = &[
    Skill {
        name: "read",
        description: "Read project files (file.read), list directories (dir.list), and search (search.text). Reads are permission-gated; once the owner approves a read it is remembered.",
    },
    Skill {
        name: "edit",
        description: "Propose file edits (file.patch, file.write) as a diff; the owner must approve before anything changes.",
    },
    Skill {
        name: "run",
        description: "Run a project command (shell.exec); the owner must approve. Output and exit status are returned.",
    },
    Skill {
        name: "git",
        description: "Inspect (git.status, git.diff) and, with approval, mutate (git.add, git.commit, git.push).",
    },
    Skill {
        name: "research",
        description: "Search the local project index (rag.search); returns locations, or snippets when content search is allowed.",
    },
    Skill {
        name: "knowledge",
        description: "Search/fetch the agent knowledge base (knowledge.search, knowledge.get): system knowledge, skills, NAS/POP, plans.md. Check this BEFORE asking the owner.",
    },
    Skill {
        name: "web",
        description: "Normal web search (web.search via DuckDuckGo), fetch a page (web.fetch), study sites (web.crawl / gpt-crawler skill). Search the internet for why something is failing before asking.",
    },
    Skill {
        name: "system",
        description: "Hard-coded system.check: scan ports + loaded Ollama models before starting/loading anything, so NAS/POP is not overloaded and ports are not overwritten.",
    },
];

/// Working loops.
pub const WORKING_LOOPS: &[Skill] = &[
    Skill {
        name: "agent-loop",
        description: "Call a tool, read its real result, then continue; up to N tool rounds per message.",
    },
    Skill {
        name: "approval-loop",
        description: "Pause on a write/command/read for owner approval; resume on approve, stop on deny.",
    },
    Skill {
        name: "job-loop",
        description: "Start a job, do the real work, verify the result, then mark done; never mark done without evidence.",
    },
];

/// Render the skills section, merging shipped working skills with per-assistant extras.
pub fn skills_section(extra_csv: &str) -> String {
    let mut names: Vec<String> = Vec::new();
    for skill in WORKING_SKILLS {
        names.push(format!("{} — {}", skill.name, skill.description));
    }
    for extra in extra_csv
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if !names
            .iter()
            .any(|n| n.starts_with(&format!("{extra} —")) || n == extra)
        {
            names.push(format!("{extra} — user-added skill"));
        }
    }
    if names.is_empty() {
        "Skills (working): none.".to_string()
    } else {
        format!("Skills (working):\n- {}", names.join("\n- "))
    }
}

/// Render the loops section.
pub fn loops_section(tool_names: &[String], tools_enabled: bool, allow_writes: bool) -> String {
    let mut out = String::new();
    out.push_str("Loops (working):\n");
    for skill in WORKING_LOOPS {
        out.push_str(&format!("- {} — {}\n", skill.name, skill.description));
    }
    out.push_str(&format!(
        "agent-loop allows up to {} tool rounds per message.\n",
        MAX_TOOL_ROUNDS
    ));
    if !tools_enabled {
        out.push_str("Tools are currently disabled for this assistant.\n");
    } else if tool_names.is_empty() {
        out.push_str("No tools are enabled.\n");
    } else {
        out.push_str(&format!("Tools (working): {}\n", tool_names.join(", ")));
        if !allow_writes {
            out.push_str("Write/command tools are disabled for this assistant.\n");
        }
    }
    out.trim_end().to_string()
}

/// Render the current app mode + project root for the model.
pub fn mode_section(mode: AppMode, project: &str) -> String {
    match mode {
        AppMode::Plan => format!(
            "Mode: PLAN. Read-limited tools only ({}); no edits, no commands, no git mutations. Reads are permission-gated (asked once, then remembered); secret-like files stay denied. Output a plan; do not claim you changed anything. Project root: {project}; all paths stay inside it.",
            READ_ONLY_TOOLS.join(", ")
        ),
        AppMode::Build => format!(
            "Mode: BUILD. Full access INSIDE the project root {project}; nothing escapes it. Still: secret-like files stay denied; validated writes/commands; every action audited; pause/stop intact; explicit deny wins."
        ),
    }
}
