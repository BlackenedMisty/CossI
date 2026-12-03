// SPDX-License-Identifier: MPL-2.0

//! A tiny job tracker used by the status bar, toasts and desktop notifications.

#![allow(dead_code)]

use std::time::Instant;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JobKind {
    Ai,
    Index,
    Test,
    Git,
    Model,
    Voice,
    Other,
}

impl JobKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Ai => "AI",
            Self::Index => "Index",
            Self::Test => "Test",
            Self::Git => "Git",
            Self::Model => "Model",
            Self::Voice => "Voice",
            Self::Other => "Job",
        }
    }

    /// Whether this job should follow the "long-running jobs" notification toggle.
    pub fn is_long_running(self) -> bool {
        !matches!(self, Self::Ai)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JobState {
    Running,
    /// Work finished but not yet checked; not counted as done.
    Verifying(String),
    Done(String),
    Failed(String),
}

#[derive(Debug, Clone)]
pub struct Job {
    pub id: u64,
    pub kind: JobKind,
    pub title: String,
    pub state: JobState,
    pub started: Instant,
    pub finished: Option<Instant>,
}

impl Job {
    pub fn elapsed_secs(&self) -> u64 {
        self.finished
            .unwrap_or_else(Instant::now)
            .duration_since(self.started)
            .as_secs()
    }
}

#[derive(Debug, Default)]
pub struct Jobs {
    next_id: u64,
    items: Vec<Job>,
}

impl Jobs {
    pub fn new() -> Self {
        Self::default()
    }

    /// Start a job; returns its id.
    pub fn start(&mut self, kind: JobKind, title: impl Into<String>) -> u64 {
        self.next_id += 1;
        self.items.push(Job {
            id: self.next_id,
            kind,
            title: title.into(),
            state: JobState::Running,
            started: Instant::now(),
            finished: None,
        });
        self.next_id
    }

    pub fn finish(&mut self, id: u64, detail: impl Into<String>) -> Option<Job> {
        self.set_state(id, JobState::Done(detail.into()))
    }

    /// Mark a job as verifying (not yet done) until evidence is confirmed.
    pub fn mark_verifying(&mut self, id: u64, detail: impl Into<String>) -> Option<Job> {
        self.set_state(id, JobState::Verifying(detail.into()))
    }

    pub fn fail(&mut self, id: u64, detail: impl Into<String>) -> Option<Job> {
        self.set_state(id, JobState::Failed(detail.into()))
    }

    fn set_state(&mut self, id: u64, state: JobState) -> Option<Job> {
        let job = self.items.iter_mut().find(|job| job.id == id)?;
        job.state = state;
        job.finished = Some(Instant::now());
        Some(job.clone())
    }

    pub fn running(&self) -> impl Iterator<Item = &Job> {
        self.items
            .iter()
            .filter(|job| matches!(job.state, JobState::Running | JobState::Verifying(_)))
    }

    pub fn running_count(&self) -> usize {
        self.running().count()
    }

    /// Most recent running job, for the status bar label.
    pub fn latest_running(&self) -> Option<&Job> {
        self.running().last()
    }

    /// Keep only the most recent finished jobs so the list cannot grow forever.
    pub fn prune(&mut self) {
        const KEEP: usize = 40;
        let finished: Vec<u64> = self
            .items
            .iter()
            .filter(|job| matches!(job.state, JobState::Done(_) | JobState::Failed(_)))
            .map(|job| job.id)
            .collect();
        if finished.len() > KEEP {
            let excess = finished.len() - KEEP;
            let drop: std::collections::HashSet<u64> =
                finished.into_iter().take(excess).collect();
            self.items.retain(|job| !drop.contains(&job.id));
        }
    }
}
