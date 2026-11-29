use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Instant;

use axum::body::Bytes;
use axum::extract::{ConnectInfo, State};
use axum::http::{HeaderMap, StatusCode, Uri};
use axum::response::Response;
use chrono::Utc;
use tracing::{debug, info, warn};

use super::{Request, empty, json, php, php_status, profile, text_status, unknown_function};
use crate::chat::opcodes::server_status;
use crate::chat::world::{GameInfo, Manager, MatchServer};
use crate::crypto::{name_id, new_cookie, sha1_hex};
use crate::match_stats::{MatchRecord, PlayerRecord, Table};
use crate::php::PhpArray;
use crate::state::AppState;
use crate::store::{Account, AccountType};

// s_/server_requester.php `0x180F2B8B0`
// svr_masterServerAuthScript `0x180F2B8E0`
pub async fn server_requester(
    State(state): State<Arc<AppState>>,
    ConnectInfo(remote): ConnectInfo<SocketAddr>,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let request = Request::parse(&uri, &headers, &body, remote);
    let function = request.function();
    debug!("server_requester f={function} from {}", request.remote_ip);

    match function.as_str() {
        "auth" => php_status(
            StatusCode::BAD_REQUEST,
            PhpArray::new().set("auth", "SRP Authentication Is Disabled").set_index(0, false),
        ),
        "new_session" => new_session(&state, &request),
        "replay_auth" => replay_auth(&state, &request),
        "set_online" => set_online(&state, &request),
        "c_conn" => client_connect(&state, &request),
        "accept_key" => {
            let server_id = server_by_session(&state, &request.text("session")).unwrap_or_default();
            php(PhpArray::new().set("server_id", server_id).set("official", 1))
        }
        "start_game" => start_game(&state, &request),
        "aids2cookie" => {
            let mut cookies = PhpArray::new();
            for (_, value) in request.all("aids") {
                if let Ok(account_id) = value.parse::<i32>() {
                    if let Some(cookie) = state.cookie_for_account(account_id) {
                        cookies.insert(account_id.to_string(), cookie);
                    }
                }
            }
            php(PhpArray::new().set("aids2cookie", cookies.clone()).set("aids2gcookie", cookies))
        }
        "get_upgrades" => {
            let account = state.session(&request.text("cookie")).and_then(|session| state.account_by_id(session.account_id));
            let selected = account.as_ref().map(profile::selected_upgrades).unwrap_or_default();
            php(PhpArray::new().set("my_upgrades", profile::upgrades_list()).set("selected_upgrades", selected))
        }
        "get_quickstats" => php(PhpArray::new().set("quickstats", "OK")),
        "set_replay_size" => php(PhpArray::new().set("replay_size_update", "OK")),
        "get_spectator_header" => json(serde_json::json!({
            "target_url": format!("{}/replays/upload", state.web_base_url(request.host.as_deref())),
            "s3_header": { "Content-Type": "application/zip" }
        })),
        "shutdown" => {
            info!("match server session {} shutting down", request.text("session"));
            empty()
        }
        _ => unknown_function("server_requester", &request, &function),
    }
}

fn authenticate_host(state: &AppState, login: &str, password_md5: &str) -> Result<Account, &'static str> {
    let host_name = login.split(':').next().unwrap_or_default();
    let account = state.account_by_name(host_name).ok_or("Unknown Host Account")?;
    if account.account_type != AccountType::ServerHost {
        return Err("Account Is Not A Server Host");
    }
    if !account.check_password_md5(password_md5) {
        return Err("Incorrect Password");
    }
    Ok(account)
}

