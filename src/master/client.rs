use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Instant;

use axum::body::Bytes;
use axum::extract::{ConnectInfo, State};
use axum::http::{HeaderMap, StatusCode, Uri};
use axum::response::Response;
use chrono::Utc;
use tracing::{debug, info};

use super::{guides, items, shop, social, stats};
use super::profile::{self, LoginDetails};
use super::{Request, empty, json, php, php_status, text_status, unknown_function};
use crate::chat::opcodes;
use crate::chat::packet::PacketWriter;
use crate::chat::world::MAX_CHANNELS_PER_CLIENT;
use crate::crypto::{CHAT_SALT, chat_auth_hash, new_cookie, sha1_hex};
use crate::php::PhpArray;
use crate::srp::Challenge;
use crate::state::{AppState, PENDING_LOGIN_TTL, PendingLogin, Session};
use crate::store::{Account, AccountType, ClanTier};

pub async fn store_requester(
    State(state): State<Arc<AppState>>,
    ConnectInfo(remote): ConnectInfo<SocketAddr>,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let request = Request::parse(&uri, &headers, &body, remote);
    let Some(account) = state.session(&request.text("cookie")).and_then(|session| state.account_by_id(session.account_id))
    else {
        return php(PhpArray::new().set("popupCode", 1).set("errorCode", 1).set("responseCode", 0));
    };
    let host_time = request.get("hostTime").or_else(|| request.get("hosttime")).unwrap_or_default().to_string();
    match request.text("request_code").as_str() {
        "1" => {
            let category = request.text("category_id").parse().unwrap_or(1);
            let page = request.text("page").parse().unwrap_or(1);
            php(items::store_listing(&account, category, page, &host_time))
        }
        "4" => {
            let category = request.text("category_id").parse().unwrap_or(1);
            let page = request.text("page").parse().unwrap_or(1);
            let exists = request.text("product_id").parse().ok().and_then(items::by_id).is_some();
            let (popup, error) = shop::purchase_failed(exists);
            php(items::store_listing(&account, category, page, &host_time).set("popupCode", popup).set("errorCode", error))
        }
        "10" => php(shop::redeem(&state, &account, &request.text("code"), &host_time)),
        "2" => php(items::vault(&account, &host_time)),
        "8" => php(
            PhpArray::new()
                .set("popupCode", 1)
                .set("errorCode", 33)
                .set("responseCode", 8)
                .set("totalPoints", account.gold_coins)
                .set("totalMMPoints", account.silver_coins),
        ),
        "7" => php(
            PhpArray::new()
                .set("selectedUpgrades", items::selected_ids(&account))
                .set("responseCode", 7)
                .set("popupCode", -1)
                .set("requestHostTime", host_time),
        ),
        code => {
            debug!("store request {code} from {}: nothing to sell, everything is owned", account.name);
            php(PhpArray::new().set("popupCode", -1).set("errorCode", 0))
        }
    }
}

