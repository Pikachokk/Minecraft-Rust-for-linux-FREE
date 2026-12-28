use serde::{Deserialize, Serialize};

/// Official Minecraft session JSON handed to `horizon-client --session-stdin`.
/// Tokens must NEVER be written to config files or passed in command-line argv.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GameSession {
    pub name: String,
    pub uuid: String,
    pub access_token: String,
    pub user_type: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub xuid: Option<String>,
}
