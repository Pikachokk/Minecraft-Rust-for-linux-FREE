use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum InstallStage {
    GithubRelease,
    Manifest,
    MinecraftClient,
    Libraries,
    Assets,
    Verifying,
    Preparing,
    CheckReady,
    Complete,
}

#[derive(Debug, Clone)]
pub struct ProgressSnapshot {
    pub stage: InstallStage,
    pub overall_fraction: f64,
    pub stage_fraction: f64,
    pub files_done: usize,
    pub files_total: usize,
    pub speed_mbps: f64,
    pub eta_seconds: Option<u64>,
    pub label: String,
}
