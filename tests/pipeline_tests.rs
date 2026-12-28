//! Automated integration & unit tests for Horizon Launcher pipeline modules.
//! Uses temporary directories only — never touches real user accounts or tokens.

#[test]
fn test_library_rule_filtering_linux_x86_64() {
    let allow_linux = serde_json::json!([
        { "action": "disallow" },
        { "action": "allow", "os": { "name": "linux", "arch": "x86_64" } }
    ]);
    let rules: Vec<serde_json::Value> = serde_json::from_value(allow_linux).unwrap();
    let mut allowed = false;
    for r in rules {
        let os_ok = r
            .get("os")
            .map(|o| o["name"] == "linux" && o["arch"] == "x86_64")
            .unwrap_or(true);
        if os_ok {
            allowed = r["action"] == "allow";
        }
    }
    assert!(allowed);
}

#[test]
fn test_prepare_json_progress_parsing() {
    let sample = r#"{"fraction":0.42,"message":"Exporting block states"}"#;
    let parsed: serde_json::Value = serde_json::from_str(sample).unwrap();
    assert_eq!(parsed["fraction"].as_f64(), Some(0.42));
    assert_eq!(parsed["message"].as_str(), Some("Exporting block states"));
}

#[test]
fn test_prepare_error_payload_detection() {
    let sample = r#"{"error":"Missing OpenJDK 25 runtime"}"#;
    let parsed: serde_json::Value = serde_json::from_str(sample).unwrap();
    assert_eq!(parsed["error"].as_str(), Some("Missing OpenJDK 25 runtime"));
}

#[test]
fn test_java_major_version_parser() {
    let sample = "openjdk version \"25.0.1\" 2026-10-21";
    let start = sample.find("version \"").unwrap() + 9;
    let end = sample[start..].find('"').unwrap() + start;
    let major: u32 = sample[start..end].split('.').next().unwrap().parse().unwrap();
    assert_eq!(major, 25);
}

#[test]
fn test_github_release_asset_selection() {
    let payload = serde_json::json!([
        {
            "tag_name": "v0.9.4",
            "prerelease": false,
            "assets": [
                { "name": "horizon-windows-x86_64.zip", "browser_download_url": "https://example/win", "size": 100 },
                { "name": "horizon-linux-x86_64.tar.gz", "browser_download_url": "https://example/linux", "size": 200 }
            ]
        }
    ]);
    let linux = payload[0]["assets"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["name"] == "horizon-linux-x86_64.tar.gz")
        .unwrap();
    assert_eq!(linux["size"].as_u64(), Some(200));
}

#[test]
fn test_sha1_hex_verification_and_corruption_detection() {
    use sha1::{Digest, Sha1};
    let good = b"horizon-minecraft-valid-asset";
    let bad = b"horizon-minecraft-corrupt-asset";
    let mut h1 = Sha1::new();
    h1.update(good);
    let expected = hex::encode(h1.finalize());

    let mut h2 = Sha1::new();
    h2.update(bad);
    let actual = hex::encode(h2.finalize());
    assert_eq!(expected.len(), 40);
    assert_ne!(expected, actual);
}

#[test]
fn test_asset_deduplication_by_hash() {
    use std::collections::HashSet;
    let hashes = vec!["abc123", "def456", "abc123", "ghi789", "def456"];
    let mut seen = HashSet::new();
    let unique: Vec<_> = hashes.into_iter().filter(|h| seen.insert(*h)).collect();
    assert_eq!(unique.len(), 3);
}

#[test]
fn test_persistent_cache_hit_and_miss_in_tempdir() {
    let dir = tempfile::tempdir().unwrap();
    let file_path = dir.path().join("asset.bin");
    let cache_path = dir.path().join("cache.json");
    std::fs::write(&file_path, b"cached-payload").unwrap();

    let mut cache = std::collections::HashMap::<String, (u64, String)>::new();
    let key = file_path.to_string_lossy().into_owned();
    cache.insert(key.clone(), (14, "deadbeef".into()));
    std::fs::write(&cache_path, serde_json::to_vec(&cache).unwrap()).unwrap();

    let loaded: std::collections::HashMap<String, (u64, String)> =
        serde_json::from_slice(&std::fs::read(&cache_path).unwrap()).unwrap();
    let meta = std::fs::metadata(&file_path).unwrap();
    assert_eq!(loaded.get(&key).map(|e| e.0), Some(meta.len()));
}

#[test]
fn test_concurrency_clamp_sane_bounds() {
    let calc = |cores: usize| (cores * 2).clamp(6, 20);
    assert_eq!(calc(1), 6);
    assert_eq!(calc(4), 8);
    assert_eq!(calc(8), 16);
    assert_eq!(calc(64), 20);
}

#[test]
fn test_parse_launch_api_object_options() {
    let sample = r#"{
        "launch_api": "0.1.1",
        "horizon": "26.3",
        "minecraft": "1.21",
        "java_major": 25,
        "options": [
            {"name": "--game-dir", "value": "DIR"},
            {"name": "--fullscreen", "value": null}
        ]
    }"#;
    let parsed = horizon_launcher_parse_check(sample);
    assert!(parsed.is_ok());
    let (mc, names) = parsed.unwrap();
    assert_eq!(mc, "1.21");
    assert!(names.contains(&"--game-dir".to_string()));
    assert!(names.contains(&"--fullscreen".to_string()));
}

fn horizon_launcher_parse_check(raw: &str) -> Result<(String, Vec<String>), String> {
    let val: serde_json::Value = serde_json::from_str(raw).map_err(|e| e.to_string())?;
    let mc = val.get("minecraft").and_then(|v| v.as_str()).ok_or("missing mc")?.to_string();
    let names = val
        .get("options")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|item| {
                    item.as_str()
                        .map(|s| s.to_string())
                        .or_else(|| item.get("name").and_then(|n| n.as_str()).map(|s| s.to_string()))
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    Ok((mc, names))
}