// CHTTPManager::SpawnRequest `0x1808EC910`
// CHost::GetMasterServerIP `0x1808C2F70`
pub async fn client_requester(
    State(state): State<Arc<AppState>>,
    ConnectInfo(remote): ConnectInfo<SocketAddr>,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let request = Request::parse(&uri, &headers, &body, remote);
    let function = request.function();
    debug!("client_requester f={function} from {}", request.remote_ip);

    match function.as_str() {
        "pre_auth" => return pre_auth(&state, &request),
        "srpAuth" => return srp_auth(&state, &request),
        // login_useSRP `0x180F2C840`
        "auth" => {
            return login_failure(
                StatusCode::BAD_REQUEST,
                "SRP Authentication Is Disabled: Run \"SetSave login_useSRP true\" In The Console (CTRL+F8)",
            );
        }
        // ChatCheckClanName `0x18070D860`
        // HandleClanNameCheck `0x1806D9ED0`
        "clan_nameCheck" => {
            let name = request.text("name").trim().to_string();
            let tag = request.text("tag").trim().to_string();
            let store = state.accounts();
            let name_valid = (1..=32).contains(&name.chars().count()) && name.chars().all(|c| c.is_ascii_alphanumeric() || c == ' ');
            let tag_valid = (1..=4).contains(&tag.chars().count()) && tag.chars().all(|c| c.is_ascii_alphanumeric());
            let name_error = if !name_valid {
                "Invalid clan name format. 1-32 alphanum or spaces chars."
            } else if store.clan_name_taken(&name) {
                "Clan name already taken."
            } else {
                ""
            };
            let tag_error = if !tag_valid {
                "Invalid clan tag format. 1-4 alphanum chars."
            } else if store.clan_tag_taken(&tag) {
                "Clan tag already taken."
            } else {
                ""
            };
            if name_error.is_empty() && tag_error.is_empty() {
                return php(PhpArray::new().set("clan_check", "OK"));
            }
            return php(PhpArray::new().set("clan_check", "FAIL").set("clan_name", name_error).set("clan_tag", tag_error));
        }
        // ChatAutoCompleteNick `0x18070A820`
        // HandleAutoCompleteNicks `0x1806D5BD0`
        "autocompleteNicks" => {
            let prefix = crate::chat::world::strip_clan_tag(&request.text("nickname")).to_lowercase();
            let store = state.accounts();
            let nicks: Vec<String> = store
                .accounts()
                .iter()
                .filter(|candidate| candidate.account_type != AccountType::ServerHost && candidate.account_type != AccountType::Disabled)
                .filter(|candidate| !prefix.is_empty() && candidate.name.to_lowercase().starts_with(&prefix))
                .take(20)
                .map(|candidate| store.name_with_tag(candidate))
                .collect();
            return php(PhpArray::new().set("nicks", PhpArray::list(nicks)));
        }
        // HandleNewClanMember `0x1806AD070`
        "clan_list" => {
            let store = state.accounts();
            return match request.text("clan_id").parse().ok().and_then(|clan_id| store.clan(clan_id)) {
                Some(clan) => php(PhpArray::new().set("clan_roster", profile::clan_roster(&store, clan))),
                None => php(PhpArray::new().set("error", "No Clan Found")),
            };
        }
        "grab_last_matches_from_nick" => {
            return php(stats::last_matches(&state, &request.text("nickname"), &request.text("hosttime")));
        }
        "nick2id" => return social::nick2id(&state, &request),
        _ => {}
    }

    let cookie = request.text("cookie");
    let Some(session) = state.session(&cookie) else {
        return text_status(StatusCode::UNAUTHORIZED, format!("Unrecognised Cookie \"{cookie}\""));
    };
    let Some(account) = state.account_by_id(session.account_id) else {
        return text_status(StatusCode::UNAUTHORIZED, "Unknown Account".into());
    };
    let account_id = account.id;
    let success = |body: PhpArray| php(body.set("vested_threshold", 5).set_index(0, true));

    match function.as_str() {
        "logout" => {
            state.remove_session(&cookie);
            if let Some(client) = state.world().clients.get(&account_id) {
                client.peer.send(PacketWriter::new(opcodes::LOGOUT).u8(1).finish());
                client.peer.close();
            }
            info!("{} logged out", account.name);
            success(PhpArray::new().set("client_disco", "OK"))
        }
        "server_list" => server_list(&state, &request, &cookie),
        "get_upgrades" => {
            let mut field_stats = PhpArray::new();
            field_stats.insert_index(account_id.into(), profile::field_stats(&account));
            success(
                PhpArray::new()
                    .set("field_stats", field_stats)
                    .set("my_upgrades", profile::upgrades_list())
                    .set("my_upgrades_info", profile::upgrades_info())
                    .set("selected_upgrades", profile::selected_upgrades(&account))
                    .set("points", account.gold_coins)
                    .set("mmpoints", account.silver_coins)
                    .set("game_tokens", 100)
                    .set("standing", 3)
                    .set("season_level", 100)
                    .set("creep_level", 0)
                    .set("timestamp", Utc::now().timestamp()),
            )
        }
        "get_initStats" => {
            let mut infos = PhpArray::new();
            infos.insert_index(account_id.into(), profile::field_stats(&account));
            php(PhpArray::new().set("infos", infos))
        }
        "get_products" => php(items::products()),
        "get_daily_special" => json(shop::daily_special()),
        "get_bundle_contents" => json(items::bundle_contents(request.text("bundle_id").parse().unwrap_or(-1))),
        "client_events_info" => json(serde_json::json!({
            "success": true, "data": {}, "errors": "", "vested_threshold": 5, "0": true
        })),
        "get_special_messages" => {
            let date = Utc::now().format("%Y-%m-%d").to_string();
            let base = state.web_base_url(request.host.as_deref());
            let titles: Vec<String> = state.accounts().announcements().iter().map(|entry| entry.title.clone()).collect();
            let messages = PhpArray::list(titles.into_iter().enumerate().map(|(index, title)| {
                PhpArray::new()
                    .set("message_id", index as i64 + 1)
                    .set("title", title)
                    .set("url", format!("{base}/announcements/{index}"))
                    .set("start_time", date.clone())
                    .set("end_time", "")
                    .set("left_secs", 0)
            }));
            php(PhpArray::new().set("date", date).set("messages", messages).set("vested_threshold", 5))
        }
        "claim_season_rewards" => php(PhpArray::new().set("vested_threshold", 5)),
        "show_simple_stats" => php(stats::simple_stats(&state, &target_account(&state, &request, &account))),
        "show_stats" => {
            let target = target_account(&state, &request, &account);
            php(stats::show_stats(&state, &target, &request.text("table"), request.text("is_casual") == "1"))
        }
        "get_hero_stats" => {
            let target = target_account(&state, &request, &account);
            php(stats::hero_stats(&state, &target, &request.text("hero")))
        }
        "get_campaign_hero_stats" => {
            let target = target_account(&state, &request, &account);
            php(stats::campaign_hero_stats(&state, &target, &request.text("hero_name"), request.text("is_casual") == "1"))
        }
        "get_account_all_hero_stats" => php(stats::all_hero_stats(&state, &account)),
        "get_hero_usage_list" => php(stats::hero_usage(&state, &request.text("sort"))),
        "get_match_stats" => {
            let Ok(match_id) = request.text("match_id").trim().parse::<i32>() else {
                return text_status(StatusCode::BAD_REQUEST, "Missing Value For Form Parameter \"match_id\"".into());
            };
            let file_host = state.web_base_url(request.host.as_deref()).trim_start_matches("http://").to_string();
            match stats::match_stats(&state, &account, match_id, &file_host, &cookie) {
                Some(body) => php(body),
                None => text_status(StatusCode::NOT_FOUND, "Match Stats Not Found".into()),
            }
        }
        "get_guide_list_filtered" => php(guides::list(&state, &account, &request.text("hero"), &request.text("hosttime"))),
        "get_guide" => php(guides::detail(&state, &account, &request.text("gid"), &request.text("hosttime"))),
        "guide_vote" => {
            let up = request.text("v").trim() == "1";
            php(guides::vote(&state, &account, &request.text("gid"), up, &request.text("hosttime")))
        }
        "guide_default_set" | "guide_default_remove" => {
            let chosen = function == "guide_default_set";
            php(guides::set_default(&state, &account, &request.text("gid"), chosen, &request.text("hosttime")))
        }
        "guide_favorite_set" | "guide_favorite_remove" => {
            let chosen = function == "guide_favorite_set";
            php(guides::set_favorite(&state, &account, &request.text("gid"), chosen, &request.text("hosttime")))
        }
        "new_ignored" => social::add_ignored(&state, &account, &request),
        "remove_ignored" => social::remove_ignored(&state, &account, &request),
        "change_buddy_group" => social::change_buddy_group(&state, &account, &request),
        "reset_stats" => {
            let flag = |key: &str| request.text(key).trim() == "1";
            json(stats::reset_stats(&state, &account, flag, request.text("password").trim()))
        }
        "get_account_mastery" => php(stats::account_mastery(&state, &account)),
        "take_mastery_reward" => php(stats::take_mastery_reward(&state, &account, &request.text("level"))),
        "boost_match_mastery" => {
            php(stats::boost_match_mastery(&state, &account, &request.text("match_id"), &request.text("is_super_boost")))
        }
        "get_seasons" => success(PhpArray::new().set("all_seasons", "666,0|666,1")),
        "match_history_overview" => {
            let target = target_account(&state, &request, &account);
            let limit = request.text("num").trim().parse::<usize>().unwrap_or(100);
            php(stats::match_history(&state, &target, limit))
        }
        "get_player_award_summ" => php(stats::award_summary(&state, &target_account(&state, &request, &account))),
        "selected_upgrades" => {
            let selection = items::normalise_selection(request.all("selected_upgrades").into_iter().map(|(_, code)| code));
            info!("{} equipped {selection:?}", account.name);
            if let Err(error) = state.accounts().set_selected_upgrades(account_id, selection) {
                tracing::warn!("could not save selected upgrades: {error:#}");
            }
            empty()
        }
        "delete_notification" => {
            if let Ok(notification_id) = request.text("notify_id").parse() {
                if let Err(error) = state.accounts().remove_friend_request_by_notification(account_id, notification_id) {
                    tracing::warn!("could not delete notification: {error:#}");
                }
            }
            php(PhpArray::new()
                .set("notify_id", request.get("notify_id").unwrap_or("0"))
                .set("internal_id", request.get("internal_id").unwrap_or("0"))
                .set("status", "OK"))
        }
        "remove_all_notifications" => {
            if let Err(error) = state.accounts().remove_friend_requests_for(account_id) {
                tracing::warn!("could not clear notifications: {error:#}");
            }
            php(PhpArray::new().set("status", "OK"))
        }
        "remove_buddy2" => remove_buddy(&state, &account, &request),
        "set_rank" => set_rank(&state, &account, &request),
        "add_room" => add_room(&state, &account, &request),
        "remove_room" => remove_room(&state, &account, &request),
        "clear_rooms" => {
            if !account.saved_channels.is_empty() {
                if let Err(error) = state.accounts().set_saved_channels(account_id, Vec::new()) {
                    tracing::warn!("could not clear saved channels: {error:#}");
                }
                info!("{} cleared its saved channels", account.name);
            }
            php(PhpArray::new().set("clear_rooms", "OK"))
        }
        _ => unknown_function("client_requester", &request, &function),
    }
}

