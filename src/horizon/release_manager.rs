use anyhow::{Context, Result};
use ed25519_dalek::{Signature, Verifier, VerifyingKey};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use tokio::fs;
use tokio::io::AsyncReadExt;

pub const DEFAULT_RELEASES_API: &str =
    "https://api.github.com/repos/horizon-rust/horizon/releases?per_page=15";
pub const LINUX_ARCHIVE_NAME: &str = "horizon-linux-x86_64.tar.gz";

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct GithubRelease {
    pub tag_name: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub prerelease: bool,
    pub assets: Vec<GithubAsset>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct GithubAsset {
    pub name: String,
    pub browser_download_url: String,
    pub size: u64,
}

#[derive(Debug, Clone)]
pub struct SelectedRelease {
    pub tag: String,
    pub archive: GithubAsset,
    pub sha256sums: Option<GithubAsset>,
    pub sha256sums_sig: Option<GithubAsset>,
}

pub async fn fetch_releases(client: &Client, api_url: &str) -> Result<Vec<GithubRelease>> {
    let releases: Vec<GithubRelease> = client
        .get(api_url)
        .header("Accept", "application/vnd.github+json")
        .header("User-Agent", "HorizonLauncher/1.0 (Linux x86_64)")
        .send()
        .await?
        .error_for_status()?
        .json()
        .await?;
    Ok(releases)
}

pub fn pick_linux_release(releases: &[GithubRelease], allow_prerelease: bool) -> Option<SelectedRelease> {
    for rel in releases {
        if rel.prerelease && !allow_prerelease {
            continue;
        }
        let Some(archive) = rel.assets.iter().find(|a| a.name == LINUX_ARCHIVE_NAME) else {
            continue;
        };
        let sha256sums = rel.assets.iter().find(|a| a.name == "SHA256SUMS").cloned();
        let sha256sums_sig = rel.assets.iter().find(|a| a.name == "SHA256SUMS.sig").cloned();
        return Some(SelectedRelease {
            tag: rel.tag_name.clone(),
            archive: archive.clone(),
            sha256sums,
            sha256sums_sig,
        });
    }
    None
}

/// Verifies SHA256SUMS entry for the downloaded archive.
pub async fn verify_sha256sums(archive_path: &Path, sums_text: &str, expected_filename: &str) -> Result<String> {
    let expected = sums_text
        .lines()
        .find_map(|line| {
            let mut parts = line.split_whitespace();
            let hash = parts.next()?;
            let name = parts.next()?.trim_start_matches('*');
            (name == expected_filename).then(|| hash.to_lowercase())
        })
        .with_context(|| format!("Entry {expected_filename} missing from SHA256SUMS"))?;

    let actual = compute_sha256(archive_path).await?;
    if actual != expected {
        anyhow::bail!("SHA-256 mismatch for {expected_filename}: expected {expected}, got {actual}");
    }
    Ok(actual)
}

/// Verifies detached Ed25519 signature over SHA256SUMS using the official Horizon release key.
pub fn verify_ed25519_signature(
    sums_bytes: &[u8],
    sig_bytes: &[u8],
    public_key_bytes: &[u8; 32],
) -> Result<()> {
    let key = VerifyingKey::from_bytes(public_key_bytes)
        .context("Invalid Ed25519 verifying key")?;
    let signature = Signature::from_slice(sig_bytes)
        .context("Invalid Ed25519 signature length")?;
    key.verify(sums_bytes, &signature)
        .context("Ed25519 signature verification failed for SHA256SUMS")?;
    Ok(())
}

pub async fn compute_sha256(path: &Path) -> Result<String> {
    let mut file = fs::File::open(path).await?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf).await?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}

pub fn verify_release_layout(release_dir: &Path) -> Result<()> {
    // Self-heal already-extracted archives that had a wrapper folder (e.g. horizon-linux-x86_64/)
    let _ = crate::horizon::archive::flatten_release_dir(release_dir);

    for bin in ["horizon-client", "horizon-prepare"] {
        let target: PathBuf = release_dir.join(bin);
        if !target.exists() {
            let found = std::fs::read_dir(release_dir)
                .ok()
                .map(|rd| {
                    rd.filter_map(|e| e.ok().map(|x| x.file_name().to_string_lossy().into_owned()))
                        .collect::<Vec<_>>()
                        .join(", ")
                })
                .unwrap_or_else(|| "unreadable".into());
            anyhow::bail!(
                "Release directory incomplete: missing {} (found: [{}])",
                target.display(),
                found
            );
        }
    }

    for extra in ["research-lock.json", "exporters"] {
        let target: PathBuf = release_dir.join(extra);
        if !target.exists() {
            tracing::warn!("Optional release entry missing at top level: {}", target.display());
        }
    }

    Ok(())
}
