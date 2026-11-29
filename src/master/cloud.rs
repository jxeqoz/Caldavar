use std::path::{Path, PathBuf};

use axum::http::{HeaderMap, header};
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use tracing::{info, warn};

use super::{Request, php};
use crate::php::PhpArray;
use crate::state::AppState;
use crate::store::Account;

const MAX_ARCHIVE: usize = 4 * 1024 * 1024;

#[derive(Default, Serialize, Deserialize)]
pub struct Settings {
    pub use_cloud: bool,
    pub autoupload: bool,
    pub file_modify_time: Option<String>,
}

fn folder(state: &AppState) -> PathBuf {
    Path::new(&state.config.accounts_file).parent().unwrap_or(Path::new(".")).join("cloud")
}

pub fn load(state: &AppState, account_id: i32) -> Settings {
    std::fs::read_to_string(folder(state).join(format!("{account_id}.json")))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

fn save(state: &AppState, account_id: i32, settings: &Settings) -> anyhow::Result<()> {
    let folder = folder(state);
    std::fs::create_dir_all(&folder)?;
    std::fs::write(folder.join(format!("{account_id}.json")), serde_json::to_string_pretty(settings)?)?;
    Ok(())
}

pub fn info(account_id: i32, settings: &Settings) -> PhpArray {
    PhpArray::new()
        .set("account_id", account_id.to_string())
        .set("use_cloud", if settings.use_cloud { "1" } else { "0" })
        .set("cloud_autoupload", if settings.autoupload { "1" } else { "0" })
        .set("file_modify_time", settings.file_modify_time.clone())
}

fn flag(value: &str) -> bool {
    matches!(value.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes" | "on")
}

fn failure(message: &str) -> Response {
    php(PhpArray::new().set("success", false).set("messages", message))
}

pub fn enroll(state: &AppState, account: &Account, request: &Request) -> Response {
    let mut settings = load(state, account.id);
    settings.use_cloud = flag(&request.text("enroll"));
    settings.autoupload = flag(&request.text("cloud_autoupload"));
    if let Err(error) = save(state, account.id, &settings) {
        warn!("could not save cloud settings for {}: {error:#}", account.name);
    }
    php(PhpArray::new().set("success", true).set("data", info(account.id, &settings)))
}

pub fn status(state: &AppState, account: &Account) -> Response {
    let settings = load(state, account.id);
    php(PhpArray::new()
        .set("success", true)
        .set("data", PhpArray::new().set("cloud_storage_info", info(account.id, &settings)))
        .set("messages", ""))
}

struct Part<'a> {
    name: String,
    data: &'a [u8],
}

fn find(haystack: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    haystack.get(from..)?.windows(needle.len()).position(|window| window == needle).map(|index| index + from)
}

fn multipart<'a>(headers: &HeaderMap, body: &'a [u8]) -> Vec<Part<'a>> {
    let Some(boundary) = headers
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(';').find_map(|piece| piece.trim().strip_prefix("boundary=")))
        .map(|boundary| format!("--{}", boundary.trim_matches('"')))
    else {
        return Vec::new();
    };
    let delimiter = boundary.as_bytes();
    let mut parts = Vec::new();
    let mut cursor = match find(body, delimiter, 0) {
        Some(start) => start + delimiter.len(),
        None => return parts,
    };
    while let Some(next) = find(body, delimiter, cursor) {
        let section = &body[cursor..next];
        cursor = next + delimiter.len();
        let section = section.strip_prefix(b"\r\n").unwrap_or(section);
        let Some(split) = find(section, b"\r\n\r\n", 0) else { continue };
        let head = String::from_utf8_lossy(&section[..split]);
        let data = &section[split + 4..];
        let data = data.strip_suffix(b"\r\n").unwrap_or(data);
        let name = head
            .split(';')
            .find_map(|piece| piece.trim().strip_prefix("name="))
            .map(|name| name.trim_matches('"').to_string())
            .unwrap_or_default();
        parts.push(Part { name, data });
    }
    parts
}

pub fn store(state: &AppState, account: &Account, request: &Request, headers: &HeaderMap, body: &[u8]) -> Response {
    let parts = multipart(headers, body);
    let Some(archive) = parts.iter().find(|part| part.name == "cloud.zip") else {
        return failure("No File Payload Was Received");
    };
    if archive.data.is_empty() || archive.data.len() > MAX_ARCHIVE {
        return failure("The Configuration Archive Is Empty Or Too Large");
    }
    let modified = parts
        .iter()
        .find(|part| part.name == "file_modify_time")
        .map(|part| String::from_utf8_lossy(part.data).into_owned())
        .or_else(|| request.get("file_modify_time").map(str::to_string));
    let folder = folder(state);
    let written = std::fs::create_dir_all(&folder).and_then(|_| std::fs::write(folder.join(format!("{}.zip", account.id)), archive.data));
    if let Err(error) = written {
        warn!("could not store the configuration backup of {}: {error}", account.name);
        return failure("The Configuration Archive Could Not Be Stored");
    }
    let mut settings = load(state, account.id);
    settings.file_modify_time = modified;
    if let Err(error) = save(state, account.id, &settings) {
        warn!("could not save cloud settings for {}: {error:#}", account.name);
    }
    info!("stored a {}-byte configuration backup for {}", archive.data.len(), account.name);
    php(PhpArray::new().set("success", true).set("messages", ""))
}

pub fn retrieve(state: &AppState, account: &Account) -> Response {
    match std::fs::read(folder(state).join(format!("{}.zip", account.id))) {
        Ok(bytes) => ([(header::CONTENT_TYPE, "application/octet-stream")], bytes).into_response(),
        Err(_) => failure("No Configuration Backup Exists For This Account"),
    }
}