const CHANNEL_NAME_LIMIT: usize = 35;

fn default_channels(state: &AppState, account: &Account) -> Vec<String> {
    let mut channels = state.chat_channels();
    let clan_channel = account.clan.as_ref().and_then(|membership| state.accounts().clan(membership.clan_id).map(|clan| clan.channel_name()));
    channels.extend(clan_channel);
    channels
}

fn reserved_channel(state: &AppState, name: &str) -> bool {
    let lower = name.to_lowercase();
    state.chat_channels().iter().any(|channel| channel.eq_ignore_ascii_case(name))
        || ["clan ", "match ", "tmm group"].iter().any(|prefix| lower.starts_with(prefix))
}

fn add_room(state: &AppState, account: &Account, request: &Request) -> Response {
    let name = request.text("chatroom_name").trim().to_string();
    if name.is_empty() {
        return text_status(StatusCode::BAD_REQUEST, "Missing Value For Form Parameter \"chatroom_name\"".into());
    }
    if name.chars().count() > CHANNEL_NAME_LIMIT {
        return text_status(StatusCode::BAD_REQUEST, format!("Channel Names Are Limited To {CHANNEL_NAME_LIMIT} Characters"));
    }
    let defaults = default_channels(state, account);
    let saved = |channel: &String| channel.eq_ignore_ascii_case(&name);
    if defaults.iter().any(saved) || account.saved_channels.iter().any(saved) {
        return php(PhpArray::new().set("add_room", "OK"));
    }
    if reserved_channel(state, &name) {
        return php(PhpArray::new().set("add_room", false).set("error", "Reserved Chat Channels Cannot Be Saved To The Auto-Connect List"));
    }
    if account.account_type != AccountType::Staff && defaults.len() + account.saved_channels.len() >= MAX_CHANNELS_PER_CLIENT {
        return php(
            PhpArray::new()
                .set("add_room", false)
                .set("error", format!("An Account Cannot Auto-Connect To More Than {MAX_CHANNELS_PER_CLIENT} Channels")),
        );
    }
    let mut channels = account.saved_channels.clone();
    channels.push(name.clone());
    if let Err(error) = state.accounts().set_saved_channels(account.id, channels) {
        tracing::warn!("could not save channel: {error:#}");
    }
    info!("{} saved channel {name:?}", account.name);
    php(PhpArray::new().set("add_room", "OK"))
}

