use anyhow::Result;
use std::path::Path;

/// Preserves previous verified releases so updates never break user worlds or rollbacks.
pub fn rollback_active_version(config_active: &mut String, previous_tag: &str, releases_dir: &Path) -> Result<()> {
    let target = releases_dir.join(previous_tag);
    crate::horizon::release_manager::verify_release_layout(&target)?;
    *config_active = previous_tag.to_string();
    Ok(())
}
