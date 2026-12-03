// SPDX-License-Identifier: MPL-2.0

//! Persistent application configuration backed by `cosmic-config`.

use cosmic::cosmic_config::{self, CosmicConfigEntry, cosmic_config_derive::CosmicConfigEntry};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

pub const APP_ID: &str = "dev.nicky.CossI";
pub const CONFIG_VERSION: u64 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ThemeChoice {
    System,
    Dark,
    Light,
    HighContrastDark,
    HighContrastLight,
}

impl Default for ThemeChoice {
    fn default() -> Self {
        Self::System
    }
}

impl ThemeChoice {
    pub const ALL: [Self; 5] = [
        Self::System,
        Self::Dark,
        Self::Light,
        Self::HighContrastDark,
        Self::HighContrastLight,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::System => "System",
            Self::Dark => "Dark",
            Self::Light => "Light",
            Self::HighContrastDark => "High contrast dark",
            Self::HighContrastLight => "High contrast light",
        }
    }

    pub fn index(self) -> usize {
        Self::ALL.iter().position(|c| *c == self).unwrap_or(0)
    }

    pub fn from_index(index: usize) -> Self {
        Self::ALL.get(index).copied().unwrap_or_default()
    }

    /// Resolve the stored choice against the system theme.
    pub fn resolve(self, system: &cosmic::theme::Theme) -> cosmic::theme::Theme {
        use cosmic::theme::Theme;
        match self {
            Self::System => Theme::system(Arc::new(system.cosmic().clone())),
            Self::Dark => Theme::dark(),
            Self::Light => Theme::light(),
            Self::HighContrastDark => Theme::dark_hc(),
            Self::HighContrastLight => Theme::light_hc(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CloseAction {
    Background,
    Quit,
}

impl Default for CloseAction {
    fn default() -> Self {
        Self::Background
    }
}

impl CloseAction {
    pub const ALL: [Self; 2] = [Self::Background, Self::Quit];

    pub fn label(self) -> &'static str {
        match self {
            Self::Background => "Hide to background",
            Self::Quit => "Quit CossI",
        }
    }

    pub fn index(self) -> usize {
        Self::ALL.iter().position(|c| *c == self).unwrap_or(0)
    }

    pub fn from_index(index: usize) -> Self {
        Self::ALL.get(index).copied().unwrap_or_default()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NotifyPolicy {
    Unfocused,
    Always,
    Never,
}

impl Default for NotifyPolicy {
    fn default() -> Self {
        Self::Unfocused
    }
}

impl NotifyPolicy {
    pub const ALL: [Self; 3] = [Self::Unfocused, Self::Always, Self::Never];

    pub fn label(self) -> &'static str {
        match self {
            Self::Unfocused => "Only when unfocused",
            Self::Always => "Always",
            Self::Never => "Never",
        }
    }

    pub fn index(self) -> usize {
        Self::ALL.iter().position(|c| *c == self).unwrap_or(0)
    }

    pub fn from_index(index: usize) -> Self {
        Self::ALL.get(index).copied().unwrap_or_default()
    }
}

/// Syntax colour schemes bundled with `iced::highlighter`.
pub const SYNTAX_THEMES: [&str; 6] = [
    "Match app theme",
    "Solarized dark",
    "Base16 Mocha",
    "Base16 Ocean",
    "Base16 Eighties",
    "InspiredGitHub",
];

/// Resolve the stored syntax theme name to an iced highlighter theme.
#[allow(dead_code)]
pub fn syntax_theme(name: &str, dark: bool) -> cosmic::iced::highlighter::Theme {
    use cosmic::iced::highlighter::Theme;
    match name {
        "Solarized dark" => Theme::SolarizedDark,
        "Base16 Mocha" => Theme::Base16Mocha,
        "Base16 Ocean" => Theme::Base16Ocean,
        "Base16 Eighties" => Theme::Base16Eighties,
        "InspiredGitHub" => Theme::InspiredGitHub,
        _ => {
            if dark {
                Theme::Base16Ocean
            } else {
                Theme::InspiredGitHub
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum LeftView {
    #[default]
    Files,
    Editor,
}

#[derive(Debug, Clone, CosmicConfigEntry, PartialEq)]
#[version = 1]
pub struct Config {
    pub theme: ThemeChoice,
    /// Interface scale applied to the whole window (0.8 - 1.4).
    pub ui_scale: f32,
    pub close_action: CloseAction,
    pub notify_policy: NotifyPolicy,
    pub notify_ai: bool,
    pub notify_jobs: bool,
    pub editor_font_size: f32,
    pub chat_font_size: f32,
    pub syntax_theme: String,
    pub last_project: String,
    pub left_open: bool,
    pub right_open: bool,
    pub left_width: f32,
    pub editor_width: f32,
    pub left_view: LeftView,
    pub right_width: f32,
    pub exec_allowlist: Vec<String>,
    pub gpu_endpoint: String,
    pub cpu_endpoint: String,
    pub nas_endpoint: String,
    pub chat_lane: usize,
    pub chat_model: String,
    pub embedding_model: String,
    /// 0 = GPU lane, 1 = CPU lane, 2 = NAS lane.
    pub embedding_lane: usize,
    pub auto_speak: bool,
    pub voice_name: String,
    pub voice_speed: f32,
    /// App capability mode: Plan (read-only + approvals) or Build (full access in-project).
    pub mode: crate::skills::AppMode,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            theme: ThemeChoice::default(),
            ui_scale: 1.0,
            close_action: CloseAction::default(),
            notify_policy: NotifyPolicy::default(),
            notify_ai: true,
            notify_jobs: true,
            editor_font_size: 14.0,
            chat_font_size: 14.0,
            syntax_theme: SYNTAX_THEMES[0].to_string(),
            last_project: String::new(),
            left_open: true,
            right_open: true,
            left_width: 280.0,
            editor_width: 600.0,
            left_view: LeftView::Files,
            right_width: 380.0,
            exec_allowlist: vec![
                "cargo".into(),
                "rustc".into(),
                "rustfmt".into(),
                "just".into(),
                "git".into(),
                "rg".into(),
                "grep".into(),
                "ls".into(),
                "cat".into(),
                "find".into(),
                "wc".into(),
                "head".into(),
                "tail".into(),
                "npm".into(),
                "npx".into(),
                "node".into(),
                "tsc".into(),
                "python3".into(),
                "pytest".into(),
                "ruff".into(),
                "make".into(),
            ],
            gpu_endpoint: "http://127.0.0.1:11436".into(),
            cpu_endpoint: "http://127.0.0.1:11437".into(),
            nas_endpoint: "http://10.0.0.10:11434".into(),
            chat_lane: 0,
            chat_model: String::new(),
            embedding_model: "nas:5001/models/qwen3-embedding:0.6b".into(),
            embedding_lane: 0,
            auto_speak: false,
            voice_name: "af_heart".into(),
            voice_speed: 1.0,
            mode: crate::skills::AppMode::Plan,
        }
    }
}

/// Read the stored configuration, falling back to defaults.
pub fn load() -> Config {
    load_with_errors().0
}

/// Read the stored configuration, returning `(config, error)`.
///
/// Previously all `cosmic_config` errors were silently discarded; now they are
/// logged and returned. "Key not configured" (`NotFound`) on first run is not
/// treated as a real error, but parse/IO/get-key problems are surfaced.
pub fn load_with_errors() -> (Config, Option<String>) {
    let handle = match cosmic_config::Config::new(APP_ID, CONFIG_VERSION) {
        Ok(handle) => handle,
        Err(why) => {
            let msg = format!("could not open config directory: {why}");
            eprintln!("{msg}");
            return (Config::default(), Some(msg));
        }
    };
    match Config::get_entry(&handle) {
        Ok(config) => (config, None),
        Err((errors, config)) => {
            for error in &errors {
                eprintln!("config: {error}");
            }
            let real: Vec<String> = errors
                .iter()
                .filter(|error| !matches!(error, cosmic_config::Error::NotFound))
                .map(|error| error.to_string())
                .collect();
            if real.is_empty() {
                (config, None)
            } else {
                (config, Some(real.join("\n")))
            }
        }
    }
}

pub fn handle() -> Option<cosmic_config::Config> {
    cosmic_config::Config::new(APP_ID, CONFIG_VERSION).ok()
}