fn remove_room(state: &AppState, account: &Account, request: &Request) -> Response {
    let name = request.text("chatroom_name").trim().to_string();
    if name.is_empty() {
        return text_status(StatusCode::BAD_REQUEST, "Missing Value For Form Parameter \"chatroom_name\"".into());
    }
    if default_channels(state, account).iter().any(|channel| channel.eq_ignore_ascii_case(&name)) {
        return php(PhpArray::new().set("remove_room", false).set("error", "Default Chat Channels Cannot Be Removed From The Auto-Connect List"));
    }
    let channels: Vec<String> = account.saved_channels.iter().filter(|channel| !channel.eq_ignore_ascii_case(&name)).cloned().collect();
    if channels.len() != account.saved_channels.len() {
        if let Err(error) = state.accounts().set_saved_channels(account.id, channels) {
            tracing::warn!("could not remove saved channel: {error:#}");
        }
        info!("{} removed saved channel {name:?}", account.name);
    }
    php(PhpArray::new().set("remove_room", "OK"))
}

fn remove_buddy(state: &AppState, account: &Account, request: &Request) -> Response {
    let Ok(friend_id) = request.text("buddy_id").parse::<i32>() else {
        return text_status(StatusCode::BAD_REQUEST, "Invalid Value For Form Parameter \"buddy_id\"".into());
    };
    let removed = match state.accounts().remove_friendship(account.id, friend_id) {
        Ok(removed) => removed,
        Err(error) => {
            tracing::warn!("could not remove friend: {error:#}");
            false
        }
    };
    if !removed {
        return php(PhpArray::new().set("remove_buddy", "OK"));
    }
    info!("{} removed friend {friend_id}", account.name);
    let notification_id = || ((rand::random::<u32>() >> 1).max(1)).to_string();
    php(PhpArray::new()
        .set("remove_buddy", "OK")
        .set("notification", PhpArray::new().set(notification_id(), account.id).set(notification_id(), friend_id)))
}

