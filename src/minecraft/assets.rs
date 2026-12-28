use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;

use crate::minecraft::manifest::MOJANG_ASSETS_BASE_URL;

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct AssetIndex {
    pub objects: HashMap<String, AssetObject>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct AssetObject {
    pub hash: String,
    pub size: u64,
}

impl AssetObject {
    pub fn prefix(&self) -> &str {
        &self.hash[..2.min(self.hash.len())]
    }

    pub fn download_url(&self) -> String {
        format!("{}{}/{}", MOJANG_ASSETS_BASE_URL, self.prefix(), self.hash)
    }

    pub fn relative_path(&self) -> PathBuf {
        PathBuf::from("objects").join(self.prefix()).join(&self.hash)
    }
}

pub fn parse_asset_index(json: &str) -> Result<AssetIndex> {
    Ok(serde_json::from_str(json)?)
}
