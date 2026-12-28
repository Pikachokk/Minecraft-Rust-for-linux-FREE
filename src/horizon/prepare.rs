use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::process::Stdio;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;

/// Parsed line emitted by `horizon-prepare --progress json`
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct PrepareProgressEvent {
    #[serde(default)]
    pub message: Option<String>,
    #[serde(default)]
    pub fraction: Option<f64>,
    #[serde(default)]
    pub error: Option<String>,
}

pub fn parse_progress_line(line: &str) -> Option<PrepareProgressEvent> {
    let trimmed = line.trim();
    if !trimmed.starts_with('{') {
        return None;
    }
    serde_json::from_str(trimmed).ok()
}

/// Runs `horizon-prepare --prepare --server-jar ... --minecraft-dir ... --output ... --complete --progress json`
/// streaming real stdout JSON lines into the UI callback while capturing stderr diagnostics.
pub async fn run_prepare<F>(
    prepare_bin: &Path,
    java_home: Option<&Path>,
    minecraft_dir: &Path,
    server_jar: &Path,
    output_dir: &Path,
    mut on_event: F,
) -> Result<()>
where
    F: FnMut(PrepareProgressEvent) + Send,
{
    std::fs::create_dir_all(output_dir)?;

    let mut cmd = Command::new(prepare_bin);
    cmd.arg("--prepare")
        .arg("--server-jar")
        .arg(server_jar)
        .arg("--minecraft-dir")
        .arg(minecraft_dir)
        .arg("--output")
        .arg(output_dir)
        .arg("--complete")
        .arg("--progress")
        .arg("json")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    if let Some(jh) = java_home {
        cmd.env("JAVA_HOME", jh);
    }

    let mut child = cmd
        .spawn()
        .with_context(|| format!("Failed to spawn {}", prepare_bin.display()))?;

    let stdout = child.stdout.take().context("Missing stdout pipe")?;
    let stderr = child.stderr.take().context("Missing stderr pipe")?;

    let stderr_task = tokio::spawn(async move {
        let mut reader = BufReader::new(stderr).lines();
        let mut lines = Vec::new();
        while let Ok(Some(line)) = reader.next_line().await {
            lines.push(line);
        }
        lines.join("\n")
    });

    let mut lines = BufReader::new(stdout).lines();
    let mut last_error: Option<String> = None;

    while let Some(line) = lines.next_line().await? {
        if let Some(event) = parse_progress_line(&line) {
            if let Some(ref err) = event.error {
                last_error = Some(err.clone());
            }
            on_event(event);
        } else {
            tracing::debug!(line = %line, "horizon-prepare stdout");
        }
    }

    let status = child.wait().await?;
    let stderr_out = stderr_task.await.unwrap_or_default();

    if !status.success() {
        let reason = last_error.unwrap_or_else(|| stderr_out.trim().to_string());
        anyhow::bail!("horizon-prepare failed ({:?}): {}", status.code(), reason);
    }

    Ok(())
}

/// Runs `horizon-prepare --check --output PREPARED` and returns the exact exit code:
/// 0 = ready, 1 = missing/unsuitable resources, 2 = invalid CLI arguments.
pub async fn check_prepared(prepare_bin: &Path, output_dir: &Path) -> Result<i32> {
    let status = Command::new(prepare_bin)
        .arg("--check")
        .arg("--output")
        .arg(output_dir)
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .status()
        .await
        .with_context(|| format!("Failed to run {} --check", prepare_bin.display()))?;

    Ok(status.code().unwrap_or(1))
}
