mod client;
mod cloud;
mod guides;
pub mod items;
mod profile;
mod replays;
mod shop;
mod social;
mod stats;
mod server;

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Instant;

use axum::Router;
use axum::body::{Body, Bytes, to_bytes};
use axum::extract::{ConnectInfo, DefaultBodyLimit};
use axum::http::{HeaderMap, StatusCode, Uri, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::any;
use tracing::{debug, info, warn};

use crate::console::console;
use crate::php::PhpArray;
use crate::state::AppState;

const MAX_BODY: usize = 8 * 1024 * 1024;

pub async fn run(state: Arc<AppState>) -> anyhow::Result<()> {
    let address = format!("{}:{}", state.config.bind_address, state.config.http_port);
    let router = Router::new()
        .route("/client_requester.php", any(client::client_requester))
        .route("/store_requester.php", any(client::store_requester))
        .route("/client_require_nickchange.php", any(social::require_nickchange))
        .route("/upload_file.php", any(replays::upload).layer(DefaultBodyLimit::max(replays::MAX_UPLOAD)))
        .route("/replays/{*rest}", any(replays::download))
        .route("/server_requester.php", any(server::server_requester))
        .route("/stats_requester.php", any(server::stats_requester))
        .route("/patcher/patcher.php", any(server::patcher))
        .route("/message/{*rest}", any(mail))
        .route("/announcements/{index}", any(announcement))
        .route("/master/{*rest}", any(master_extras))
        .route("/", any(index))
        .route("/index.php", any(index))
        .route("/health", any(|| async { StatusCode::OK }))
        .fallback(fallback)
        .layer(middleware::from_fn(trace_http))
        .with_state(state);
    let listener = tokio::net::TcpListener::bind(&address).await?;
    info!("master server listening on http://{address}");
    axum::serve(listener, router.into_make_service_with_connect_info::<SocketAddr>()).await?;
    Ok(())
}

async fn trace_http(ConnectInfo(remote): ConnectInfo<SocketAddr>, request: axum::extract::Request, next: Next) -> Response {
    let started = Instant::now();
    let method = request.method().clone();
    let uri = request.uri().clone();
    if uri.path() == "/upload_file.php" || uri.path().starts_with("/replays/") {
        let response = next.run(request).await;
        console().http(
            method.as_str(),
            uri.path(),
            "",
            response.status().as_u16(),
            started.elapsed().as_millis(),
            0,
            &remote.ip().to_canonical().to_string(),
            "",
        );
        return response;
    }
    let (parts, body) = request.into_parts();
    let bytes = to_bytes(body, MAX_BODY).await.unwrap_or_default();
    let function = Request::parse(&uri, &parts.headers, &bytes, remote).function();
    let response = next.run(axum::extract::Request::from_parts(parts, Body::from(bytes))).await;

    if uri.path() == "/health" {
        return response;
    }
    let (response_parts, response_body) = response.into_parts();
    let response_bytes = to_bytes(response_body, usize::MAX).await.unwrap_or_default();
    console().http(
        method.as_str(),
        uri.path(),
        &function,
        response_parts.status.as_u16(),
        started.elapsed().as_millis(),
        response_bytes.len(),
        &remote.ip().to_canonical().to_string(),
        &String::from_utf8_lossy(&response_bytes),
    );
    Response::from_parts(response_parts, Body::from(response_bytes))
}

pub struct Request {
    query: Vec<(String, String)>,
    form: Vec<(String, String)>,
    pub remote_ip: String,
    pub host: Option<String>,
}

impl Request {
    fn parse(uri: &Uri, headers: &HeaderMap, body: &[u8], remote: SocketAddr) -> Self {
        let decode = |bytes: &[u8]| {
            form_urlencoded::parse(bytes).map(|(key, value)| (key.into_owned(), value.into_owned())).collect()
        };
        Self {
            query: decode(uri.query().unwrap_or_default().as_bytes()),
            form: decode(body),
            remote_ip: remote.ip().to_canonical().to_string(),
            host: headers.get(header::HOST).and_then(|value| value.to_str().ok()).map(str::to_string),
        }
    }

    pub fn get(&self, key: &str) -> Option<&str> {
        self.form
            .iter()
            .chain(&self.query)
            .find(|(name, _)| name == key)
            .map(|(_, value)| value.as_str())
    }

    pub fn text(&self, key: &str) -> String {
        self.get(key).unwrap_or_default().to_string()
    }

    pub fn all(&self, key: &str) -> Vec<(&str, &str)> {
        self.form
            .iter()
            .chain(&self.query)
            .filter(|(name, _)| name == key || name.strip_prefix(key).is_some_and(|rest| rest.starts_with('[')))
            .map(|(name, value)| (name.as_str(), value.as_str()))
            .collect()
    }

    pub fn function(&self) -> String {
        self.query
            .iter()
            .chain(&self.form)
            .find(|(name, _)| name == "f")
            .map(|(_, value)| value.clone())
            .unwrap_or_default()
    }
}

pub fn php(body: PhpArray) -> Response {
    php_status(StatusCode::OK, body)
}

pub fn php_status(status: StatusCode, body: PhpArray) -> Response {
    (status, [(header::CONTENT_TYPE, "text/plain; charset=utf-8")], body.serialize()).into_response()
}

pub fn json(value: serde_json::Value) -> Response {
    ([(header::CONTENT_TYPE, "application/json")], value.to_string()).into_response()
}

pub fn empty() -> Response {
    StatusCode::OK.into_response()
}

pub fn text_status(status: StatusCode, message: String) -> Response {
    (status, [(header::CONTENT_TYPE, "text/plain; charset=utf-8")], message).into_response()
}

pub fn unknown_function(endpoint: &str, request: &Request, function: &str) -> Response {
    let keys: Vec<&str> = request.form.iter().map(|(key, _)| key.as_str()).collect();
    warn!("{endpoint}: unhandled f={function:?} (form keys {keys:?}), answering with a stub");
    php(PhpArray::new().set_index(0, true))
}

fn message_fields(message: &crate::store::Message) -> PhpArray {
    PhpArray::new()
        .set("subject", message.subject.clone())
        .set("image", message.image.clone())
        .set("read", message.read)
        .set("expiration", message.expires.unwrap_or_default())
        .set("sent", message.sent)
        .set("crc", message.id.to_string())
        .set("deletable", message.deletable)
}

async fn mail(
    axum::extract::State(state): axum::extract::State<Arc<AppState>>,
    ConnectInfo(remote): ConnectInfo<SocketAddr>,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let request = Request::parse(&uri, &headers, &body, remote);
    let parts: Vec<&str> = uri.path().trim_matches('/').split('/').collect();
    let (action, account_id, id) = match parts.as_slice() {
        ["message", action, account] => (*action, account.parse::<i32>().unwrap_or(-1), -1),
        ["message", action, account, crc] => (*action, account.parse::<i32>().unwrap_or(-1), crc.parse::<i32>().unwrap_or(-1)),
        _ => return php(PhpArray::new().set("success", false).set("message", "Not Found")),
    };
    let cookie = request.text("cookie");
    if state.session(&cookie).map(|session| session.account_id) != Some(account_id) {
        return text_status(StatusCode::UNAUTHORIZED, format!("Unrecognised Cookie \"{cookie}\""));
    }
    let mut store = state.accounts();
    match action {
        "list" => {
            let list = PhpArray::list(store.messages_for(account_id).iter().map(message_fields));
            php(PhpArray::new().set("success", true).set("data", list))
        }
        "get" => match store.read_message(account_id, id) {
            Ok(Some(message)) => {
                let meta = PhpArray::new()
                    .set("subtitle", message.subtitle.clone())
                    .set("bodyTitle", message.body_title.clone())
                    .set("body", message.body.clone())
                    .set("footer", message.footer.clone());
                let detail = message_fields(&message).set("body", message.body.clone()).set("meta", meta);
                php(PhpArray::new().set("success", true).set("data", detail))
            }
            _ => php(PhpArray::new().set("success", false).set("message", "Not Found")),
        },
        "delete" => php(PhpArray::new().set("success", store.delete_message(account_id, id).unwrap_or(false))),
        _ => php(PhpArray::new().set("success", false).set("message", "Not Found")),
    }
}

fn escape_html(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

async fn announcement(
    axum::extract::State(state): axum::extract::State<Arc<AppState>>,
    axum::extract::Path(index): axum::extract::Path<usize>,
) -> Response {
    let Some(entry) = state.accounts().announcements().get(index).cloned() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let title = escape_html(&entry.title);
    let paragraphs: String = entry.body.split("\n").map(|line| format!("<p>{}</p>", escape_html(line))).collect();
    let html = format!(
        "<!DOCTYPE html><html><head><meta charset=\"utf-8\" /><title>{title}</title><style>*{{margin:0;padding:0;box-sizing:border-box}}html,body{{width:100%;height:100%;background:#1a0000;color:#e0c8a0;font-family:Arial,Helvetica,sans-serif}}body{{display:flex;flex-direction:column;align-items:center;justify-content:center;padding:40px;text-align:center}}h1{{font-size:28px;color:#f0d8b0;margin-bottom:24px;text-shadow:1px 1px 3px #000}}p{{font-size:16px;line-height:1.6;max-width:700px;margin-bottom:16px}}</style></head><body><h1>{title}</h1>{paragraphs}</body></html>"
    );
    ([(header::CONTENT_TYPE, "text/html; charset=utf-8")], html).into_response()
}

async fn master_extras(
    axum::extract::State(state): axum::extract::State<Arc<AppState>>,
    ConnectInfo(remote): ConnectInfo<SocketAddr>,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let path = uri.path().trim_end_matches('/');
    let request = Request::parse(&uri, &headers, &body, remote);
    let account = state.session(&request.text("cookie")).and_then(|session| state.account_by_id(session.account_id));
    match (path, account) {
        ("/master/casino", Some(account)) => return php(shop::casino(&account)),
        ("/master/casino", None) => return php(PhpArray::new().set("status_code", 0)),
        ("/master/casino/drop", Some(account)) => return php(shop::casino_drop(&state, &account, &request.text("currency"))),
        ("/master/casino/drop", None) => return php(PhpArray::new().set("status_code", 1)),
        ("/master/casino/viewchest", Some(_)) => {
            let tier = request.text("tier_id").parse().unwrap_or(0);
            let target = request.text("target_index").parse().unwrap_or(1);
            return php(shop::casino_view_chest(tier, target));
        }
        ("/master/casino/viewchest", None) => return php(PhpArray::new().set("status_code", 0)),
        ("/master/ticketexchange", Some(account)) => return php(shop::ticket_exchange(&account)),
        ("/master/ticketexchange/purchase", Some(account)) => {
            return php(shop::ticket_exchange_purchase(&state, &account, request.text("id").parse().unwrap_or(-1)));
        }
        ("/master/ticketexchange" | "/master/ticketexchange/purchase", None) => return php(shop::ticket_exchange_bad_cookie()),
        _ => {}
    }
    if let Some(account) = state.session(&request.text("cookie")).and_then(|session| state.account_by_id(session.account_id)) {
        match path {
            "/master/cloud/set-user-enrollment" => return cloud::enroll(&state, &account, &request),
            "/master/storage/store" => return cloud::store(&state, &account, &request, &headers, &body),
            "/master/storage/status" => return cloud::status(&state, &account),
            "/master/storage/retrieve" => return cloud::retrieve(&state, &account),
            _ => {}
        }
    } else if path.starts_with("/master/cloud") || path.starts_with("/master/storage") {
        return php(PhpArray::new().set("success", false).set("messages", "Invalid Session Cookie"));
    }
    if path.contains("/quest") {
        let error = PhpArray::new().set("quest_status", 0).set("leaderboard_status", 0);
        return php(PhpArray::new().set("error", error));
    }
    debug!("master extras: {path}");
    php(PhpArray::new().set_index(0, true))
}

async fn index(uri: Uri) -> Response {
    let route = uri
        .query()
        .and_then(|query| form_urlencoded::parse(query.as_bytes()).find(|(key, _)| key == "r").map(|(_, value)| value.into_owned()))
        .unwrap_or_default();
    match route.as_str() {
        "api/match/checkuserrole" => json(serde_json::json!({ "error_code": 100, "role": "0" })),
        "api/match/checkmatch" => json(serde_json::json!({
            "error_code": 100,
            "data": { "is_season_match": false, "comment": [], "referee": [] }
        })),
        "" => (StatusCode::OK, "CALDAVAR master server").into_response(),
        _ => json(serde_json::json!({ "error_code": 100 })),
    }
}

async fn fallback(uri: Uri, body: Bytes) -> Response {
    warn!("unhandled HTTP path {uri} ({} bytes)", body.len());
    StatusCode::NOT_FOUND.into_response()
}
