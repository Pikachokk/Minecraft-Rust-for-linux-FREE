use anyhow::{Context, Result};
use reqwest::Client;
use serde::{Deserialize, Serialize};

pub const MOJANG_VERSION_MANIFEST_V2: &str =
    "https://piston-meta.mojang.com/mc/game/version_manifest_v2.json";
pub const MOJANG_ASSETS_BASE_URL: &str =
    "https://resources.download.minecraft.net/";

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct VersionManifestV2 {
    pub latest: LatestVersions,
    pub versions: Vec<ManifestVersionEntry>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct LatestVersions {
    pub release: String,
    pub snapshot: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ManifestVersionEntry {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub url: String,
    pub sha1: String,
}

pub async fn fetch_version_manifest(client: &Client, url: &str) -> Result<VersionManifestV2> {
    client
        .get(url)
        .send()
        .await
        .context("Failed to contact official Mojang manifest endpoint")?
        .error_for_status()?
        .json::<VersionManifestV2>()
        .await
        .context("Invalid Mojang version_manifest_v2.json")
}

pub fn find_version<'a>(manifest: &'a VersionManifestV2, version_id: &str) -> Result<&'a ManifestVersionEntry> {
    manifest
        .versions
        .iter()
        .find(|v| v.id == version_id)
        .with_context(|| format!("Minecraft version '{version_id}' not found in official Mojang manifest"))
}
