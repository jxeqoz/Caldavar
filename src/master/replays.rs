use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, Method, StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use tracing::{info, warn};

use super::{Request, php};
use crate::php::PhpArray;
use crate::state::AppState;
use crate::store::AccountType;

pub const MAX_UPLOAD: usize = 512 * 1024 * 1024;
const DOWNLOADS_PER_HOUR: usize = 25;

static DOWNLOADS: LazyLock<Mutex<HashMap<i32, Vec<Instant>>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

fn directory(state: &AppState) -> PathBuf {
    std::path::Path::new(&state.config.accounts_file).with_file_name("replays")
}

pub fn upload_request(state: &AppState, request: &Request) -> Response {
    let target = format!("{}:{}/upload_file.php", state.advertised_address(request.host.as_deref()), state.config.http_port);
    let header = PhpArray::new().set("Key", "").set("Value", "");
    php(PhpArray::new()
        .set("match_id", request.text("match_id"))
        .set("file_extension", request.text("file_extension"))
        .set("TargetURL", target)
        .set("headers", PhpArray::list([header])))
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    haystack.windows(needle.len()).position(|window| window == needle)
}

fn boundary(headers: &HeaderMap, body: &[u8]) -> Option<Vec<u8>> {
    let declared = headers
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(';').find_map(|part| part.trim().strip_prefix("boundary=")))
        .map(|value| value.trim_matches('"').as_bytes().to_vec());
    declared.or_else(|| {
        let line = &body[..find(body, b"\r\n")?];
        line.strip_prefix(b"--").map(<[u8]>::to_vec)
    })
}

fn file_name(part_headers: &str) -> Option<String> {
    let lower = part_headers.to_ascii_lowercase();
    let start = lower.find("filename=")? + "filename=".len();
    let rest = &part_headers[start..];
    let value = match rest.strip_prefix('"') {
        Some(quoted) => &quoted[..quoted.find('"')?],
        None => rest.split([';', '\r', '\n']).next()?.trim(),
    };
    Some(value.to_string())
}

fn file_part<'a>(headers: &HeaderMap, body: &'a [u8]) -> Option<(String, &'a [u8])> {
    let delimiter = [b"--".as_slice(), &boundary(headers, body)?].concat();
    let closing = [b"\r\n".as_slice(), &delimiter].concat();
    let mut rest = body;
    loop {
        rest = &rest[find(rest, &delimiter)? + delimiter.len()..];
        if rest.starts_with(b"--") {
            return None;
        }
        let header_end = find(rest, b"\r\n\r\n")?;
        let part_headers = String::from_utf8_lossy(&rest[..header_end]).into_owned();
        let content = &rest[header_end + 4..];
        let end = find(content, &closing).unwrap_or(content.len());
        if let Some(name) = file_name(&part_headers) {
            return Some((name, &content[..end]));
        }
        rest = &content[end..];
    }
}

fn match_id_of(file_name: &str) -> Option<i32> {
    let (stem, extension) = file_name.strip_prefix('M')?.split_once('.')?;
    if extension.is_empty() || !extension.chars().all(|character| character.is_ascii_alphanumeric()) {
        return None;
    }
    stem.parse().ok()
}

pub async fn upload(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let Some((name, content)) = file_part(&headers, &body) else {
        return (StatusCode::BAD_REQUEST, "No files data in the request.").into_response();
    };
    let name = name.rsplit(['/', '\\']).next().unwrap_or_default().to_string();
    let Some(match_id) = match_id_of(&name) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    if state.match_stats().match_record(match_id).is_none() {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let folder = directory(&state);
    let saved = std::fs::create_dir_all(&folder).and_then(|_| std::fs::write(folder.join(&name), content));
    match saved {
        Ok(()) => {
            info!("stored {name} ({} bytes)", content.len());
            if name.ends_with(".honreplay") {
                if let Err(error) = state.match_stats().set_file_size(match_id, content.len() as i64) {
                    warn!("could not record the replay size of match {match_id}: {error:#}");
                }
            }
        }
        Err(error) => warn!("could not store {name}: {error}"),
    }
    StatusCode::NO_CONTENT.into_response()
}

fn allowed(state: &AppState, cookie: &str) -> bool {
    let Some(account) = state.session(cookie).and_then(|session| state.account_by_id(session.account_id)) else {
        return false;
    };
    if account.account_type == AccountType::Staff {
        return true;
    }
    let now = Instant::now();
    let mut downloads = DOWNLOADS.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let history = downloads.entry(account.id).or_default();
    if history.len() < DOWNLOADS_PER_HOUR {
        history.push(now);
        return true;
    }
    if history.first().is_some_and(|first| now.duration_since(*first) > Duration::from_secs(3_600)) {
        history.remove(0);
        history.push(now);
        return true;
    }
    false
}

pub async fn download(
    State(state): State<Arc<AppState>>,
    method: Method,
    uri: Uri,
) -> Response {
    let parts: Vec<&str> = uri.path().trim_matches('/').split('/').collect();
    let (cookie, name) = match parts.as_slice() {
        ["replays", cookie, name] => (*cookie, *name),
        ["replays", name] => ("", *name),
        _ => return StatusCode::NOT_FOUND.into_response(),
    };
    if match_id_of(name).is_none() {
        return StatusCode::NOT_FOUND.into_response();
    }
    let cookie = if cookie.is_empty() {
        uri.query()
            .and_then(|query| form_urlencoded::parse(query.as_bytes()).find(|(key, _)| key == "cookie").map(|(_, value)| value.into_owned()))
            .unwrap_or_default()
    } else {
        cookie.to_string()
    };
    let path = directory(&state).join(name);
    let Ok(metadata) = std::fs::metadata(&path) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    if method == Method::HEAD {
        return ([(header::CONTENT_LENGTH, metadata.len().to_string())], StatusCode::OK).into_response();
    }
    if !allowed(&state, &cookie) {
        return StatusCode::NOT_FOUND.into_response();
    }
    match std::fs::read(&path) {
        Ok(content) => ([(header::CONTENT_TYPE, "application/octet-stream")], content).into_response(),
        Err(_) => StatusCode::NOT_FOUND.into_response(),
    }
}