fn new_session(state: &AppState, request: &Request) -> Response {
    let login = request.text("login");
    let host = match authenticate_host(state, &login, &request.text("pass")) {
        Ok(host) => host,
        Err(reason) => {
            warn!("new_session for {login:?} from {} refused: {reason}", request.remote_ip);
            return text_status(StatusCode::UNAUTHORIZED, reason.into());
        }
    };
    let address = request.get("ip").filter(|ip| !ip.is_empty()).unwrap_or(&request.remote_ip).to_string();
    let port: u16 = request.text("port").parse().unwrap_or(11235);
    let server_id = name_id(&login);
    let cookie = new_cookie();
    let server = MatchServer {
        id: server_id,
        host_account_id: host.id,
        cookie: cookie.clone(),
        address: address.clone(),
        port,
        name: request.text("name"),
        location: request.get("location").filter(|location| !location.is_empty()).unwrap_or("NEWERTH").to_string(),
        status: server_status::UNKNOWN,
        last_status: None,
        chat: None,
        assigned_matchup: None,
        game: Default::default(),
    };
    if let Some(previous) = state.world().servers.insert(server_id, server) {
        if let Some(peer) = previous.chat {
            peer.close();
        }
    }
    info!("match server {login} registered as {server_id} at {address}:{port}");
    php(PhpArray::new()
        .set("session", cookie)
        .set("server_id", server_id)
        .set("chat_address", state.advertised_address(request.host.as_deref()))
        .set("chat_port", state.config.chat_match_server_port)
        .set("leaverthreshold", 0.05))
}

fn replay_auth(state: &AppState, request: &Request) -> Response {
    let login = request.text("login");
    let host = match authenticate_host(state, &login, &request.text("pass")) {
        Ok(host) => host,
        Err(reason) => {
            warn!("replay_auth for {login:?} from {} refused: {reason}", request.remote_ip);
            return text_status(StatusCode::UNAUTHORIZED, reason.into());
        }
    };
    let manager_id = name_id(&host.name);
    let cookie = new_cookie();
    let manager = Manager { cookie: cookie.clone(), chat: None };
    if let Some(previous) = state.world().managers.insert(manager_id, manager) {
        if let Some(peer) = previous.chat {
            peer.close();
        }
    }
    info!("server manager for {} registered as {manager_id}", host.name);
    php(PhpArray::new()
        .set("server_id", manager_id)
        .set("official", 1)
        .set("session", cookie)
        .set("chat_address", state.advertised_address(request.host.as_deref()))
        .set("chat_port", state.config.chat_manager_port)
        .set("cdn_upload_host", state.web_base_url(request.host.as_deref()))
        .set("cdn_upload_target", "upload"))
}

fn server_by_session(state: &AppState, session: &str) -> Option<i32> {
    state.world().servers.values().find(|server| server.cookie == session).map(|server| server.id)
}

fn set_online(state: &AppState, request: &Request) -> Response {
    let session = request.text("session");
    let status: u8 = request.text("c_state").parse().unwrap_or(server_status::UNKNOWN);
    let mut world = state.world();
    match world.servers.values_mut().find(|server| server.cookie == session) {
        Some(server) => {
            if server.status != status {
                debug!("match server {}: c_state {} -> {status}", server.id, server.status);
            }
            server.status = status;
            server.last_status = Some(Instant::now());
        }
        None => debug!("set_online with unknown session from {}", request.remote_ip),
    }
    empty()
}

fn client_connect(state: &AppState, request: &Request) -> Response {
    let cookie = request.text("cookie");
    let Some(session) = state.session(&cookie) else {
        warn!("c_conn with unknown player cookie from {}", request.remote_ip);
        return text_status(StatusCode::UNAUTHORIZED, format!("Unrecognised Cookie \"{cookie}\""));
    };
    let Some(account) = state.account_by_id(session.account_id) else {
        return text_status(StatusCode::UNAUTHORIZED, "Unknown Account".into());
    };
    info!("{} is joining a match server", account.name);
    php(PhpArray::new()
        .set("cookie", cookie.clone())
        .set("account_id", account.id)
        .set("nickname", account.name.clone())
        .set("super_id", account.id)
        .set("account_type", i32::from(account.account_type.code()))
        .set("level", 1)
        .set("infos", PhpArray::list([profile::data_point(&account)]))
        .set("game_cookie", cookie)
        .set("my_upgrades", profile::upgrades_list())
        .set("selected_upgrades", profile::selected_upgrades(&account)))
}

