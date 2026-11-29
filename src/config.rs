use std::path::Path;

use anyhow::Context;
use serde::{Deserialize, Serialize};

pub const CONFIG_FILE: &str = "caldavar.toml";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub server_name: String,
    pub bind_address: String,
    pub public_address: String,
    pub http_port: u16,
    pub chat_client_port: u16,
    pub chat_match_server_port: u16,
    pub chat_manager_port: u16,
    pub players_per_team: u8,
    pub game_version: String,
    pub verify_chat_auth_hash: bool,
    pub accounts_file: String,
    pub extra_chat_channels: Vec<String>,
    pub match_server_dir: String,
    pub match_server_instances: u8,
    pub match_server_location: String,
    pub match_server_name: String,
    pub match_server_cdn: String,
    pub match_server_autostart: bool,
    pub match_server_show_windows: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            server_name: "CALDAVAR".into(),
            bind_address: "0.0.0.0".into(),
            public_address: "auto".into(),
            http_port: 5555,
            chat_client_port: 11031,
            chat_match_server_port: 11032,
            chat_manager_port: 11033,
            players_per_team: 5,
            game_version: "4.10.1.0".into(),
            verify_chat_auth_hash: true,
            accounts_file: "data/accounts.json".into(),
            extra_chat_channels: Vec::new(),
            match_server_dir: "HoN Match Server".into(),
            match_server_instances: 1,
            match_server_location: "SEA".into(),
            match_server_name: "CALDAVAR".into(),
            match_server_cdn: "https://cdn.kongor.net/".into(),
            match_server_autostart: true,
            match_server_show_windows: false,
        }
    }
}

impl Config {
    pub fn load_or_create(path: &Path) -> anyhow::Result<Self> {
        if path.exists() {
            let text = std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
            return toml::from_str(&text).with_context(|| format!("parsing {}", path.display()));
        }
        let config = Self::default();
        std::fs::write(path, toml::to_string_pretty(&config)?)
            .with_context(|| format!("writing {}", path.display()))?;
        Ok(config)
    }

    pub fn short_game_version(&self) -> String {
        self.game_version.strip_suffix(".0").unwrap_or(&self.game_version).to_string()
    }
}
