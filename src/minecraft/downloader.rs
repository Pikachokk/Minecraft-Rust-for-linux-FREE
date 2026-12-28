use anyhow::{Context, Result};
use futures_util::StreamExt;
use reqwest::header::RANGE;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, RwLock};
use std::time::Duration;
use tokio::fs::{self, OpenOptions};
use tokio::io::AsyncWriteExt;
use tokio::sync::Semaphore;

use crate::minecraft::integrity::verify_sha1_file;

/// Computes sensible default concurrency based on available CPU cores (clamped 6..=20).
pub fn recommended_concurrency() -> usize {
    let cores = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4);
    (cores * 2).clamp(6, 20)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CacheEntry {
    size: u64,
    sha1: String,
    verified_unix: u64,
}

/// Persistent metadata cache avoiding redundant SHA-1 re-hashing of thousands of
/// already-verified Minecraft asset/library files on repeated installs.
pub struct VerificationCache {
    path: PathBuf,
    entries: RwLock<HashMap<String, CacheEntry>>,
    dirty: AtomicBool,
}

impl VerificationCache {
    pub fn load(path: PathBuf) -> Self {
        let entries: HashMap<String, CacheEntry> = std::fs::read_to_string(&path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        Self {
            path,
            entries: RwLock::new(entries),
            dirty: AtomicBool::new(false),
        }
    }

    pub fn is_valid(&self, file_path: &Path, expected_sha1: &str, expected_size: Option<u64>) -> bool {
        let Ok(meta) = std::fs::metadata(file_path) else {
            return false;
        };
        if !meta.is_file() {
            return false;
        }
        let disk_size = meta.len();
        if let Some(exp_sz) = expected_size {
            if exp_sz > 0 && disk_size != exp_sz {
                return false;
            }
        }
        let key = file_path.to_string_lossy();
        let Ok(map) = self.entries.read() else {
            return false;
        };
        match map.get(key.as_ref()) {
            Some(entry) => {
                entry.size == disk_size && entry.sha1.eq_ignore_ascii_case(expected_sha1)
            }
            None => false,
        }
    }

    pub fn record(&self, file_path: &Path, size: u64, sha1: &str) {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        if let Ok(mut map) = self.entries.write() {
            map.insert(
                file_path.to_string_lossy().into_owned(),
                CacheEntry {
                    size,
                    sha1: sha1.to_lowercase(),
                    verified_unix: now,
                },
            );
            self.dirty.store(true, Ordering::Release);
        }
    }

    pub fn flush(&self) -> Result<()> {
        if !self.dirty.swap(false, Ordering::AcqRel) {
            return Ok(());
        }
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let snapshot = self
            .entries
            .read()
            .map(|m| m.clone())
            .unwrap_or_default();
        let tmp = self.path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec(&snapshot)?)?;
        std::fs::rename(&tmp, &self.path)?;
        Ok(())
    }
}

pub struct ParallelDownloader {
    client: Client,
    semaphore: Arc<Semaphore>,
    cancel: Arc<AtomicBool>,
    bytes_transferred: Arc<AtomicU64>,
    cache_hits: Arc<AtomicU64>,
    cache: Option<Arc<VerificationCache>>,
}

impl ParallelDownloader {
    pub fn new(max_concurrency: usize) -> Self {
        Self::with_options(max_concurrency, Arc::new(AtomicBool::new(false)), None)
    }

    pub fn with_options(
        max_concurrency: usize,
        cancel: Arc<AtomicBool>,
        cache: Option<Arc<VerificationCache>>,
    ) -> Self {
        let pool_size = max_concurrency.clamp(1, 32);
        let client = Client::builder()
            .user_agent("HorizonLauncher/2.0 (Linux x86_64)")
            .pool_max_idle_per_host(pool_size)
            .pool_idle_timeout(Duration::from_secs(90))
            .tcp_keepalive(Duration::from_secs(30))
            .tcp_nodelay(true)
            .connect_timeout(Duration::from_secs(15))
            .read_timeout(Duration::from_secs(45))
            .build()
            .expect("reqwest pooled client init");

        Self {
            client,
            semaphore: Arc::new(Semaphore::new(pool_size)),
            cancel,
            bytes_transferred: Arc::new(AtomicU64::new(0)),
            cache_hits: Arc::new(AtomicU64::new(0)),
            cache,
        }
    }