fn set_rank(state: &AppState, requester: &Account, request: &Request) -> Response {
    let error = |key: &str, message: &str| php(PhpArray::new().set("error", PhpArray::new().set(key, message)));
    let (Ok(target_id), Ok(clan_id)) = (request.text("target_id").parse::<i32>(), request.text("clan_id").parse::<i32>()) else {
        return text_status(StatusCode::BAD_REQUEST, "Invalid Or Missing Value For \"target_id\" Or \"clan_id\"".into());
    };
    let rank = request.text("rank");
    let mut store = state.accounts();
    if requester.clan.as_ref().map(|clan| clan.clan_id) != Some(clan_id) {
        return error("clan", "Both Users Must Be Of The Same Clan");
    }
    let Some(target) = store.by_id(target_id).cloned() else {
        return error("account", "Invalid Account Given");
    };
    let is_self = target_id == requester.id;
    if !is_self && target.clan.as_ref().map(|clan| clan.clan_id) != Some(clan_id) {
        return error("clan", "Both Users Must Be Of The Same Clan");
    }
    let (mine, theirs) = (requester.clan_tier(), target.clan_tier());
    let permitted = match rank.as_str() {
        "Officer" => mine == ClanTier::Leader,
        "Member" => mine == ClanTier::Leader || (mine == ClanTier::Officer && theirs == ClanTier::Member),
        "Remove" => is_self || mine == ClanTier::Leader || (mine == ClanTier::Officer && theirs == ClanTier::Member),
        _ => false,
    };
    if !permitted {
        return error("rank", "Invalid Options Provided");
    }
    let result = match rank.as_str() {
        "Officer" => store.set_clan_tier(target_id, ClanTier::Officer).map(|_| None),
        "Member" => store.set_clan_tier(target_id, ClanTier::Member).map(|_| None),
        _ => store.leave_clan(target_id),
    };
    match result {
        Ok(new_leader) => {
            info!("{} set {}'s clan rank to {rank} (new leader: {new_leader:?})", requester.name, target.name);
            if let (Some(leader), Some(clan)) = (new_leader, store.clan(clan_id).map(|clan| clan.name.clone())) {
                let body = format!("The previous leader of {clan} has left, and you have inherited leadership of the clan.");
                if let Err(failure) = store.send_message(leader, "You Are Now The Clan Leader", &clan, "Congratulations,", &body, "CALDAVAR") {
                    tracing::warn!("could not send the clan leadership message: {failure:#}");
                }
            }
            php(PhpArray::new().set("set_rank", "Member updated."))
        }
        Err(failure) => {
            tracing::warn!("could not change clan rank: {failure:#}");
            error("rank", "Invalid Options Provided")
        }
    }
}

fn target_account(state: &AppState, request: &Request, fallback: &crate::store::Account) -> crate::store::Account {
    request
        .get("nickname")
        .map(|name| name.rsplit(']').next().unwrap_or(name))
        .and_then(|name| state.account_by_name(name))
        .unwrap_or_else(|| fallback.clone())
}

// ParsePreAuthResponse `0x1807B9ED0`
fn login_failure(status: StatusCode, message: &str) -> Response {
    php_status(status, PhpArray::new().set("auth", message).set_index(0, false))
}

