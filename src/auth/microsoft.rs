use anyhow::Result;

/// Official Microsoft OAuth 2.0 device-code flow placeholder structure.
/// Requires an Azure AD application client ID configured before shipping.
/// Never implement license bypasses or store plaintext access tokens on disk.
pub struct DeviceCodeChallenge {
    pub user_code: String,
    pub verification_uri: String,
    pub device_code: String,
    pub interval_secs: u64,
}

pub async fn begin_device_code_auth(_client_id: &str) -> Result<DeviceCodeChallenge> {
    anyhow::bail!("Configure your registered Azure AD client_id to enable live Microsoft sign-in.")
}
