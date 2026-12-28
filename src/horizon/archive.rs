use anyhow::{Context, Result};
use flate2::read::GzDecoder;
use std::fs::File;
use std::path::{Component, Path, PathBuf};
use tar::Archive;

fn find_client_dir(root: &Path, depth: usize) -> Option<PathBuf> {
    if depth == 0 || !root.is_dir() {
        return None;
    }
    if root.join("horizon-client").exists() && root.join("horizon-prepare").exists() {
        return Some(root.to_path_buf());
    }
    if root.join("horizon-client").exists() {
        return Some(root.to_path_buf());
    }
    let entries = std::fs::read_dir(root).ok()?;
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_dir() {
            if let Some(found) = find_client_dir(&p, depth - 1) {
                return Some(found);
            }
        }
    }
    None
}

fn ensure_executables(dir: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        for bin in ["horizon-client", "horizon-prepare"] {
            let p = dir.join(bin);
            if p.is_file() {
                if let Ok(meta) = std::fs::metadata(&p) {
                    let mut perms = meta.permissions();
                    perms.set_mode(perms.mode() | 0o755);
                    let _ = std::fs::set_permissions(&p, perms);
                }
            }
        }
    }
    let _ = dir;
}

/// If a release tarball unpacked into a wrapper folder (e.g. horizon-linux-x86_64/horizon-client),
/// move all files from that inner folder straight into dest_dir so binaries sit at top level.
pub fn flatten_release_dir(dest_dir: &Path) -> Result<()> {
    if !dest_dir.is_dir() {
        return Ok(());
    }
    if dest_dir.join("horizon-client").exists() && dest_dir.join("horizon-prepare").exists() {
        ensure_executables(dest_dir);
        return Ok(());
    }
    let Some(nested_root) = find_client_dir(dest_dir, 4) else {
        return Ok(());
    };
    if nested_root == dest_dir {
        ensure_executables(dest_dir);
        return Ok(());
    }

    tracing::info!(
        from = %nested_root.display(),
        to = %dest_dir.display(),
        "Flattening nested release archive directory"
    );

    let items: Vec<_> = std::fs::read_dir(&nested_root)?
        .filter_map(|e| e.ok())
        .collect();
    for entry in items {
        let src = entry.path();
        let name = entry.file_name();
        let dst = dest_dir.join(&name);
        if dst.exists() {
            continue;
        }
        std::fs::rename(&src, &dst)
            .with_context(|| format!("Failed to move {} -> {}", src.display(), dst.display()))?;
    }

    // Clean up empty wrapper directories walking up to dest_dir
    let mut cur = Some(nested_root.as_path());
    while let Some(dir) = cur {
        if dir == dest_dir {
            break;
        }
        let _ = std::fs::remove_dir(dir);
        cur = dir.parent();
    }

    ensure_executables(dest_dir);
    Ok(())
}

/// Safely extracts a .tar.gz archive into a versioned release directory,
/// guarding against path traversal (Zip Slip), preserving executable permissions,
/// and automatically flattening any top-level wrapper folder.
pub fn extract_tar_gz_safe(archive_path: &Path, dest_dir: &Path) -> Result<()> {
    std::fs::create_dir_all(dest_dir)?;
    let file = File::open(archive_path)
        .with_context(|| format!("Cannot open archive {}", archive_path.display()))?;
    let decoder = GzDecoder::new(file);
    let mut archive = Archive::new(decoder);

    for entry in archive.entries()? {
        let mut entry = entry?;
        let rel_path = entry.path()?.to_path_buf();

        // Skip "." root entries
        if rel_path.as_os_str().is_empty() || rel_path == Path::new(".") {
            continue;
        }

        // Reject absolute paths or parent directory escapes
        if rel_path
            .components()
            .any(|c| matches!(c, Component::ParentDir | Component::RootDir | Component::Prefix(_)))
        {
            anyhow::bail!("Refusing unsafe archive entry path: {}", rel_path.display());
        }

        let target: PathBuf = dest_dir.join(&rel_path);
        if entry.header().entry_type().is_dir() {
            std::fs::create_dir_all(&target)?;
            continue;
        }
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)?;
        }
        entry.unpack(&target)?;
    }

    flatten_release_dir(dest_dir)?;
    Ok(())
}
