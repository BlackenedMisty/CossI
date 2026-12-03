// SPDX-License-Identifier: MPL-2.0

//! A small registry of *working* capabilities.
//!
//! CossI has no external skill loader; instead it ships a short, honest list of
//! capabilities that are guaranteed to work because they are backed by real
//! tools or by the agent loop itself. Per-assistant extra skills are appended
//! from `assistant.skills` (comma separated) and are injected into the system
//! prompt so the model knows what it can rely on.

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
    for extra in extra_csv.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        if !names.iter().any(|n| n.starts_with(&format!("{extra} —")) || n == extra) {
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
        out.push_str(&format!(
            "Tools (working): {}\n",
            tool_names.join(", ")
        ));
        if !allow_writes {
            out.push_str("Write/command tools are disabled for this assistant.\n");
        }
    }
    out.trim_end().to_string()
}