    pub fn cancel_token(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.cancel)
    }

    pub fn bytes_transferred(&self) -> u64 {
        self.bytes_transferred.load(Ordering::Relaxed)
    }

    pub fn cache_hits(&self) -> u64 {
        self.cache_hits.load(Ordering::Relaxed)
    }

    pub fn flush_cache(&self) {
        if let Some(ref c) = self.cache {
            let _ = c.flush();
        }
    }

    /// Checks smart cache first, then falls back to disk SHA-1 verification before
    /// touching the network. Returns Ok(true) if reused from cache/disk, Ok(false) if downloaded.
    pub async fn fetch_verified_file(
        &self,
        url: &str,
        dest: &Path,
        expected_sha1: &str,
        retries: u32,
    ) -> Result<()> {
        let _ = self
            .fetch_verified_file_sized(url, dest, expected_sha1, None, retries)
            .await?;
        Ok(())
    }

    pub async fn fetch_verified_file_sized(
        &self,
        url: &str,
        dest: &Path,
        expected_sha1: &str,
        expected_size: Option<u64>,
        retries: u32,
    ) -> Result<bool> {
        // Fast path 1: persistent verification cache (O(1) stat + map lookup)
        if let Some(ref cache) = self.cache {
            if cache.is_valid(dest, expected_sha1, expected_size) {
                self.cache_hits.fetch_add(1, Ordering::Relaxed);
                return Ok(true);
            }
        }

        // Fast path 2: existing file on disk matches expected size + SHA-1
        if dest.exists() {
            let size_ok = match (expected_size, fs::metadata(dest).await.ok()) {
                (Some(exp), Some(m)) if exp > 0 => m.len() == exp,
                _ => true,
            };
            if size_ok && verify_sha1_file(dest, expected_sha1).await.unwrap_or(false) {
                if let (Some(cache), Ok(meta)) = (&self.cache, fs::metadata(dest).await) {
                    cache.record(dest, meta.len(), expected_sha1);
                }
                self.cache_hits.fetch_add(1, Ordering::Relaxed);
                return Ok(true);
            }
        }

        let _permit = self.semaphore.acquire().await?;
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent).await?;
        }

        let part = dest.with_extension("part");
        for attempt in 0..=retries {
            if self.cancel.load(Ordering::SeqCst) {
                anyhow::bail!("Cancelled by user");
            }
            if attempt > 0 {
                let backoff_ms = 250u64 * (1u64 << attempt.min(5));
                tokio::time::sleep(Duration::from_millis(backoff_ms)).await;
            }

            let existing_len = fs::metadata(&part).await.map(|m| m.len()).unwrap_or(0);
            let mut req = self.client.get(url);
            if existing_len > 0 && attempt == 0 {
                req = req.header(RANGE, format!("bytes={existing_len}-"));
            }

            let resp = match req.send().await {
                Ok(r) => r,
                Err(e) if attempt < retries => {
                    tracing::warn!(url, attempt, err = %e, "Network error, retrying with backoff");
                    continue;
                }
                Err(e) => return Err(e).with_context(|| format!("GET {url}")),
            };

            let status = resp.status();
            let resumed = status.as_u16() == 206;
            if status.as_u16() == 416 {
                // Range not satisfiable: discard partial file and retry from 0
                let _ = fs::remove_file(&part).await;
                continue;
            }
            if !status.is_success() && !resumed {
                if attempt < retries && (status.is_server_error() || status.as_u16() == 429) {
                    tracing::warn!(url, attempt, %status, "Transient HTTP error, retrying");
                    continue;
                }
                anyhow::bail!("HTTP {status} for {url}");
            }

            let mut file = if resumed {
                OpenOptions::new().append(true).open(&part).await?
            } else {
                OpenOptions::new()
                    .create(true)
                    .write(true)
                    .truncate(true)
                    .open(&part)
                    .await?
            };

            let mut stream = resp.bytes_stream();
            let mut stream_err = None;
            while let Some(chunk) = stream.next().await {
                if self.cancel.load(Ordering::SeqCst) {
                    file.flush().await?;
                    anyhow::bail!("Paused; .part file kept for resume");
                }
                match chunk {
                    Ok(bytes) => {
                        self.bytes_transferred
                            .fetch_add(bytes.len() as u64, Ordering::Relaxed);
                        file.write_all(&bytes).await?;
                    }
                    Err(e) => {
                        stream_err = Some(e);
                        break;
                    }
                }
            }
            file.flush().await?;
            drop(file);

            if let Some(err) = stream_err {
                if attempt < retries {
                    tracing::warn!(url, attempt, err = %err, "Stream interrupted, keeping .part for resume");
                    continue;
                }
                return Err(err).with_context(|| format!("Stream failed for {url}"));
            }

            if verify_sha1_file(&part, expected_sha1).await.unwrap_or(false) {
                let final_size = fs::metadata(&part).await.map(|m| m.len()).unwrap_or(0);
                fs::rename(&part, dest).await?;
                if let Some(ref cache) = self.cache {
                    cache.record(dest, final_size, expected_sha1);
                }
                return Ok(false);
            }

            tracing::warn!(url, attempt, "SHA-1 mismatch — removing corrupted file and retrying");
            let _ = fs::remove_file(&part).await;
        }

        anyhow::bail!("Failed SHA-1 verification after {retries} retries: {url}")
    }
}