fn start_game(state: &AppState, request: &Request) -> Response {
    let version = request.text("version");
    if !version.is_empty() && version != state.config.game_version {
        warn!("start_game from a {version} match server (expected {})", state.config.game_version);
    }
    let match_id = match state.accounts().allocate_match_id() {
        Ok(id) => id,
        Err(error) => {
            warn!("could not allocate a match ID: {error:#}");
            return text_status(StatusCode::INTERNAL_SERVER_ERROR, "Match ID Unavailable".into());
        }
    };
    info!("match {match_id} starting: map {:?}, name {:?}", request.text("map"), request.text("mname"));
    php(PhpArray::new()
        .set("match_id", match_id)
        .set("match_date", Utc::now().format("%Y-%m-%d %H:%M:%S").to_string())
        .set("is_recommended", false)
        .set("soccer_hero_list", "")
        .set("free_hero_list", "")
        .set("early_access_hero_list", "")
        .set("disabled_hero_list", ""))
}

const MATCH_STATS_SUBMISSION_SALT: &str = "s8c7xaduxAbRanaspUf3kadRachecrac9efeyupr8suwrewecrUphayeweqUmana";

struct MatchSource {
    server_id: i32,
    host: String,
    name: String,
    game: GameInfo,
}

pub async fn stats_requester(
    State(state): State<Arc<AppState>>,
    ConnectInfo(remote): ConnectInfo<SocketAddr>,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let request = Request::parse(&uri, &headers, &body, remote);
    let function = request.function();
    debug!("stats_requester f={function} from {} ({} bytes)", request.remote_ip, body.len());
    match function.as_str() {
        "submit_stats" => submit_stats(&state, &request),
        "resubmit_stats" => resubmit_stats(&state, &request),
        _ => unknown_function("stats_requester", &request, &function),
    }
}

fn submission_response(match_id: Option<i32>) -> PhpArray {
    let mut response = PhpArray::new();
    if let Some(match_id) = match_id {
        response.insert("match_id", match_id);
    }
    for key in ["match_info", "match_summ", "match_stats", "match_history"] {
        response.insert(key, "OK");
    }
    response
}

fn submit_stats(state: &AppState, request: &Request) -> Response {
    let session = request.text("session");
    if session.is_empty() {
        return text_status(StatusCode::BAD_REQUEST, "Missing Value For Form Parameter \"session\"".into());
    }
    let server = state
        .world()
        .servers
        .values()
        .find(|server| server.cookie == session)
        .map(|server| (server.id, server.host_account_id, server.name.clone(), server.game.clone()));
    let Some((server_id, host_account_id, name, game)) = server else {
        warn!("submit_stats with unknown session from {}", request.remote_ip);
        return text_status(StatusCode::UNAUTHORIZED, format!("No Match Server Could Be Found For Session Cookie \"{session}\""));
    };
    let host = state.account_by_id(host_account_id).map(|account| account.name).unwrap_or_default();
    match store_submission(state, request, MatchSource { server_id, host, name, game }) {
        Ok(_) => php(submission_response(None)),
        Err(response) => response,
    }
}

