use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use anyhow::{Context, bail};
use serde::{Deserialize, Serialize};

use crate::crypto::{md5_hex, random_hex, srp_password_hash};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AccountType {
    Disabled,
    ServerHost,
    Normal,
    Legacy,
    Staff,
}

impl AccountType {
    pub fn code(self) -> u8 {
        match self {
            AccountType::Disabled => 0,
            AccountType::ServerHost => 2,
            AccountType::Normal => 3,
            AccountType::Legacy => 4,
            AccountType::Staff => 5,
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        match text.to_ascii_lowercase().as_str() {
            "player" | "legacy" => Some(AccountType::Legacy),
            "normal" => Some(AccountType::Normal),
            "host" | "server_host" | "serverhost" => Some(AccountType::ServerHost),
            "staff" => Some(AccountType::Staff),
            "disabled" => Some(AccountType::Disabled),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClanTier {
    #[default]
    None,
    Member,
    Officer,
    Leader,
}

impl ClanTier {
    pub fn name(self) -> &'static str {
        match self {
            ClanTier::None => "None",
            ClanTier::Member => "Member",
            ClanTier::Officer => "Officer",
            ClanTier::Leader => "Leader",
        }
    }

    pub fn code(self) -> u8 {
        self as u8
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClanMembership {
    pub clan_id: i32,
    pub tier: ClanTier,
    pub joined: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Clan {
    pub id: i32,
    pub name: String,
    pub tag: String,
    #[serde(default)]
    pub title: String,
    pub created: i64,
}

impl Clan {
    pub fn channel_name(&self) -> String {
        format!("Clan {}", self.name)
    }

    pub fn welcome_message(&self) -> String {
        format!("Welcome To The {} Channel !", self.channel_name())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FriendRequest {
    pub requester: i32,
    pub target: i32,
    pub notification_id: i32,
    pub created: i64,
}

pub const FRIEND_LIMIT: usize = 250;
const FRIEND_REQUEST_TTL_SECONDS: i64 = 7 * 24 * 60 * 60;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Account {
    pub id: i32,
    pub name: String,
    pub account_type: AccountType,
    pub salt2: String,
    pub password_hash: String,
    #[serde(default)]
    pub gold_coins: i64,
    #[serde(default)]
    pub silver_coins: i64,
    #[serde(default)]
    pub selected_upgrades: Vec<String>,
    #[serde(default)]
    pub friends: Vec<i32>,
    #[serde(default)]
    pub ignored: Vec<i32>,
    #[serde(default)]
    pub clan: Option<ClanMembership>,
    #[serde(default)]
    pub plinko_tickets: i64,
    #[serde(default)]
    pub saved_channels: Vec<String>,
    #[serde(default)]
    pub last_seen: Option<i64>,
    #[serde(default)]
    pub friend_groups: BTreeMap<i32, String>,
    #[serde(default)]
    pub guide_votes: BTreeMap<i32, bool>,
    #[serde(default)]
    pub guide_favorites: BTreeSet<i32>,
    #[serde(default)]
    pub guide_defaults: BTreeMap<String, i32>,
}

impl Account {
    pub fn check_password_md5(&self, password_md5_hex: &str) -> bool {
        srp_password_hash(&password_md5_hex.to_ascii_lowercase(), &self.salt2) == self.password_hash
    }

    pub fn clan_tier(&self) -> ClanTier {
        self.clan.as_ref().map(|membership| membership.tier).unwrap_or_default()
    }

    pub fn selected(&self, prefix: &str) -> Option<&str> {
        let prefix = format!("{prefix}.");
        self.selected_upgrades.iter().find_map(|item| item.strip_prefix(prefix.as_str()))
    }

    pub fn name_colour(&self) -> String {
        self.selected("cc").unwrap_or("white").to_string()
    }

    pub fn icon(&self) -> String {
        self.selected("ai").unwrap_or("Default Icon").to_string()
    }

    pub fn chat_symbol(&self) -> String {
        self.selected("cs").unwrap_or_default().to_string()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RedeemCode {
    pub code: String,
    pub gold: i64,
    pub silver: i64,
    pub tickets: i64,
    #[serde(default)]
    pub redeemed_by: Option<i32>,
    #[serde(default)]
    pub redeemed_at: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Message {
    pub id: i32,
    pub account_id: i32,
    pub subject: String,
    #[serde(default)]
    pub subtitle: String,
    #[serde(default)]
    pub body_title: String,
    pub body: String,
    #[serde(default)]
    pub footer: String,
    #[serde(default)]
    pub image: String,
    #[serde(default)]
    pub read: bool,
    pub deletable: bool,
    pub sent: i64,
    #[serde(default)]
    pub expires: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Announcement {
    pub title: String,
    pub body: String,
}

pub enum Redeem {
    Done(RedeemCode, Account),
    Invalid,
    Used,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct StoreData {
    next_account_id: i32,
    next_match_id: i32,
    accounts: Vec<Account>,
    #[serde(default)]
    next_clan_id: i32,
    #[serde(default)]
    clans: Vec<Clan>,
    #[serde(default)]
    friend_requests: Vec<FriendRequest>,
    #[serde(default)]
    redeem_codes: Vec<RedeemCode>,
    #[serde(default)]
    next_message_id: i32,
    #[serde(default)]
    messages: Vec<Message>,
    #[serde(default)]
    announcements: Vec<Announcement>,
}

fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

pub struct AccountStore {
    path: PathBuf,
    data: StoreData,
}

impl AccountStore {
    pub fn open(path: &Path) -> anyhow::Result<Self> {
        let data = if path.exists() {
            let text = std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
            serde_json::from_str(&text).with_context(|| format!("parsing {}", path.display()))?
        } else {
            StoreData { next_account_id: 1, next_match_id: 100_000, ..StoreData::default() }
        };
        Ok(Self { path: path.to_path_buf(), data })
    }

    fn save(&self) -> anyhow::Result<()> {
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let temporary = self.path.with_extension("json.tmp");
        std::fs::write(&temporary, serde_json::to_string_pretty(&self.data)?)?;
        std::fs::rename(&temporary, &self.path)?;
        Ok(())
    }

    pub fn accounts(&self) -> &[Account] {
        &self.data.accounts
    }

    pub fn by_name(&self, name: &str) -> Option<&Account> {
        self.data.accounts.iter().find(|account| account.name.eq_ignore_ascii_case(name))
    }

    pub fn by_id(&self, id: i32) -> Option<&Account> {
        self.data.accounts.iter().find(|account| account.id == id)
    }

    fn check_name(name: &str) -> anyhow::Result<()> {
        let valid_name = (2..=15).contains(&name.chars().count())
            && name.chars().all(|character| character.is_ascii_alphanumeric() || character == '_');
        if !valid_name {
            bail!("account names are 2-15 characters of letters, digits or '_'");
        }
        Ok(())
    }

    pub fn create(&mut self, name: &str, password: &str, account_type: AccountType) -> anyhow::Result<Account> {
        Self::check_name(name)?;
        if password.is_empty() {
            bail!("password must not be empty");
        }
        if self.by_name(name).is_some() {
            bail!("account \"{name}\" already exists");
        }
        let salt2 = random_hex(32);
        let password_hash = srp_password_hash(&md5_hex(password), &salt2);
        let account = self.insert_account(name, account_type, salt2, password_hash);
        self.save()?;
        Ok(account)
    }

    fn insert_account(
        &mut self,
        name: &str,
        account_type: AccountType,
        salt2: String,
        password_hash: String,
    ) -> Account {
        let account = Account {
            id: self.data.next_account_id.max(1),
            name: name.to_string(),
            account_type,
            salt2,
            password_hash,
            gold_coins: 0,
            silver_coins: 0,
            selected_upgrades: Vec::new(),
            friends: Vec::new(),
            ignored: Vec::new(),
            clan: None,
            plinko_tickets: 0,
            saved_channels: Vec::new(),
            last_seen: None,
            friend_groups: BTreeMap::new(),
            guide_votes: BTreeMap::new(),
            guide_favorites: BTreeSet::new(),
            guide_defaults: BTreeMap::new(),
        };
        self.data.next_account_id = account.id + 1;
        self.data.accounts.push(account.clone());
        account
    }

    pub fn set_password(&mut self, name: &str, password: &str) -> anyhow::Result<()> {
        let account = self
            .data
            .accounts
            .iter_mut()
            .find(|account| account.name.eq_ignore_ascii_case(name))
            .with_context(|| format!("no account named \"{name}\""))?;
        account.salt2 = random_hex(32);
        account.password_hash = srp_password_hash(&md5_hex(password), &account.salt2);
        self.save()
    }

    pub fn set_selected_upgrades(&mut self, account_id: i32, selection: Vec<String>) -> anyhow::Result<()> {
        if let Some(account) = self.data.accounts.iter_mut().find(|account| account.id == account_id) {
            account.selected_upgrades = selection;
            self.save()?;
        }
        Ok(())
    }

    pub fn update_account(&mut self, account_id: i32, change: impl FnOnce(&mut Account) -> bool) -> anyhow::Result<bool> {
        let account = self.account_mut(account_id).with_context(|| format!("no account with ID {account_id}"))?;
        let changed = change(account);
        if changed {
            self.save()?;
        }
        Ok(changed)
    }

    pub fn rename(&mut self, account_id: i32, new_name: &str) -> anyhow::Result<Account> {
        Self::check_name(new_name)?;
        if self.by_name(new_name).is_some_and(|other| other.id != account_id) {
            bail!("account \"{new_name}\" already exists");
        }
        let account = self.account_mut(account_id).with_context(|| format!("no account with ID {account_id}"))?;
        account.name = new_name.to_string();
        let account = account.clone();
        self.save()?;
        Ok(account)
    }

    pub fn set_saved_channels(&mut self, account_id: i32, channels: Vec<String>) -> anyhow::Result<()> {
        if let Some(account) = self.data.accounts.iter_mut().find(|account| account.id == account_id) {
            account.saved_channels = channels;
            self.save()?;
        }
        Ok(())
    }

    pub fn allocate_match_id(&mut self) -> anyhow::Result<i32> {
        let id = self.data.next_match_id.max(100_000);
        self.data.next_match_id = id + 1;
        self.save()?;
        Ok(id)
    }

    pub fn add_currency(&mut self, account_id: i32, gold: i64, silver: i64, tickets: i64) -> anyhow::Result<Account> {
        let account = self.account_mut(account_id).with_context(|| format!("no account with ID {account_id}"))?;
        account.gold_coins = (account.gold_coins + gold).max(0);
        account.silver_coins = (account.silver_coins + silver).max(0);
        account.plinko_tickets = (account.plinko_tickets + tickets).max(0);
        let account = account.clone();
        self.save()?;
        Ok(account)
    }

    pub fn send_message(&mut self, account_id: i32, subject: &str, subtitle: &str, body_title: &str, body: &str, footer: &str) -> anyhow::Result<i32> {
        let id = self.data.next_message_id.max(1);
        self.data.next_message_id = id + 1;
        self.data.messages.push(Message {
            id,
            account_id,
            subject: subject.to_string(),
            subtitle: subtitle.to_string(),
            body_title: body_title.to_string(),
            body: body.to_string(),
            footer: footer.to_string(),
            image: String::new(),
            read: false,
            deletable: true,
            sent: now(),
            expires: None,
        });
        self.save()?;
        Ok(id)
    }

    pub fn messages_for(&self, account_id: i32) -> Vec<Message> {
        let current = now();
        let mut messages: Vec<Message> = self
            .data
            .messages
            .iter()
            .filter(|message| message.account_id == account_id && message.expires.is_none_or(|expires| expires > current))
            .cloned()
            .collect();
        messages.sort_by_key(|message| std::cmp::Reverse(message.sent));
        messages
    }

    pub fn read_message(&mut self, account_id: i32, id: i32) -> anyhow::Result<Option<Message>> {
        let Some(message) = self.data.messages.iter_mut().find(|message| message.id == id && message.account_id == account_id) else {
            return Ok(None);
        };
        let changed = !message.read;
        message.read = true;
        let message = message.clone();
        if changed {
            self.save()?;
        }
        Ok(Some(message))
    }

    pub fn delete_message(&mut self, account_id: i32, id: i32) -> anyhow::Result<bool> {
        let before = self.data.messages.len();
        self.data.messages.retain(|message| !(message.id == id && message.account_id == account_id && message.deletable));
        let deleted = self.data.messages.len() != before;
        if deleted {
            self.save()?;
        }
        Ok(deleted)
    }

    pub fn announcements(&self) -> &[Announcement] {
        &self.data.announcements
    }

    pub fn add_announcement(&mut self, title: &str, body: &str) -> anyhow::Result<()> {
        self.data.announcements.push(Announcement { title: title.to_string(), body: body.to_string() });
        self.save()
    }

    pub fn remove_announcement(&mut self, index: usize) -> anyhow::Result<bool> {
        if index >= self.data.announcements.len() {
            return Ok(false);
        }
        self.data.announcements.remove(index);
        self.save()?;
        Ok(true)
    }

    pub fn redeem_codes(&self) -> &[RedeemCode] {
        &self.data.redeem_codes
    }

    pub fn add_redeem_code(&mut self, code: &str, gold: i64, silver: i64, tickets: i64) -> anyhow::Result<()> {
        let code = code.trim().to_uppercase();
        if code.is_empty() {
            bail!("the code must not be empty");
        }
        if self.data.redeem_codes.iter().any(|existing| existing.code == code) {
            bail!("code {code} already exists");
        }
        self.data.redeem_codes.push(RedeemCode { code, gold, silver, tickets, redeemed_by: None, redeemed_at: None });
        self.save()
    }

    pub fn redeem(&mut self, account_id: i32, code: &str) -> anyhow::Result<Redeem> {
        let code = code.trim().to_uppercase();
        let Some(entry) = self.data.redeem_codes.iter_mut().find(|existing| existing.code == code) else {
            return Ok(Redeem::Invalid);
        };
        if entry.redeemed_by.is_some() {
            return Ok(Redeem::Used);
        }
        entry.redeemed_by = Some(account_id);
        entry.redeemed_at = Some(now());
        let entry = entry.clone();
        let account = self.add_currency(account_id, entry.gold, entry.silver, entry.tickets)?;
        Ok(Redeem::Done(entry, account))
    }

    fn account_mut(&mut self, id: i32) -> Option<&mut Account> {
        self.data.accounts.iter_mut().find(|account| account.id == id)
    }

    pub fn name_with_tag(&self, account: &Account) -> String {
        match account.clan.as_ref().and_then(|membership| self.clan(membership.clan_id)) {
            Some(clan) => format!("[{}]{}", clan.tag, account.name),
            None => account.name.clone(),
        }
    }

    pub fn display_name(&self, account_id: i32) -> String {
        self.by_id(account_id).map(|account| self.name_with_tag(account)).unwrap_or_default()
    }

    pub fn add_friendship(&mut self, first: i32, second: i32) -> anyhow::Result<()> {
        for (owner, friend) in [(first, second), (second, first)] {
            if let Some(account) = self.account_mut(owner) {
                if !account.friends.contains(&friend) {
                    account.friends.push(friend);
                }
            }
        }
        self.data
            .friend_requests
            .retain(|request| !(request.requester == first && request.target == second || request.requester == second && request.target == first));
        self.save()
    }

    pub fn remove_friendship(&mut self, first: i32, second: i32) -> anyhow::Result<bool> {
        let mut removed = false;
        for (owner, friend) in [(first, second), (second, first)] {
            if let Some(account) = self.account_mut(owner) {
                let before = account.friends.len();
                account.friends.retain(|id| *id != friend);
                removed |= account.friends.len() != before;
            }
        }
        if removed {
            self.save()?;
        }
        Ok(removed)
    }

    fn live_request(request: &FriendRequest) -> bool {
        now() - request.created < FRIEND_REQUEST_TTL_SECONDS
    }

    pub fn friend_request(&self, requester: i32, target: i32) -> Option<FriendRequest> {
        self.data
            .friend_requests
            .iter()
            .find(|request| request.requester == requester && request.target == target && Self::live_request(request))
            .cloned()
    }

    pub fn friend_requests_for(&self, target: i32) -> Vec<FriendRequest> {
        self.data
            .friend_requests
            .iter()
            .filter(|request| request.target == target && Self::live_request(request))
            .cloned()
            .collect()
    }

    pub fn add_friend_request(&mut self, requester: i32, target: i32) -> anyhow::Result<i32> {
        self.data.friend_requests.retain(Self::live_request);
        let notification_id = (rand::random::<u32>() >> 1).max(1) as i32;
        self.data.friend_requests.push(FriendRequest { requester, target, notification_id, created: now() });
        self.save()?;
        Ok(notification_id)
    }

    pub fn remove_friend_request_by_notification(&mut self, target: i32, notification_id: i32) -> anyhow::Result<bool> {
        let before = self.data.friend_requests.len();
        self.data
            .friend_requests
            .retain(|request| !(request.target == target && request.notification_id == notification_id));
        let removed = self.data.friend_requests.len() != before;
        if removed {
            self.save()?;
        }
        Ok(removed)
    }

    pub fn remove_friend_requests_for(&mut self, target: i32) -> anyhow::Result<()> {
        self.data.friend_requests.retain(|request| request.target != target);
        self.save()
    }

    pub fn clan(&self, id: i32) -> Option<&Clan> {
        self.data.clans.iter().find(|clan| clan.id == id)
    }

    pub fn clan_of(&self, account: &Account) -> Option<&Clan> {
        account.clan.as_ref().and_then(|membership| self.clan(membership.clan_id))
    }

    pub fn clan_name_taken(&self, name: &str) -> bool {
        self.data.clans.iter().any(|clan| clan.name.eq_ignore_ascii_case(name))
    }

    pub fn clan_tag_taken(&self, tag: &str) -> bool {
        self.data.clans.iter().any(|clan| clan.tag.eq_ignore_ascii_case(tag))
    }

    pub fn clan_members(&self, clan_id: i32) -> Vec<&Account> {
        self.data
            .accounts
            .iter()
            .filter(|account| account.clan.as_ref().is_some_and(|membership| membership.clan_id == clan_id))
            .collect()
    }

    pub fn clan_leader(&self, clan_id: i32) -> Option<&Account> {
        self.clan_members(clan_id).into_iter().find(|account| account.clan_tier() == ClanTier::Leader)
    }

    pub fn create_clan(&mut self, name: &str, tag: &str, founder: i32, officers: &[i32]) -> anyhow::Result<Clan> {
        let clan = Clan { id: self.data.next_clan_id.max(1), name: name.to_string(), tag: tag.to_string(), title: String::new(), created: now() };
        self.data.next_clan_id = clan.id + 1;
        self.data.clans.push(clan.clone());
        let joined = now();
        for (member, tier) in std::iter::once((founder, ClanTier::Leader)).chain(officers.iter().map(|id| (*id, ClanTier::Officer))) {
            if let Some(account) = self.account_mut(member) {
                account.clan = Some(ClanMembership { clan_id: clan.id, tier, joined });
            }
        }
        self.save()?;
        Ok(clan)
    }

    pub fn join_clan(&mut self, account_id: i32, clan_id: i32, tier: ClanTier) -> anyhow::Result<()> {
        if let Some(account) = self.account_mut(account_id) {
            account.clan = Some(ClanMembership { clan_id, tier, joined: now() });
        }
        self.save()
    }

    pub fn set_clan_tier(&mut self, account_id: i32, tier: ClanTier) -> anyhow::Result<()> {
        if let Some(membership) = self.account_mut(account_id).and_then(|account| account.clan.as_mut()) {
            membership.tier = tier;
        }
        self.save()
    }

    pub fn leave_clan(&mut self, account_id: i32) -> anyhow::Result<Option<i32>> {
        let Some(membership) = self.account_mut(account_id).and_then(|account| account.clan.take()) else {
            return Ok(None);
        };
        let mut new_leader = None;
        if membership.tier == ClanTier::Leader {
            let successor = self
                .clan_members(membership.clan_id)
                .into_iter()
                .filter_map(|account| account.clan.as_ref().map(|clan| (account.id, clan.tier, clan.joined)))
                .max_by(|left, right| left.1.cmp(&right.1).then(right.2.cmp(&left.2)).then(right.0.cmp(&left.0)))
                .map(|(id, _, _)| id);
            match successor {
                Some(id) => {
                    if let Some(clan) = self.account_mut(id).and_then(|account| account.clan.as_mut()) {
                        clan.tier = ClanTier::Leader;
                    }
                    new_leader = Some(id);
                }
                None => self.data.clans.retain(|clan| clan.id != membership.clan_id),
            }
        }
        if self.clan_members(membership.clan_id).is_empty() {
            self.data.clans.retain(|clan| clan.id != membership.clan_id);
        }
        self.save()?;
        Ok(new_leader)
    }
}
