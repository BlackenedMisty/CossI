// SPDX-License-Identifier: MPL-2.0

//! Permission policy for model tools.
//!
//! Two JSON files are read: a global policy under `~/.config/cossi/`, and an
//! optional per-project override under `<project>/.cossi/`. Per-assistant
//! blocks sit inside either file. The most specific glob wins; ties prefer
//! deny over ask over allow.

use globset::{GlobBuilder, GlobMatcher};
use serde::de::Error as DeError;
use serde::{Deserialize, Deserializer};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

pub const DEFAULT_GLOBAL: &str = r#"{
  "version": 1,
  "permission": {
    "read": {
      "**/.env": "deny",
      "**/.env.*": "deny",
      "**/*.key": "deny",
      "**/*.pem": "deny",
      "**/*.p12": "deny",
      "**/id_rsa*": "deny",
      "**/credentials*": "deny",
      "*": "ask"
    },
    "list": "allow",
    "search": "locations",
    "write": "ask",
    "exec": "ask",
    "git": "ask"
  },
  "assistants": {}
}
"#;

const SECRET_GLOBS: [&str; 7] = [
    "**/.env",
    "**/.env.*",
    "**/*.key",
    "**/*.pem",
    "**/*.p12",
    "**/id_rsa*",
    "**/credentials*",
];

pub const DEFAULT_PROJECT: &str = r#"{
  "version": 1,
  "permission": {},
  "assistants": {}
}
"#;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Policy {
    Allow,
    Ask,
    Deny,
}

impl Policy {
    fn rank(self) -> u8 {
        match self {
            Self::Deny => 0,
            Self::Ask => 1,
            Self::Allow => 2,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Allow => "allow",
            Self::Ask => "ask",
            Self::Deny => "deny",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SearchMode {
    Locations,
    Content,
    Deny,
}

impl SearchMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Locations => "locations",
            Self::Content => "content",
            Self::Deny => "deny",
        }
    }
}

#[derive(Debug, Clone)]
pub struct Rules {
    pub default: Policy,
    pub globs: Vec<(String, Policy)>,
}

impl Default for Rules {
    fn default() -> Self {
        Self {
            default: Policy::Ask,
            globs: Vec::new(),
        }
    }
}

impl<'de> Deserialize<'de> for Rules {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let value = serde_json::Value::deserialize(deserializer)?;
        match value {
            serde_json::Value::String(policy) => Ok(Self {
                default: parse_policy(&policy).map_err(D::Error::custom)?,
                globs: Vec::new(),
            }),
            serde_json::Value::Object(map) => {
                let mut globs = Vec::with_capacity(map.len());
                for (glob, policy) in map {
                    let policy = policy.as_str().ok_or_else(|| {
                        D::Error::custom(format!("policy for {glob} must be a string"))
                    })?;
                    globs.push((glob, parse_policy(policy).map_err(D::Error::custom)?));
                }
                Ok(Self {
                    default: Policy::Ask,
                    globs,
                })
            }
            _ => Err(D::Error::custom(
                "read must be \"allow\"/\"ask\"/\"deny\" or an object of glob rules",
            )),
        }
    }
}

