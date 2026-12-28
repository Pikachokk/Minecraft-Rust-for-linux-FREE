use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

use crate::system::directories::HorizonDirs;

fn default_player() -> String {
    "Player".to_string()
}

fn default_distro() -> String {
    "arch".to_string()
}

fn default_concurrency() -> usize {
    0
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    pub launcher: LauncherConfig,
    pub game: GameConfig,
    pub repo: RepoConfig,
    #[serde(default = "default_player")]
    pub active_profile_name: String,
    #[serde(default)]
    pub active_release_tag: Option<String>,
    #[serde(default = "default_distro")]
    pub distro: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LauncherConfig {
    pub theme_mode: String,
    pub accent_color: String,
    pub custom_canvas_color: String,
    pub custom_surface_color: String,
    pub animations_enabled: bool,
    pub language: String,
    pub client_dir: PathBuf,
    pub download_dir: PathBuf,
    pub launch_on_startup: bool,
    pub minimize_on_launch: bool,
    pub check_updates_on_startup: bool,
    pub notifications_enabled: bool,
    #[serde(default = "default_concurrency")]
    pub download_concurrency: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GameConfig {
    pub ram_mb: u64,
    pub java_auto_detect: bool,
    pub java_path: PathBuf,
    pub game_dir: PathBuf,
    pub resolution_width: u32,
    pub resolution_height: u32,
    pub fullscreen: bool,
    pub use_wayland: bool,
    pub custom_args: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RepoConfig {
    pub horizon_repo_url: String,
    pub horizon_manifest_url: String,
    pub mojang_manifest_url: String,
    pub mojang_assets_base_url: String,
    pub verify_sha1: bool,
    pub resume_downloads: bool,
    pub custom_install_notes: String,
}

impl Default for AppConfig {
    fn default() -> Self {
        let dirs = HorizonDirs::discover();
        Self {
            launcher: LauncherConfig {
                theme_mode: "dark".into(),
                accent_color: "#10b981".into(),
                custom_canvas_color: "#0c1015".into(),
                custom_surface_color: "#151c24".into(),
                animations_enabled: true,
                language: "ru".into(),
                client_dir: dirs.releases,
                download_dir: dirs.downloads,
                launch_on_startup: false,
                minimize_on_launch: true,
                check_updates_on_startup: true,
                notifications_enabled: true,
                download_concurrency: 0,
            },
            game: GameConfig {
                ram_mb: 4096,
                java_auto_detect: true,
                java_path: PathBuf::from("/usr/lib/jvm/java-25-openjdk/bin/java"),
                game_dir: dirs.instances.join("default"),
                resolution_width: 1280,
                resolution_height: 720,
                fullscreen: false,
                use_wayland: true,
                custom_args: String::new(),
            },
            repo: RepoConfig {
                horizon_repo_url: "https://github.com/horizon-rust/horizon".into(),
                horizon_manifest_url: "https://api.github.com/repos/horizon-rust/horizon/releases?per_page=15".into(),
                mojang_manifest_url: "https://piston-meta.mojang.com/mc/game/version_manifest_v2.json".into(),
                mojang_assets_base_url: "https://resources.download.minecraft.net/".into(),
                verify_sha1: true,
                resume_downloads: true,
                custom_install_notes: "".to_string(),
            },
            active_profile_name: default_player(),
            active_release_tag: None,
            distro: default_distro(),
        }
    }
}

impl AppConfig {
    pub fn config_path() -> PathBuf {
        HorizonDirs::discover().config.join("config.json")
    }

    pub fn load_or_default() -> Result<Self> {
        let path = Self::config_path();
        if !path.exists() {
            let cfg = Self::default();
            let _ = cfg.save();
            return Ok(cfg);
        }
        match std::fs::read_to_string(&path)
            .ok()
            .and_then(|raw| serde_json::from_str::<Self>(&raw).ok())
        {
            Some(mut cfg) => {
                if cfg.repo.horizon_manifest_url.contains("horizon-mc/horizon-client")
                    || cfg.repo.horizon_manifest_url.contains("raw.githubusercontent.com")
                    || cfg.repo.horizon_manifest_url.trim().is_empty()
                {
                    tracing::info!("Migrating legacy manifest URL in config.json to official GitHub Releases API");
                    cfg.repo.horizon_repo_url = "https://github.com/horizon-rust/horizon".into();
                    cfg.repo.horizon_manifest_url =
                        "https://api.github.com/repos/horizon-rust/horizon/releases?per_page=15".into();
                    let _ = cfg.save();
                }
                Ok(cfg)
            }
            None => {
                tracing::warn!("Corrupted config.json detected; backing up and restoring defaults");
                let backup = path.with_extension("json.bak");
                let _ = std::fs::copy(&path, backup);
                let cfg = Self::default();
                let _ = cfg.save();
                Ok(cfg)
            }
        }
    }

    pub fn save(&self) -> Result<()> {
        let path = Self::config_path();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(self)?)?;
        std::fs::rename(&tmp, &path)?;
        Ok(())
    }
}