fn resubmit_stats(state: &AppState, request: &Request) -> Response {
    let login = request.text("login");
    let login = login.trim_end_matches(':');
    if login.is_empty() {
        return text_status(StatusCode::BAD_REQUEST, "Missing Value For Form Parameter \"login\"".into());
    }
    let host = match authenticate_host(state, login, &request.text("pass")) {
        Ok(host) => host,
        Err(reason) => {
            warn!("resubmit_stats for {login:?} from {} refused: {reason}", request.remote_ip);
            return text_status(StatusCode::UNAUTHORIZED, reason.into());
        }
    };
    let Some(match_id) = submitted_match_id(request) else {
        return text_status(StatusCode::BAD_REQUEST, "Missing Value For Form Parameter \"match_stats[match_id]\"".into());
    };
    let expected_key = sha1_hex(format!("{match_id}{MATCH_STATS_SUBMISSION_SALT}"));
    if !request.text("resubmission_key").eq_ignore_ascii_case(&expected_key) {
        return text_status(StatusCode::UNAUTHORIZED, "Invalid Match Statistics Resubmission Key".into());
    }
    let Ok(server_id) = request.text("server_id").parse::<i32>() else {
        return text_status(StatusCode::BAD_REQUEST, "Missing Value For Form Parameter \"server_id\"".into());
    };
    let server = state.world().servers.get(&server_id).map(|server| (server.name.clone(), server.game.clone()));
    let (name, game) = server.unwrap_or_else(|| {
        info!("match server {server_id} hosted by {} is offline while match {match_id} is resubmitted", host.name);
        (String::new(), GameInfo::default())
    });
    match store_submission(state, request, MatchSource { server_id, host: host.name, name, game }) {
        Ok(match_id) => php(submission_response(Some(match_id))),
        Err(response) => response,
    }
}

fn bracketed<'a>(name: &'a str, root: &str) -> Option<Vec<&'a str>> {
    let mut rest = name.strip_prefix(root)?;
    let mut parts = Vec::new();
    while !rest.is_empty() {
        let (part, tail) = rest.strip_prefix('[')?.split_once(']')?;
        parts.push(part);
        rest = tail;
    }
    Some(parts)
}

fn submitted_match_id(request: &Request) -> Option<i32> {
    request.get("match_stats[match_id]").and_then(|value| value.trim().parse().ok())
}

fn store_submission(state: &AppState, request: &Request, source: MatchSource) -> Result<i32, Response> {
    let Some(match_id) = submitted_match_id(request) else {
        return Err(text_status(StatusCode::BAD_REQUEST, "Missing Value For Form Parameter \"match_stats[match_id]\"".into()));
    };

    let mut match_fields = BTreeMap::new();
    for (name, value) in request.all("match_stats") {
        if let Some([field]) = bracketed(name, "match_stats").as_deref() {
            match_fields.insert(field.to_string(), value.to_string());
        }
    }
    let mut team_stats: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
    for (name, value) in request.all("team_stats") {
        if let Some([team, field]) = bracketed(name, "team_stats").as_deref() {
            team_stats.entry(team.to_string()).or_default().insert(field.to_string(), value.to_string());
        }
    }
    let mut submitted: BTreeMap<i64, (String, BTreeMap<String, String>)> = BTreeMap::new();
    for (name, value) in request.all("player_stats") {
        if let Some([index, hero, field]) = bracketed(name, "player_stats").as_deref() {
            let Ok(index) = index.parse::<i64>() else { continue };
            let entry = submitted.entry(index).or_insert_with(|| (hero.to_string(), BTreeMap::new()));
            if entry.0 == *hero {
                entry.1.insert(field.to_string(), value.to_string());
            }
        }
    }
    let mut inventories: BTreeMap<i64, BTreeMap<i64, String>> = BTreeMap::new();
    for (name, value) in request.all("inventory") {
        if let Some([index, slot]) = bracketed(name, "inventory").as_deref() {
            if let (Ok(index), Ok(slot)) = (index.parse::<i64>(), slot.parse::<i64>()) {
                inventories.entry(index).or_default().insert(slot, value.to_string());
            }
        }
    }

    let players: Vec<PlayerRecord> = {
        let store = state.accounts();
        submitted
            .into_iter()
            .filter_map(|(index, (hero, mut stats))| {
                let submitted_name = stats.get("nickname").cloned().unwrap_or_default();
                let name = submitted_name.rsplit(']').next().unwrap_or(&submitted_name);
                let Some(account) = store.by_name(name) else {
                    warn!("match {match_id}: no account named {submitted_name:?}, skipping its statistics");
                    return None;
                };
                if stats.get("hero_id").is_some_and(|id| id.trim() == u32::MAX.to_string()) {
                    stats.insert("hero_id".into(), "0".into());
                }
                let clan = store.clan_of(account);
                Some(PlayerRecord {
                    account_id: account.id,
                    nickname: account.name.clone(),
                    clan_id: clan.map(|clan| clan.id).unwrap_or_default(),
                    clan_tag: clan.map(|clan| clan.tag.clone()).unwrap_or_default(),
                    hero,
                    stats,
                    inventory: inventories.remove(&index).map(|slots| slots.into_values().collect()).unwrap_or_default(),
                    mastery: None,
                })
            })
            .collect()
    };

    let map = match_fields.get("map").cloned().unwrap_or_default();
    let ranked = players.iter().any(|player| player.int("amm_team_count") == 1);
    let table = Table::resolve(source.game.arranged_match_type, source.game.flags, &map, ranked);
    let team_size = i32::from(source.game.team_size);
    let record = MatchRecord {
        match_id,
        server_id: match_fields.get("server_id").and_then(|id| id.trim().parse().ok()).unwrap_or(source.server_id),
        host: source.host,
        recorded: Utc::now().timestamp(),
        table,
        arranged_match_type: source.game.arranged_match_type,
        server_flags: source.game.flags,
        server_name: source.name,
        match_name: source.game.game_name,
        max_players: if team_size > 0 { team_size * 2 } else { players.len() as i32 },
        game_mode: match_fields.get("gamemode").cloned().unwrap_or_default(),
        time_played: match_fields.get("time_played").and_then(|secs| secs.trim().parse().ok()).unwrap_or_default(),
        winning_team: MatchRecord::winning_team_of(&players),
        map,
        stats: match_fields,
        team_stats,
        players,
    };
    let player_count = record.players.len();
    info!("match {match_id} statistics: {table:?} on {:?}, {player_count} players, winner team {}", record.map, record.winning_team);
    let recorded = state.match_stats().record(record);
    match recorded {
        Ok(rewards) => {
            debug!("match {match_id}: {} player records stored", rewards.len());
            for (account_id, reward) in rewards {
                reward.grant(state, account_id);
                crate::chat::wordle::grant_attempt(state, account_id);
            }
            Ok(match_id)
        }
        Err(error) => {
            warn!("could not save statistics for match {match_id}: {error:#}");
            Err(text_status(StatusCode::INTERNAL_SERVER_ERROR, "Match Statistics Could Not Be Saved".into()))
        }
    }
}

