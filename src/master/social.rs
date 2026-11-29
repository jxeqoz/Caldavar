use std::net::SocketAddr;
use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::{ConnectInfo, State};
use axum::http::{HeaderMap, StatusCode, Uri};
use axum::response::Response;
use tracing::{info, warn};

use super::{Request, php, php_status};
use crate::php::PhpArray;
use crate::state::AppState;
use crate::store::Account;

// ChatAddIgnore `0x1806E5860`
// HandleNick2Id `0x1806D6ED0`
pub fn nick2id(state: &AppState, request: &Request) -> Response {
    let store = state.accounts();
    let mut found = PhpArray::new();
    let mut any = false;
    for (_, nickname) in request.all("nickname") {
        if let Some(account) = store.by_name(nickname) {
            found.insert(account.name.clone(), account.id);
            any = true;
        }
    }
    if !any {
        return php_status(StatusCode::NOT_FOUND, PhpArray::new().set("error", "No Account Name(s) Found").set_index(0, false));
    }
    php(found.set("vested_threshold", 5).set_index(0, 1))
}

fn sync_ignored(state: &AppState, account: &Account) {
    let ignored = state.account_by_id(account.id).map(|account| account.ignored).unwrap_or_default();
    if let Some(client) = state.world().clients.get_mut(&account.id) {
        client.ignored = ignored;
    }
}

// HandleNewIgnored `0x1806D6420`
pub fn add_ignored(state: &AppState, account: &Account, request: &Request) -> Response {
    let failure = |reason: &str| php(PhpArray::new().set("error", reason));
    let Ok(ignored_id) = request.text("ignored_id").trim().parse::<i32>() else {
        return failure("Invalid Account ID");
    };
    if ignored_id == account.id {
        return failure("You Cannot Ignore Yourself");
    }
    let Some(ignored) = state.account_by_id(ignored_id) else {
        return failure("Account Not Found");
    };
    let saved = state.accounts().update_account(account.id, |account| {
        if account.ignored.contains(&ignored_id) {
            return false;
        }
        account.ignored.push(ignored_id);
        true
    });
    if let Err(error) = saved {
        warn!("could not save the ignore list of {}: {error:#}", account.name);
        return failure("Internal Error");
    }
    sync_ignored(state, account);
    info!("{} ignores {}", account.name, ignored.name);
    php(PhpArray::new().set("new_ignored", "OK").set("vested_threshold", 5).set_index(0, true))
}

// ChatRemoveIgnore `0x1806E6040`
// HandleRemoveIgnored `0x1806D5DF0`
pub fn remove_ignored(state: &AppState, account: &Account, request: &Request) -> Response {
    let Ok(ignored_id) = request.text("ignored_id").trim().parse::<i32>() else {
        return php(PhpArray::new().set("error", "Invalid Account ID"));
    };
    let saved = state.accounts().update_account(account.id, |account| {
        let before = account.ignored.len();
        account.ignored.retain(|id| *id != ignored_id);
        account.ignored.len() != before
    });
    if let Err(error) = saved {
        warn!("could not save the ignore list of {}: {error:#}", account.name);
        return php(PhpArray::new().set("error", "Internal Error"));
    }
    sync_ignored(state, account);
    info!("{} stopped ignoring account {ignored_id}", account.name);
    php(PhpArray::new().set("remove_ignored", "OK").set("vested_threshold", 5).set_index(0, true))
}

// CHost::SetWebServerAddress `0x18031AE30`
pub async fn require_nickchange(
    State(state): State<Arc<AppState>>,
    ConnectInfo(remote): ConnectInfo<SocketAddr>,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let request = Request::parse(&uri, &headers, &body, remote);
    let unknown = || php(PhpArray::new().set("error", 2));
    let failure = |errors: &str| php(PhpArray::new().set("error", 1).set("errors", errors));
    let account = state.session(&request.text("cookie")).and_then(|session| state.account_by_id(session.account_id));
    let Some(account) = account.filter(|account| request.text("account_id").trim() == account.id.to_string()) else {
        return unknown();
    };
    let nickname = request.text("nickname");
    if nickname.is_empty() {
        return failure("nickname:19");
    }
    if !(4..=12).contains(&nickname.chars().count()) {
        return failure("nickname:16");
    }
    if request.text("confirmNickname") != nickname {
        return failure("confirmNickname:23");
    }
    if !nickname.chars().all(|character| character.is_ascii_alphanumeric() || matches!(character, '_' | '`' | '-')) {
        return unknown();
    }
    let reserved = include_str!("reserved_names.txt").lines().any(|name| name.eq_ignore_ascii_case(&nickname));
    if reserved || state.account_by_name(&nickname).is_some() {
        return failure("nickname:18");
    }
    if !account.check_password_md5(&request.text("password")) {
        return failure("password:24");
    }
    let renamed = {
        let mut store = state.accounts();
        store.rename(account.id, &nickname).map(|renamed| {
            let display = store.name_with_tag(&renamed);
            (renamed, display)
        })
    };
    match renamed {
        Ok((renamed, display)) => {
            if let Err(error) = state.match_stats().rename_player(renamed.id, &renamed.name) {
                warn!("could not rename {} in the match history: {error:#}", account.name);
            }
            state.world().rename_client(renamed.id, &renamed.name, &display);
            info!("{} changed its nickname to {}", account.name, renamed.name);
            php(PhpArray::new().set("nickname", renamed.name).set("success", 1).set("error", 0))
        }
        Err(error) => {
            warn!("could not rename {}: {error:#}", account.name);
            unknown()
        }
    }
}

// ChatChangeBuddyGroup `0x1807102A0`
// HandleChangeBuddyGroup `0x18069B710`
pub fn change_buddy_group(state: &AppState, account: &Account, request: &Request) -> Response {
    let buddy_nick = request.text("buddy_nick");
    let failure = || php(PhpArray::new().set("error", "Invalid Buddy").set("buddy_nick", buddy_nick.clone()));
    let Ok(buddy_id) = request.text("buddy_id").trim().parse::<i32>() else {
        return failure();
    };
    if !account.friends.contains(&buddy_id) {
        return failure();
    }
    let group: String = request.text("group").trim().chars().filter(|character| *character != '|' && *character != '`').take(32).collect();
    let stored = group.clone();
    let saved = state.accounts().update_account(account.id, |account| account.friend_groups.insert(buddy_id, stored.clone()) != Some(stored));
    if let Err(error) = saved {
        warn!("could not save the friend groups of {}: {error:#}", account.name);
        return failure();
    }
    let buddy_nick = state.account_by_id(buddy_id).map(|buddy| buddy.name).unwrap_or(buddy_nick);
    php(PhpArray::new()
        .set("change_buddy_group", "OK")
        .set("buddy_id", buddy_id.to_string())
        .set("group", group)
        .set("buddy_nick", buddy_nick))
}