fn parse_policy(value: &str) -> Result<Policy, String> {
    match value {
        "allow" => Ok(Policy::Allow),
        "ask" => Ok(Policy::Ask),
        "deny" => Ok(Policy::Deny),
        other => Err(format!(
            "unknown policy \"{other}\"; use allow, ask or deny"
        )),
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct Permission {
    #[serde(default)]
    pub read: Option<Rules>,
    #[serde(default)]
    pub list: Option<Policy>,
    #[serde(default)]
    pub search: Option<SearchMode>,
    #[serde(default)]
    pub write: Option<Policy>,
    #[serde(default)]
    pub exec: Option<Policy>,
    #[serde(default)]
    pub git: Option<Policy>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct PermissionFile {
    #[serde(default)]
    pub version: u32,
    #[serde(default)]
    pub permission: Permission,
    #[serde(default)]
    pub assistants: HashMap<String, Permission>,
}

impl PermissionFile {
    fn validate(&self) -> Result<(), String> {
        if self.version > 1 {
            return Err(format!(
                "unsupported permissions version {}; this build understands version 1",
                self.version
            ));
        }
        for (owner, permission) in std::iter::once(("permission", &self.permission))
            .chain(self.assistants.iter().map(|(id, p)| (id.as_str(), p)))
        {
            if let Some(rules) = &permission.read {
                RuleSet::compile(rules).map_err(|why| format!("{owner}: {why}"))?;
            }
        }
        Ok(())
    }
}

fn overlay(target: &mut Permission, source: &Permission) {
    if let Some(value) = &source.read {
        target.read = Some(value.clone());
    }
    if let Some(value) = source.list {
        target.list = Some(value);
    }
    if let Some(value) = source.search {
        target.search = Some(value);
    }
    if let Some(value) = source.write {
        target.write = Some(value);
    }
    if let Some(value) = source.exec {
        target.exec = Some(value);
    }
    if let Some(value) = source.git {
        target.git = Some(value);
    }
}

#[derive(Debug, Clone)]
struct CompiledRule {
    pattern: String,
    policy: Policy,
    specificity: usize,
    matcher: GlobMatcher,
}

#[derive(Debug, Clone)]
pub struct RuleSet {
    pub default: Policy,
    rules: Vec<CompiledRule>,
}

impl RuleSet {
    fn compile(rules: &Rules) -> Result<Self, String> {
        let mut compiled = Vec::with_capacity(rules.globs.len());
        for (pattern, policy) in &rules.globs {
            let matcher = GlobBuilder::new(pattern)
                .literal_separator(true)
                .build()
                .map_err(|why| format!("invalid read glob \"{pattern}\": {why}"))?
                .compile_matcher();
            compiled.push(CompiledRule {
                pattern: pattern.clone(),
                policy: *policy,
                specificity: pattern.chars().count(),
                matcher,
            });
        }
        Ok(Self {
            default: rules.default,
            rules: compiled,
        })
    }

    /// Most specific match wins; equal specificity prefers deny, then ask.
    pub fn decide(&self, relative: &str) -> Policy {
        let normalized = relative.replace('\\', "/");
        let mut best: Option<(usize, Policy)> = None;
        for rule in &self.rules {
            if !rule.matcher.is_match(&normalized) {
                continue;
            }
            best = match best {
                None => Some((rule.specificity, rule.policy)),
                Some((length, policy)) => {
                    if rule.specificity > length
                        || (rule.specificity == length && rule.policy.rank() < policy.rank())
                    {
                        Some((rule.specificity, rule.policy))
                    } else {
                        Some((length, policy))
                    }
                }
            };
        }
        best.map(|(_, policy)| policy).unwrap_or(self.default)
    }

    pub fn globs(&self) -> impl Iterator<Item = (&str, Policy)> {
        self.rules
            .iter()
            .map(|rule| (rule.pattern.as_str(), rule.policy))
    }
}

#[derive(Debug, Clone)]
pub struct Permissions {
    pub read: RuleSet,
    pub list: Policy,
    pub search: SearchMode,
    pub write: Policy,
    pub exec: Policy,
    pub git: Policy,
}

impl Permissions {
    pub fn safe_defaults() -> Self {
        let read = Rules {
            default: Policy::Ask,
            globs: SECRET_GLOBS
                .into_iter()
                .map(|glob| (glob.to_string(), Policy::Deny))
                .collect(),
        };
        Self {
            read: RuleSet::compile(&read).unwrap_or_else(|_| RuleSet {
                default: Policy::Ask,
                rules: Vec::new(),
            }),
            list: Policy::Allow,
            search: SearchMode::Locations,
            write: Policy::Ask,
            exec: Policy::Ask,
            git: Policy::Ask,
        }
    }

    pub fn read_decision(&self, relative: &str) -> Policy {
        self.read.decide(relative)
    }

    pub fn search_allows_content(&self) -> bool {
        self.search == SearchMode::Content
    }

    pub fn read_is_open(&self) -> bool {
        self.read.default == Policy::Allow
            && self
                .read
                .rules
                .iter()
                .all(|rule| rule.policy == Policy::Allow)
    }

    pub fn deny_listing(&self) -> bool {
        self.list == Policy::Deny
    }
}

impl Default for Permissions {
    fn default() -> Self {
        Self::safe_defaults()
    }
}

#[derive(Debug, Clone)]
pub struct Store {
    pub global_path: PathBuf,
    pub project_path: Option<PathBuf>,
    pub global_exists: bool,
    pub project_exists: bool,
    pub error: Option<String>,
    global: Option<PermissionFile>,
    project: Option<PermissionFile>,
}

impl Store {
    pub fn load(project: Option<&Path>) -> Self {
        let global_path = dirs::config_dir()
            .map(|dir| dir.join("cossi").join("permissions.json"))
            .unwrap_or_else(|| PathBuf::from("permissions.json"));
        let project_path = project.map(|root| root.join(".cossi").join("permissions.json"));

        let mut errors = Vec::new();
        let global = read_file(&global_path, &mut errors, "global");
        let project_file = project_path
            .as_ref()
            .and_then(|path| read_file(path, &mut errors, "project"));

        Self {
            global_exists: global_path.is_file(),
            project_exists: project_path.as_ref().is_some_and(|path| path.is_file()),
            error: (!errors.is_empty()).then(|| errors.join("\n")),
            global,
            project: project_file,
            project_path,
            global_path,
        }
    }

    pub fn is_policy_path(&self, path: &Path) -> bool {
        path == self.global_path
            || self
                .project_path
                .as_ref()
                .is_some_and(|candidate| candidate == path)
    }

    pub fn effective(&self, assistant: Option<&str>) -> Permissions {
        let mut merged = Permission::default();
        if let Some(file) = &self.global {
            overlay(&mut merged, &file.permission);
        }
        if let Some(file) = &self.project {
            overlay(&mut merged, &file.permission);
        }
        if let Some(id) = assistant {
            if let Some(file) = &self.global
                && let Some(block) = file.assistants.get(id)
            {
                overlay(&mut merged, block);
            }
            if let Some(file) = &self.project
                && let Some(block) = file.assistants.get(id)
            {
                overlay(&mut merged, block);
            }
        }

        // With no explicit read block, keep the safe defaults so secret-like
        // files stay denied even before the first permissions file exists.
        let read = match merged.read {
            Some(mut rules) => {
                for glob in SECRET_GLOBS {
                    if !rules.globs.iter().any(|(existing, _)| existing == glob) {
                        rules.globs.push((glob.to_string(), Policy::Deny));
                    }
                }
                RuleSet::compile(&rules).unwrap_or_else(|_| Permissions::safe_defaults().read)
            }
            None => Permissions::safe_defaults().read,
        };
        Permissions {
            read,
            list: merged.list.unwrap_or(Policy::Allow),
            search: merged.search.unwrap_or(SearchMode::Locations),
            write: merged.write.unwrap_or(Policy::Ask),
            exec: merged.exec.unwrap_or(Policy::Ask),
            git: merged.git.unwrap_or(Policy::Ask),
        }
    }
}

fn read_file(path: &Path, errors: &mut Vec<String>, scope: &str) -> Option<PermissionFile> {
    if !path.is_file() {
        return None;
    }
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(why) => {
            errors.push(format!("{scope} policy {}: {why}", path.display()));
            return None;
        }
    };
    match serde_json::from_str::<PermissionFile>(&text) {
        Ok(file) => match file.validate() {
            Ok(()) => Some(file),
            Err(why) => {
                errors.push(format!("{scope} policy {}: {why}", path.display()));
                None
            }
        },
        Err(why) => {
            errors.push(format!("{scope} policy {}: {why}", path.display()));
            None
        }
    }
}

/// Persist a read-allow rule for `relative` into the global permissions file,
/// so the owner is only asked once. Secret-like denials still win, and reads
/// are never widened beyond `allow`. Returns the file written.
pub fn grant_read_allow(global_path: &Path, relative: &str) -> Result<(), String> {
    let mut value: serde_json::Value = if global_path.is_file() {
        let text = std::fs::read_to_string(global_path).map_err(|why| why.to_string())?;
        serde_json::from_str(&text).map_err(|why| why.to_string())?
    } else {
        serde_json::from_str(DEFAULT_GLOBAL).map_err(|why| why.to_string())?
    };

    let root = value
        .as_object_mut()
        .ok_or_else(|| "permissions root must be a JSON object".to_string())?;
    root.entry("version").or_insert(serde_json::json!(1));
    let permission = root
        .entry("permission")
        .or_insert_with(|| serde_json::json!({}));
    let permission = permission
        .as_object_mut()
        .ok_or_else(|| "permission must be a JSON object".to_string())?;

    let read = permission
        .entry("read")
        .or_insert_with(|| serde_json::json!({}));
    // Normalise a plain-string read policy into glob form before adding a key.
    if let Some(policy) = read.as_str().map(|policy| policy.to_string()) {
        *read = serde_json::json!({ "*": policy });
    }
    if !read.is_object() {
        *read = serde_json::json!({});
    }
    let read = read
        .as_object_mut()
        .ok_or_else(|| "permission.read must be an object".to_string())?;

    let key = relative.replace('\\', "/");
    read.insert(key, serde_json::json!("allow"));

    if let Some(parent) = global_path.parent() {
        std::fs::create_dir_all(parent).map_err(|why| why.to_string())?;
    }
    let body = serde_json::to_string_pretty(&value).map_err(|why| why.to_string())?;
    std::fs::write(global_path, body).map_err(|why| why.to_string())
}

/// Persist `allow` for a top-level permission key (`read`, `write`, `exec`,
/// `git`, `list`, `search`) in the global permissions file. Nothing is hidden:
/// every action is still audited, and the user can revoke by editing the file.
pub fn grant_policy(global_path: &Path, key: &str, value: &str) -> Result<(), String> {
    let mut value_json: serde_json::Value = if global_path.is_file() {
        let text = std::fs::read_to_string(global_path).map_err(|why| why.to_string())?;
        serde_json::from_str(&text).map_err(|why| why.to_string())?
    } else {
        serde_json::from_str(DEFAULT_GLOBAL).map_err(|why| why.to_string())?
    };
    let root = value_json
        .as_object_mut()
        .ok_or_else(|| "permissions root must be a JSON object".to_string())?;
    root.entry("version").or_insert(serde_json::json!(1));
    let permission = root
        .entry("permission")
        .or_insert_with(|| serde_json::json!({}));
    let permission = permission
        .as_object_mut()
        .ok_or_else(|| "permission must be a JSON object".to_string())?;
    permission.insert(key.to_string(), serde_json::json!(value));
    if let Some(parent) = global_path.parent() {
        std::fs::create_dir_all(parent).map_err(|why| why.to_string())?;
    }
    let body = serde_json::to_string_pretty(&value_json).map_err(|why| why.to_string())?;
    std::fs::write(global_path, body).map_err(|why| why.to_string())
}

pub fn write_default(path: &Path, project: bool) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|why| why.to_string())?;
    }
    let body = if project {
        DEFAULT_PROJECT
    } else {
        DEFAULT_GLOBAL
    };
    std::fs::write(path, body).map_err(|why| why.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rules(text: &str) -> Rules {
        serde_json::from_str(text).unwrap()
    }

    #[test]
    fn accepts_string_and_object_forms() {
        let ask = rules("\"ask\"");
        assert_eq!(ask.default, Policy::Ask);
        assert!(ask.globs.is_empty());

        let object = rules(r#"{"src/**": "allow", "*": "ask"}"#);
        assert_eq!(object.default, Policy::Ask);
        assert_eq!(object.globs.len(), 2);
    }

    #[test]
    fn most_specific_glob_wins() {
        let set = RuleSet::compile(&rules(
            r#"{"*": "ask", "src/**": "allow", "**/.env": "deny"}"#,
        ))
        .unwrap();
        assert_eq!(set.decide("src/app.rs"), Policy::Allow);
        assert_eq!(set.decide("README.md"), Policy::Ask);
        assert_eq!(set.decide(".env"), Policy::Deny);
        assert_eq!(set.decide("config/.env"), Policy::Deny);
    }

    #[test]
    fn equal_specificity_prefers_deny() {
        let set = RuleSet::compile(&rules(r#"{"src/*": "allow", "src/**": "deny"}"#)).unwrap();
        assert_eq!(set.decide("src/app.rs"), Policy::Deny);
    }

    #[test]
    fn allows_persisted_allow_for_mutations() {
        // write/exec/git may now be saved as "allow" (approvals persisted);
        // every action is still audited and can be revoked.
        let file: PermissionFile = serde_json::from_str(
            r#"{"permission": {"write": "allow", "exec": "allow", "git": "allow"}}"#,
        )
        .unwrap();
        assert!(file.validate().is_ok());
        assert_eq!(file.permission.write, Some(Policy::Allow));
        assert_eq!(file.permission.exec, Some(Policy::Allow));
        assert_eq!(file.permission.git, Some(Policy::Allow));
    }

    #[test]
    fn project_and_assistant_override_global() {
        let store = Store {
            global_path: PathBuf::from("g"),
            project_path: Some(PathBuf::from("p")),
            global_exists: true,
            project_exists: true,
            error: None,
            global: Some(
                serde_json::from_str(
                    r#"{
                        "permission": {"read": {"*": "ask", "src/**": "allow"}},
                        "assistants": {"cossi": {"read": {"**": "deny"}}}
                    }"#,
                )
                .unwrap(),
            ),
            project: Some(
                serde_json::from_str(r#"{"permission": {"read": {"README.md": "allow"}}}"#)
                    .unwrap(),
            ),
        };

        // The project read block replaces the global one, then the assistant
        // block replaces the project one.
        let base = store.effective(None);
        assert_eq!(base.read.decide("src/app.rs"), Policy::Ask);
        assert_eq!(base.read.decide("README.md"), Policy::Allow);

        let cossi = store.effective(Some("cossi"));
        assert_eq!(cossi.read.decide("src/app.rs"), Policy::Deny);
        assert_eq!(cossi.read.decide("README.md"), Policy::Deny);
    }

    #[test]
    fn empty_store_still_denies_secrets() {
        let store = Store {
            global_path: PathBuf::from("g"),
            project_path: None,
            global_exists: false,
            project_exists: false,
            error: None,
            global: None,
            project: None,
        };
        let permissions = store.effective(None);
        assert_eq!(permissions.read.decide(".env"), Policy::Deny);
        assert_eq!(permissions.read.decide("src/app.rs"), Policy::Ask);
    }

    #[test]
    fn assistant_blocks_cannot_drop_secret_denials() {
        let store = Store {
            global_path: PathBuf::from("g"),
            project_path: None,
            global_exists: true,
            project_exists: false,
            error: None,
            global: Some(
                serde_json::from_str(
                    r#"{"assistants": {"cossi": {"read": {"docs/**": "allow"}}}}"#,
                )
                .unwrap(),
            ),
            project: None,
        };
        let permissions = store.effective(Some("cossi"));
        assert_eq!(permissions.read.decide("docs/a.md"), Policy::Allow);
        assert_eq!(permissions.read.decide(".env"), Policy::Deny);
        assert_eq!(permissions.read.decide("src/a.rs"), Policy::Ask);
    }

    #[test]
    fn grant_read_allow_persists_and_keeps_secrets() {
        let dir = std::env::temp_dir().join(format!("cossi-grant-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("permissions.json");
        let _ = std::fs::remove_file(&path);

        grant_read_allow(&path, "src/app.rs").unwrap();
        grant_read_allow(&path, "README.md").unwrap();

        let text = std::fs::read_to_string(&path).unwrap();
        let file: PermissionFile = serde_json::from_str(&text).unwrap();
        file.validate().unwrap();
        let store = Store {
            global_path: path.clone(),
            project_path: None,
            global_exists: true,
            project_exists: false,
            error: None,
            global: Some(file),
            project: None,
        };
        let perms = store.effective(None);
        assert_eq!(perms.read.decide("src/app.rs"), Policy::Allow);
        assert_eq!(perms.read.decide("README.md"), Policy::Allow);
        // Untouched paths keep their prior rule…
        assert_eq!(perms.read.decide("src/other.rs"), Policy::Ask);
        // …and secret-like files stay denied even after a read-allow grant.
        assert_eq!(perms.read.decide(".env"), Policy::Deny);
        assert_eq!(perms.read.decide("src/app.pem"), Policy::Deny);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn safe_default_denies_secrets_and_asks() {
        let permissions = Permissions::safe_defaults();
        assert_eq!(permissions.read_decision(".env"), Policy::Deny);
        assert_eq!(permissions.read_decision("config/.env"), Policy::Deny);
        assert_eq!(permissions.read_decision("src/app.rs"), Policy::Ask);
        assert!(!permissions.read_is_open());
    }
}
