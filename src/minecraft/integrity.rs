use anyhow::Result;
use sha1::{Digest, Sha1};
use std::path::Path;
use tokio::fs;
use tokio::io::AsyncReadExt;

pub async fn compute_sha1_file(path: &Path) -> Result<String> {
    let mut file = fs::File::open(path).await?;
    let mut hasher = Sha1::new();
    let mut buf = vec![0u8; 128 * 1024];
    loop {
        let n = file.read(&mut buf).await?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}

pub async fn verify_sha1_file(path: &Path, expected_sha1: &str) -> Result<bool> {
    let actual = compute_sha1_file(path).await?;
    Ok(actual.eq_ignore_ascii_case(expected_sha1))
}
