use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use crate::chat::world::World;
use crate::config::Config;
use crate::match_stats::{self, MatchStats};
use crate::srp::Challenge;
use crate::store::{Account, AccountStore};

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct Session {
    pub account_id: i32,
}

pub struct PendingLogin {
    pub account_id: i32,
    pub a_hex: String,
    pub challenge: Challenge,
    pub expires: Instant,
}

pub const PENDING_LOGIN_TTL: Duration = Duration::from_secs(30);

pub fn address_for_peer(server_address: &str, peer_reached_us_at: &str) -> String {
    let is_loopback = |address: &str| address.parse::<std::net::IpAddr>().is_ok_and(|ip| ip.is_loopback());
    if is_loopback(server_address) && !is_loopback(peer_reached_us_at) && !peer_reached_us_at.is_empty() {
        peer_reached_us_at.to_string()
    } else {
        server_address.to_string()
    }
}

pub struct AppState {
    pub config: Config,
    pub lan_address: String,
    accounts: Mutex<AccountStore>,
    match_stats: &'static Mutex<MatchStats>,
    sessions: Mutex<HashMap<String, Session>>,
    pending_logins: Mutex<HashMap<String, PendingLogin>>,
    world: Mutex<World>,
}

fn sessions_path(accounts_file: &str) -> std::path::PathBuf {
    std::path::Path::new(accounts_file).with_file_name("sessions.json")
}

fn load_sessions(path: &std::path::Path) -> HashMap<String, Session> {
    std::fs::read_to_string(path).ok().and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default()
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl AppState {
    pub fn new(config: Config, accounts: AccountStore, match_stats: MatchStats, lan_address: String) -> Self {
        let sessions = load_sessions(&sessions_path(&config.accounts_file));
        let mut world = World::default();
        world.general_channel = config.server_name.to_lowercase();
        world.team_size = config.players_per_team.clamp(1, 5);
        Self {
            config,
            lan_address,
            accounts: Mutex::new(accounts),
            match_stats: match_stats::install(match_stats),
            sessions: Mutex::new(sessions),
            pending_logins: Mutex::new(HashMap::new()),
            world: Mutex::new(world),
        }
    }

    pub fn chat_channels(&self) -> Vec<String> {
        let mut channels = vec![self.config.server_name.clone()];
        channels.extend(self.config.extra_chat_channels.iter().cloned());
        channels
    }

    pub fn advertised_address(&self, host_header: Option<&str>) -> String {
        if self.config.public_address != "auto" {
            return self.config.public_address.clone();
        }
        let Some(host) = host_header.map(str::trim).filter(|host| !host.is_empty()) else {
            return self.lan_address.clone();
        };
        let host = match host.rsplit_once(':') {
            Some((name, port)) if port.chars().all(|character| character.is_ascii_digit()) => name,
            _ => host,
        };
        let host = host.trim_start_matches('[').trim_end_matches(']');
        if host.eq_ignore_ascii_case("localhost") { "127.0.0.1".into() } else { host.to_string() }
    }

    pub fn web_base_url(&self, host_header: Option<&str>) -> String {
        format!("http://{}:{}", self.advertised_address(host_header), self.config.http_port)
    }

    pub fn accounts(&self) -> MutexGuard<'_, AccountStore> {
        lock(&self.accounts)
    }

    pub fn match_stats(&self) -> MutexGuard<'_, MatchStats> {
        lock(self.match_stats)
    }

    pub fn world(&self) -> MutexGuard<'_, World> {
        lock(&self.world)
    }

    pub fn account_by_id(&self, id: i32) -> Option<Account> {
        self.accounts().by_id(id).cloned()
    }

    pub fn account_by_name(&self, name: &str) -> Option<Account> {
        self.accounts().by_name(name).cloned()
    }

    pub fn session(&self, cookie: &str) -> Option<Session> {
        lock(&self.sessions).get(cookie).cloned()
    }

    fn save_sessions(&self, sessions: &HashMap<String, Session>) {
        let path = sessions_path(&self.config.accounts_file);
        if let Ok(text) = serde_json::to_string(sessions) {
            let temporary = path.with_extension("json.tmp");
            if std::fs::write(&temporary, text).and_then(|_| std::fs::rename(&temporary, &path)).is_err() {
                tracing::warn!("could not save {}", path.display());
            }
        }
    }

    pub fn insert_session(&self, cookie: String, session: Session) {
        let mut sessions = lock(&self.sessions);
        sessions.insert(cookie, session);
        self.save_sessions(&sessions);
    }

    pub fn remove_session(&self, cookie: &str) -> Option<Session> {
        let mut sessions = lock(&self.sessions);
        let removed = sessions.remove(cookie);
        if removed.is_some() {
            self.save_sessions(&sessions);
        }
        removed
    }

    pub fn cookie_for_account(&self, account_id: i32) -> Option<String> {
        lock(&self.sessions)
            .iter()
            .find(|(_, session)| session.account_id == account_id)
            .map(|(cookie, _)| cookie.clone())
    }

    pub fn remove_other_sessions(&self, account_id: i32, keep_cookie: &str) {
        let mut sessions = lock(&self.sessions);
        sessions.retain(|cookie, session| session.account_id != account_id || cookie == keep_cookie);
        self.save_sessions(&sessions);
    }

    pub fn put_pending_login(&self, login: &str, pending: PendingLogin) {
        let mut pending_logins = lock(&self.pending_logins);
        let now = Instant::now();
        pending_logins.retain(|_, entry| entry.expires > now);
        pending_logins.insert(login.to_lowercase(), pending);
    }

    pub fn take_pending_login(&self, login: &str) -> Option<PendingLogin> {
        lock(&self.pending_logins)
            .remove(&login.to_lowercase())
            .filter(|pending| pending.expires > Instant::now())
    }
}