pub async fn patcher(
    State(state): State<Arc<AppState>>,
    ConnectInfo(remote): ConnectInfo<SocketAddr>,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let request = Request::parse(&uri, &headers, &body, remote);
    let os = request.get("os").unwrap_or("wac").to_string();
    let arch = request.get("arch").unwrap_or("x86_64").to_string();
    debug!("patcher: os {os}, arch {arch}, current {:?}", request.text("current_version"));
    let (checksum, size) = match os.as_str() {
        "lac" => ("3977f63f62954e06038c34572a00656a8cb7e311", "6122296"),
        "mac" => ("ce18408b94a14a968736bb39213daac9a09e4026", "3933009"),
        "was-crIac6LASwoafrl8FrOa" => ("37fc03fc781925e00ae633f8855f3bbd2996c5e7", "1507915"),
        "las-crIac6LASwoafrl8FrOa" => ("8ba887c3de95b0b0d33b461bdb4721f29ace952e", "2705984"),
        _ => ("33b5151fca1704aff892cf76e41f3986634d38bb", "3628533"),
    };
    let short_version = state.config.short_game_version();
    let patch_url = format!("{}/patch", state.web_base_url(request.host.as_deref()));
    let latest = PhpArray::new()
        .set("version", short_version.clone())
        .set("latest_version", short_version)
        .set("os", os)
        .set("arch", arch)
        .set("url", patch_url.clone())
        .set("url2", patch_url)
        .set("latest_manifest_checksum", checksum)
        .set("latest_manifest_size", size);
    php(PhpArray::new()
        .set_index(0, latest)
        .set("version", state.config.game_version.clone())
        .set("current_version", state.config.game_version.clone())
        .set("current_manifest_checksum", checksum)
        .set("current_manifest_size", size))
}
