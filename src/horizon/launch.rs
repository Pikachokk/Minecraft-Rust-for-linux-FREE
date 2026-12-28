use anyhow::{Context, Result};
use std::path::PathBuf;
use std::process::Stdio;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;

use crate::auth::session::GameSession;
use crate::horizon::api::query_client_api;
use crate::horizon::prepare::check_prepared;

pub struct LaunchRequest {
    pub client_bin: PathBuf,
    pub prepare_bin: PathBuf,
    pub prepared_dir: PathBuf,
    pub instance_dir: PathBuf,
    pub width: u32,
    pub height: u32,
    pub fullscreen: bool,
    pub use_wayland: bool,
    pub session: Option<GameSession>,
}

#[derive(Debug)]
pub struct LaunchOutcome {
    pub exit_code: i32,
    pub crash_report_path: Option<String>,
}

pub async fn launch_horizon(req: LaunchRequest) -> Result<LaunchOutcome> {
    // Gate 1: Verify prepared resources with horizon-prepare --check
    let check_code = check_prepared(&req.prepare_bin, &req.prepared_dir).await?;
    if check_code != 0 {
        anyhow::bail!(
            "Prepared resources are not ready (horizon-prepare --check exit code {check_code}). Run repair before launching."
        );
    }

    // Gate 2: Inspect installed client capabilities so only supported flags are passed
    let api = query_client_api(&req.client_bin).await?;
    std::fs::create_dir_all(&req.instance_dir)?;

    let mut cmd = Command::new(&req.client_bin);
    cmd.current_dir(&req.instance_dir)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    if api.supports("--resources") {
        cmd.arg("--resources").arg(&req.prepared_dir);
    }
    if api.supports("--game-dir") {
        cmd.arg("--game-dir").arg(&req.instance_dir);
    }
    if api.supports("--home") {
        cmd.arg("--home").arg(&req.instance_dir);
    }
    if api.supports("--width") {
        cmd.arg("--width").arg(req.width.to_string());
    }
    if api.supports("--height") {
        cmd.arg("--height").arg(req.height.to_string());
    }
    if req.fullscreen && api.supports("--fullscreen") {
        cmd.arg("--fullscreen");
    }
    if req.use_wayland {
        cmd.env("WINIT_UNIX_BACKEND", "wayland");
    }

    let send_session_stdin = req.session.is_some() && api.supports("--session-stdin");
    if send_session_stdin {
        cmd.arg("--session-stdin").stdin(Stdio::piped());
    }

    let mut child = cmd
        .spawn()
        .with_context(|| format!("Failed to start {}", req.client_bin.display()))?;

    // Hand over official Microsoft session strictly via stdin JSON — never CLI argv!
    if send_session_stdin {
        if let (Some(mut stdin), Some(session)) = (child.stdin.take(), req.session) {
            let payload = serde_json::to_vec(&session)?;
            stdin.write_all(&payload).await?;
            stdin.write_all(b"\n").await?;
            stdin.shutdown().await?;
        }
    }

    let stderr = child.stderr.take().context("Missing client stderr")?;
    let mut err_lines = Vec::new();
    let mut reader = BufReader::new(stderr).lines();
    while let Ok(Some(line)) = reader.next_line().await {
        tracing::debug!(client_stderr = %line);
        err_lines.push(line);
    }

    let status = child.wait().await?;
    let exit_code = status.code().unwrap_or(-1);
    let crash_report_path = if matches!(exit_code, 1 | 101) {
        err_lines.last().cloned()
    } else {
        None
    };

    if exit_code == 2 {
        anyhow::bail!("horizon-client rejected arguments (exit 2): {}", err_lines.join(" "));
    }

    Ok(LaunchOutcome {
        exit_code,
        crash_report_path,
    })
}
