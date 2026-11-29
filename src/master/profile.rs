use chrono::{TimeZone, Utc};

use super::items;
use crate::php::PhpArray;
use crate::store::{Account, AccountStore, Clan};

pub fn upgrades_list() -> PhpArray {
    items::owned_list()
}

pub fn upgrades_info() -> PhpArray {
    items::owned_info()
}

pub fn selected_upgrades(account: &Account) -> PhpArray {
    let mut selected = account.selected_upgrades.clone();
    for default in items::DEFAULT_SELECTED {
        let prefix = format!("{}.", default.split('.').next().unwrap_or_default());
        if !selected.iter().any(|item| item.starts_with(&prefix)) {
            selected.push(default.to_string());
        }
    }
    PhpArray::list(selected)
}

pub fn data_point(account: &Account) -> PhpArray {
    use crate::match_stats::{self, Table, TableStats};

    let record = match_stats::account_stats(account.id);
    let campaign_medal = |table: &TableStats| if table.in_placement() { 0 } else { match_stats::campaign_level(table.rating) };
    let mut stats = PhpArray::new()
        .set("account_id", account.id.to_string())
        .set("standing", "3")
        .set("level", "1")
        .set("level_exp", "0")
        .set("discos", record.total_discos().to_string())
        .set("possible_discos", "0")
        .set("games_played", record.total_games().to_string())
        .set("num_bot_games_won", record.bot_wins().to_string());
    for (prefix, table) in [("acc", Table::Public), ("rnk", Table::Ranked), ("cs", Table::Casual)] {
        let table = record.get(table);
        let rating_key = if prefix == "acc" { "acc_pub_skill".to_string() } else { format!("{prefix}_amm_team_rating") };
        stats.insert(rating_key, format!("{:.3}", table.rating));
        stats.insert(format!("{prefix}_wins"), table.wins.to_string());
        stats.insert(format!("{prefix}_losses"), table.losses.to_string());
        stats.insert(format!("{prefix}_games_played"), table.games_played.to_string());
        stats.insert(format!("{prefix}_discos"), table.discos.to_string());
    }
    for (prefix, table) in [("mid", Table::MidWars), ("rift", Table::RiftWars)] {
        let table = record.get(table);
        stats.insert(format!("{prefix}_amm_team_rating"), format!("{:.3}", table.rating));
        stats.insert(format!("{prefix}_games_played"), table.games_played.to_string());
        stats.insert(format!("{prefix}_discos"), table.discos.to_string());
    }
    stats
        .set("cam_games_played", record.ranked.games_played)
        .set("cam_discos", record.ranked.discos)
        .set("cam_cs_games_played", record.casual.games_played)
        .set("cam_cs_discos", record.casual.discos)
        .set("is_new", 0)
        .set("campaign_normal_mmr", format!("{:.3}", record.ranked.rating))
        .set("campaign_normal_medal", campaign_medal(&record.ranked))
        .set("campaign_casual_mmr", format!("{:.3}", record.casual.rating))
        .set("campaign_casual_medal", campaign_medal(&record.casual))
        .set("rnk_amm_solo_conf", 0)
        .set("rnk_amm_team_conf", 0)
}

pub fn field_stats(account: &Account) -> PhpArray {
    use crate::match_stats::{self, Table};

    let record = match_stats::account_stats(account.id);
    let mut stats = PhpArray::new()
        .set("account_id", account.id.to_string())
        .set("level", 1)
        .set("level_exp", "0.0")
        .set("acc_pub_skill", format!("{:.3}", record.public.rating))
        .set("rnk_amm_team_rating", format!("{:.3}", record.ranked.rating))
        .set("cs_amm_team_rating", format!("{:.3}", record.casual.rating));
    for (prefix, table) in [
        ("acc", Table::Public),
        ("rnk", Table::Ranked),
        ("cs", Table::Casual),
        ("mid", Table::MidWars),
        ("rift", Table::RiftWars),
        ("cam", Table::Ranked),
        ("cam_cs", Table::Casual),
    ] {
        let table = record.get(table);
        stats.insert(format!("{prefix}_games_played"), table.games_played);
        stats.insert(format!("{prefix}_discos"), table.discos);
    }
    stats.set("acc_trial_games_played", 0).set("standing", 3).set("is_new", 0)
}