// SendPreAuth `0x1807B82F0`
// ParsePreAuthResponse `0x1807B9ED0`
fn pre_auth(state: &AppState, request: &Request) -> Response {
    let login = request.text("login");
    let a_hex = request.text("A");
    let Some(account) = state.account_by_name(&login) else {
        info!("pre_auth for unknown account {login:?} from {}", request.remote_ip);
        return login_failure(StatusCode::NOT_FOUND, "Account Not Found");
    };
    if account.account_type == AccountType::Disabled {
        return login_failure(StatusCode::UNAUTHORIZED, &format!("Account \"{}\" Is Disabled", account.name));
    }

    let challenge = Challenge::new(&login, &account.password_hash);
    let response = PhpArray::new()
        .set("salt", challenge.salt_hex())
        .set("salt2", account.salt2.clone())
        .set("B", challenge.b_hex())
        .set("vested_threshold", 5)
        .set_index(0, true);
    state.put_pending_login(
        &login,
        PendingLogin { account_id: account.id, a_hex, challenge, expires: Instant::now() + PENDING_LOGIN_TTL },
    );
    php(response)
}

// SrpAuth `0x1807BA6A0`
// CheckServerProof `0x18082C6E0`
fn srp_auth(state: &AppState, request: &Request) -> Response {
    let login = request.text("login");
    let proof = request.text("proof");
    let Some(pending) = state.take_pending_login(&login) else {
        return login_failure(StatusCode::UNPROCESSABLE_ENTITY, "Missing Cached SRP Data");
    };
    let Some(account) = state.account_by_id(pending.account_id) else {
        return login_failure(StatusCode::NOT_FOUND, "Account Not Found");
    };
    let Some(server_proof) = pending.challenge.verify(&login, &pending.a_hex, &proof) else {
        info!("wrong password for {} from {}", account.name, request.remote_ip);
        return login_failure(StatusCode::UNAUTHORIZED, "Incorrect Password");
    };
    if account.account_type == AccountType::ServerHost {
        return login_failure(StatusCode::UNAUTHORIZED, "Is Server Hosting Account");
    }

    let cookie = new_cookie();
    let ip = request.remote_ip.clone();
    state.insert_session(cookie.clone(), Session { account_id: account.id });
    state.remove_other_sessions(account.id, &cookie);

    let config = &state.config;
    let auth_hash = chat_auth_hash(account.id, &ip, &cookie);
    let chat_host = state.advertised_address(request.host.as_deref());
    let web_base_url = state.web_base_url(request.host.as_deref());
    let social = profile::social(&state.accounts(), &account);
    let mut chat_channels = state.chat_channels();
    chat_channels.extend(social.clan_channel.clone());
    for channel in &account.saved_channels {
        if !chat_channels.iter().any(|existing| existing.eq_ignore_ascii_case(channel)) {
            chat_channels.push(channel.clone());
        }
    }
    let body = profile::login_response(LoginDetails {
        account: &account,
        proof: &server_proof,
        cookie: &cookie,
        ip: &ip,
        auth_hash: &auth_hash,
        chat_host: &chat_host,
        chat_port: config.chat_client_port,
        web_base_url: &web_base_url,
        chat_channels: &chat_channels,
        social,
        cloud: super::cloud::info(account.id, &super::cloud::load(&state, account.id)),
    });
    info!("{} (account {}) logged in from {ip}", account.name, account.id);
    php(body)
}

// ParseServerList `0x1808C8B70`
fn server_list(state: &AppState, request: &Request, cookie: &str) -> Response {
    use crate::chat::opcodes::server_status;

    let game_type = request.text("gametype");
    let wanted: &[u8] = match game_type.as_str() {
        "90" => &[server_status::IDLE],
        "10" => &[server_status::LOADING, server_status::ACTIVE],
        _ => return text_status(StatusCode::UNPROCESSABLE_ENTITY, format!("Unsupported Game Type \"{game_type}\"")),
    };
    let reached_at = state.advertised_address(request.host.as_deref());
    let mut servers = PhpArray::new();
    for server in state.world().servers.values().filter(|server| wanted.contains(&server.status)) {
        let entry = PhpArray::new();
        let entry = if game_type == "90" { entry.set("c_state", "1") } else { entry.set("class", "1") };
        servers.insert_index(
            server.id.into(),
            entry
                .set("server_id", server.id.to_string())
                .set("ip", crate::state::address_for_peer(&server.address, &reached_at))
                .set("port", server.port.to_string())
                .set("location", server.location.clone()),
        );
    }
    let key = uuid::Uuid::now_v7().hyphenated().to_string();
    php(PhpArray::new()
        .set("server_list", servers)
        .set("acc_key_hash", sha1_hex(format!("{key}{cookie}{CHAT_SALT}")))
        .set("acc_key", key)
        .set("vested_threshold", 5)
        .set_index(0, true))
}
