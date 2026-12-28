use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::Path;
use tokio::process::Command;

/// Single declared CLI option entry from `--launch-api`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LaunchOption {
    pub name: String,
    #[serde(default)]
    pub value: Option<String>,
}

/// Parsed response from `horizon-prepare --launch-api`
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PrepareLaunchApi {
    pub launch_api: String,
    pub minecraft: String,
    #[serde(default)]
    pub java_major: Option<u32>,
    #[serde(default)]
    pub options: Vec<LaunchOption>,
}

/// Parsed response from `horizon-client --launch-api`
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClientLaunchApi {
    pub launch_api: String,
    #[serde(default)]
    pub options: Vec<LaunchOption>,
    #[serde(default)]
    pub content: Value,
}

impl ClientLaunchApi {
    /// Ensures we only pass flags explicitly declared by the installed release.
    pub fn supports(&self, flag: &str) -> bool {
        if self.options.is_empty() {
            return matches!(
                flag,
                "--resources" | "--game-dir" | "--home" | "--width" | "--height" | "--fullscreen" | "--session-stdin"
            );
        }
        self.options
            .iter()
            .any(|o| o.name == flag || o.name.starts_with(&format!("{flag} ")))
    }
}

fn extract_json_object(raw: &str) -> Option<&str> {
    let trimmed = raw.trim();
    if trimmed.starts_with('{') && trimmed.ends_with('}') {
        return Some(trimmed);
    }
    let start = trimmed.find('{')?;
    let end = trimmed.rfind('}')?;
    (end >= start).then(|| &trimmed[start..=end])
}

fn value_to_string(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        Value::Bool(b) => b.to_string(),
        _ => "unknown".to_string(),
    }
}

fn parse_options(val: Option<&Value>) -> Vec<LaunchOption> {
    let Some(items) = val.and_then(|v| v.as_array()) else {
        return Vec::new();
    };
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        if let Some(s) = item.as_str() {
            let name = s.split_whitespace().next().unwrap_or(s).to_string();
            out.push(LaunchOption { name, value: None });
        } else if let Some(obj) = item.as_object() {
            let name = obj
                .get("name")
                .or_else(|| obj.get("flag"))
                .or_else(|| obj.get("arg"))
                .and_then(|v| v.as_str())
                .map(|s| s.to_string());
            if let Some(name) = name {
                let value = obj
                    .get("value")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string());
                out.push(LaunchOption { name, value });
            }
        }
    }
    out
}

fn read_minecraft_from_lock(prepare_bin: &Path) -> Option<String> {
    let lock_path = prepare_bin.parent()?.join("research-lock.json");
    let raw = std::fs::read_to_string(lock_path).ok()?;
    let json: Value = serde_json::from_str(&raw).ok()?;
    json.get("minecraft")
        .or_else(|| json.get("minecraft_version"))
        .or_else(|| json.get("version"))
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
        .or_else(|| {
            json.get("minecraft")
                .and_then(|m| m.get("version").or_else(|| m.get("id")))
                .and_then(|v| v.as_str())
                .map(|s| s.to_string())
        })
}

pub fn parse_prepare_launch_api_str(raw: &str, fallback_minecraft: Option<String>) -> Result<PrepareLaunchApi> {
    let slice = extract_json_object(raw).with_context(|| {
        let preview: String = raw.chars().take(180).collect();
        format!("No JSON object in horizon-prepare --launch-api output: {preview}")
    })?;
    let val: Value = serde_json::from_str(slice).with_context(|| {
        let preview: String = slice.chars().take(180).collect();
        format!("Invalid JSON from horizon-prepare --launch-api: {preview}")
    })?;

    let launch_api = val
        .get("launch_api")
        .map(value_to_string)
        .unwrap_or_else(|| "unknown".into());

    let minecraft = val
        .get("minecraft")
        .or_else(|| val.get("minecraft_version"))
        .or_else(|| val.get("mc_version"))
        .and_then(|v| {
            v.as_str()
                .map(|s| s.to_string())
                .or_else(|| v.get("version").or_else(|| v.get("id")).and_then(|x| x.as_str()).map(|s| s.to_string()))
        })
        .or(fallback_minecraft)
        .with_context(|| {
            let keys = val
                .as_object()
                .map(|m| m.keys().cloned().collect::<Vec<_>>().join(", "))
                .unwrap_or_default();
            format!("Missing minecraft version in horizon-prepare --launch-api (keys: [{keys}])")
        })?;

    let java_major = val
        .get("java_major")
        .or_else(|| val.get("java"))
        .and_then(|v| v.as_u64())
        .map(|n| n as u32);

    let options = parse_options(val.get("options"));

    Ok(PrepareLaunchApi {
        launch_api,
        minecraft,
        java_major,
        options,
    })
}

pub fn parse_client_launch_api_str(raw: &str) -> Result<ClientLaunchApi> {
    let slice = extract_json_object(raw).with_context(|| {
        let preview: String = raw.chars().take(180).collect();
        format!("No JSON object in horizon-client --launch-api output: {preview}")
    })?;
    let val: Value = serde_json::from_str(slice).with_context(|| {
        let preview: String = slice.chars().take(180).collect();
        format!("Invalid JSON from horizon-client --launch-api: {preview}")
    })?;

    let launch_api = val
        .get("launch_api")
        .map(value_to_string)
        .unwrap_or_else(|| "unknown".into());
    let options = parse_options(val.get("options"));
    let content = val.get("content").cloned().unwrap_or(Value::Null);

    Ok(ClientLaunchApi {
        launch_api,
        options,
        content,
    })
}

pub async fn query_prepare_api(prepare_bin: &Path) -> Result<PrepareLaunchApi> {
    let output = Command::new(prepare_bin)
        .arg("--launch-api")
        .output()
        .await
        .with_context(|| format!("Failed to invoke {} --launch-api", prepare_bin.display()))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        anyhow::bail!(
            "horizon-prepare --launch-api exited {:?}: {}",
            output.status.code(),
            stderr.trim()
        );
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    let fallback_mc = read_minecraft_from_lock(prepare_bin);
    parse_prepare_launch_api_str(&stdout, fallback_mc)
}

pub async fn query_client_api(client_bin: &Path) -> Result<ClientLaunchApi> {
    let output = Command::new(client_bin)
        .arg("--launch-api")
        .output()
        .await
        .with_context(|| format!("Failed to invoke {} --launch-api", client_bin.display()))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        anyhow::bail!(
            "horizon-client --launch-api exited {:?}: {}",
            output.status.code(),
            stderr.trim()
        );
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    parse_client_launch_api_str(&stdout)
}