pub fn awards_tooltip() -> PhpArray {
    let milestone = |name: &str, exp: &str, gc: &str, modulo: &str| {
        PhpArray::new().set("aname", name).set("exp", exp).set("gc", gc).set("modulo", modulo)
    };
    let pair = |exp: i32, gc: i32| PhpArray::new().set("exp", exp).set("gc", gc);
    PhpArray::new()
        .set(
            "milestones",
            PhpArray::new()
                .set("heroassists", milestone("heroassists", "100", "5", "250"))
                .set("herokills", milestone("herokills", "100", "5", "250"))
                .set("smackdown", milestone("smackdown", "50", "1", "10"))
                .set("wards", milestone("wards", "100", "5", "50"))
                .set("wins", milestone("wins", "200", "10", "50")),
        )
        .set("leveling", PhpArray::new().set("2-5", 6).set("6-10", 12).set("11-15", 18))
        .set("bloodlust", pair(10, 2))
        .set("victory", pair(30, 6))
        .set("loss", pair(10, 2))
        .set("disco", pair(0, 0))
        .set("quick", pair(0, 2))
        .set("first", pair(20, 4))
        .set("consec_loss", pair(0, 1))
        .set("consec_win", PhpArray::new().set("exp", 0).set("gc", "2-6"))
        .set("annihilation", PhpArray::new().set("exp", 75).set("gc", 15).set("tm_exp", 25).set("tm_gc", 5))
        .set("immortal", PhpArray::new().set("exp", 50).set("gc", 10).set("tm_exp", 15).set("tm_gc", 3))
}

pub struct Social {
    pub buddies: PhpArray,
    pub ignored: PhpArray,
    pub clan_roster: PhpArray,
    pub clan_member_info: PhpArray,
    pub notifications: PhpArray,
    pub clan_channel: Option<String>,
}

fn clan_date(timestamp: i64) -> String {
    Utc.timestamp_opt(timestamp, 0).single().map(|time| time.format("%Y-%m-%d %H:%M:%S").to_string()).unwrap_or_default()
}

pub fn notification(name: &str, kind: u8, created: i64) -> String {
    let when = Utc.timestamp_opt(created, 0).single().unwrap_or_else(Utc::now);
    format!("{name}||{kind}||||{}", when.format("%d/%m  %H:%M"))
}

pub fn clan_roster(store: &AccountStore, clan: &Clan) -> PhpArray {
    let mut roster = PhpArray::new();
    for member in store.clan_members(clan.id) {
        let membership = member.clan.as_ref().expect("clan member");
        roster.insert(
            member.id.to_string(),
            PhpArray::new()
                .set("account_id", member.id.to_string())
                .set("nickname", member.name.clone())
                .set("clan_id", clan.id.to_string())
                .set("rank", membership.tier.name())
                .set("message", clan.welcome_message())
                .set("join_date", clan_date(membership.joined))
                .set("standing", member.account_type.code().to_string()),
        );
    }
    roster
}

pub fn social(store: &AccountStore, account: &Account) -> Social {
    let id = account.id.to_string();
    let mut friends = PhpArray::new();
    for friend in account.friends.iter().filter_map(|friend| store.by_id(*friend)) {
        friends.insert(
            friend.id.to_string(),
            PhpArray::new()
                .set("buddy_id", friend.id.to_string())
                .set("nickname", friend.name.clone())
                .set("group", account.friend_groups.get(&friend.id).cloned().unwrap_or_else(|| "DEFAULT".to_string()))
                .set("clan_tag", store.clan_of(friend).map(|clan| clan.tag.clone()).unwrap_or_default())
                .set("status", "2")
                .set("standing", "3")
                .set("inactive", "0")
                .set("new", "0"),
        );
    }
    let mut buddies = PhpArray::new();
    buddies.insert(id.clone(), friends);

    let ignored_list = PhpArray::list(account.ignored.iter().filter_map(|ignored| store.by_id(*ignored)).map(|ignored| {
        PhpArray::new().set("ignored_id", ignored.id.to_string()).set("nickname", ignored.name.clone())
    }));
    let mut ignored = PhpArray::new();
    ignored.insert(id.clone(), ignored_list);

    let mut notifications = PhpArray::new();
    for (index, request) in store.friend_requests_for(account.id).into_iter().enumerate() {
        let requester = store.display_name(request.requester);
        if requester.is_empty() {
            continue;
        }
        notifications.insert_index(
            index as i64,
            PhpArray::new()
                .set("notification", notification(&requester, 23, request.created))
                .set("notify_id", request.notification_id.to_string()),
        );
    }

    let clan = store.clan_of(account);
    let (clan_roster, clan_member_info) = match (clan, account.clan.as_ref()) {
        (Some(clan), Some(membership)) => (
            self::clan_roster(store, clan),
            PhpArray::new()
                .set("clan_id", clan.id.to_string())
                .set("name", clan.name.clone())
                .set("tag", clan.tag.clone())
                .set("creator", store.clan_leader(clan.id).map(|leader| leader.id.to_string()).unwrap_or_default())
                .set("account_id", id)
                .set("rank", membership.tier.name())
                .set("message", clan.welcome_message())
                .set("join_date", clan_date(membership.joined))
                .set("title", clan.title.clone())
                .set("active", "1")
                .set("logo", "")
                .set("idleWarn", "0")
                .set("activeIndex", "0"),
        ),
        _ => (PhpArray::new(), PhpArray::new().set("error", "No Clan Member Found")),
    };
    Social { buddies, ignored, clan_roster, clan_member_info, notifications, clan_channel: clan.map(Clan::channel_name) }
}

