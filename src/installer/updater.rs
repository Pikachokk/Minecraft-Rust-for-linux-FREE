use anyhow::Result;
use reqwest::Client;
use crate::horizon::release_manager::{fetch_releases, pick_linux_release, SelectedRelease};

pub async fn check_for_horizon_update(
    client: &Client,
    api_url: &str,
    installed_tag: Option<&str>,
    allow_prerelease: bool,
) -> Result<Option<SelectedRelease>> {
    let releases = fetch_releases(client, api_url).await?;
    let Some(candidate) = pick_linux_release(&releases, allow_prerelease) else {
        return Ok(None);
    };
    if installed_tag == Some(candidate.tag.as_str()) {
        Ok(None)
    } else {
        Ok(Some(candidate))
    }
}