pub struct LoginDetails<'a> {
    pub account: &'a Account,
    pub proof: &'a str,
    pub cookie: &'a str,
    pub ip: &'a str,
    pub auth_hash: &'a str,
    pub chat_host: &'a str,
    pub chat_port: u16,
    pub web_base_url: &'a str,
    pub chat_channels: &'a [String],
    pub social: Social,
    pub cloud: PhpArray,
}

// ParseLoginResponse `0x18073B230`
// CHostClient::ProcessLoginResponse `0x1808DF7C0`
pub fn login_response(details: LoginDetails) -> PhpArray {
    let account = details.account;
    let id = account.id.to_string();
    let now = Utc::now();
    let Social { buddies, ignored, clan_roster, clan_member_info, notifications, .. } = details.social;
    let mut banned = PhpArray::new();
    banned.insert(id.clone(), PhpArray::new());

    PhpArray::new()
        .set("proof", details.proof)
        .set("super_id", id.clone())
        .set("account_id", id.clone())
        .set("garena_id", id.clone())
        .set("nickname", account.name.clone())
        .set("email", "")
        .set("account_type", account.account_type.code().to_string())
        .set("trial", "0")
        .set("susp_id", "0")
        .set("prepay_only", "0")
        .set("standing", "3")
        .set("use_cloud", "0")
        .set("pass_exp", None::<i32>)
        .set("is_new", 0)
        .set("cookie", details.cookie)
        .set("ip", details.ip)
        .set("minimum_ranked_level", "3")
        .set("leaverthreshold", ".05")
        .set("is_under_24", false)
        .set("is_subaccount", false)
        .set("is_current_subaccount", false)
        .set("icb_url", details.web_base_url)
        .set("auth_hash", details.auth_hash)
        .set("host_time", now.timestamp().to_string())
        .set("chat_url", details.chat_host)
        .set("chat_port", details.chat_port.to_string())
        .set("commenting_url", None::<i32>)
        .set("commenting_port", None::<i32>)
        .set("chatrooms", PhpArray::list(details.chat_channels.iter().cloned()))
        .set("identities", PhpArray::list([PhpArray::list([account.name.clone(), id.clone()])]))
        .set("cafe_id", None::<i32>)
        .set("gca_regular", None::<i32>)
        .set("gca_prime", None::<i32>)
        .set("points", account.gold_coins.to_string())
        .set("mmpoints", account.silver_coins)
        .set("dice_tokens", 100)
        .set("game_tokens", 100)
        .set("season_level", 100)
        .set("creep_level", 100)
        .set("slot_id", "0")
        .set("timestamp", now.timestamp())
        .set("campaign_current_season", "666")
        .set(
            "mmr_rank",
            "1250,1275,1300,1330,1365,1400,1435,1470,1505,1540,1575,1610,1645,1685,1725,1765,1805,1850,1900,1950",
        )
        .set("mute_expiration", 0)
        .set("vested_threshold", 5)
        .set_index(0, true)
        .set("buddy_list", buddies)
        .set("ignored_list", ignored)
        .set("banned_list", banned)
        .set("clan_roster", clan_roster)
        .set("clan_member_info", clan_member_info)
        .set("my_upgrades", upgrades_list())
        .set("selected_upgrades", selected_upgrades(account))
        .set("my_upgrades_info", upgrades_info())
        // CHostClient::ProcessLoginResponse `0x1808DF7C0`
        .set("hero_list", PhpArray::new().set("free", "Hero_Genesis,Hero_Dorin_Tal,Hero_Adeve").set("early_access", ""))
        .set(
            "sec_info",
            PhpArray::new()
                .set("initial_vector", "73088db5e71cfb6d")
                .set("hash_code", "73088db5e71cfb6d43ae0bb4abf095dd43862200")
                .set("key_version", "3e2d"),
        )
        .set("awards_tooltip", awards_tooltip())
        .set("infos", PhpArray::list([data_point(account)]))
        .set(
            "quest_system",
            PhpArray::new().set("error", PhpArray::new().set("quest_status", 0).set("leaderboard_status", 0)),
        )
        .set(
            "account_cloud_storage_info",
            details.cloud,
        )
        .set("notifications", notifications)
}
