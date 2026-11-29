use chrono::{DateTime, TimeZone, Utc};
use tracing::debug;

use super::profile;
use crate::match_stats::{
    self, AccountStats, Counters, Currency, IMMORTAL, MasteryRefusal, MatchRecord, PlayerRecord, Table, TableStats,
};
use crate::php::PhpArray;
use crate::state::AppState;
use crate::store::Account;

pub const HEROES: [&str; 139] = [
    "Hero_Accursed", "Hero_Adrenaline", "Hero_Aluna", "Hero_Andromeda", "Hero_Apex", "Hero_Arachna", "Hero_Armadon",
    "Hero_Artesia", "Hero_Artillery", "Hero_BabaYaga", "Hero_Behemoth", "Hero_Bephelgor", "Hero_Berzerker",
    "Hero_Blitz", "Hero_Bombardier", "Hero_Bubbles", "Hero_Bushwack", "Hero_Calamity", "Hero_Chi", "Hero_Chipper",
    "Hero_Chronos", "Hero_Circe", "Hero_CorruptedDisciple", "Hero_Cthulhuphant", "Hero_Dampeer", "Hero_Deadlift",
    "Hero_Deadwood", "Hero_Defiler", "Hero_Devourer", "Hero_DiseasedRider", "Hero_DoctorRepulsor",
    "Hero_Dreadknight", "Hero_DrunkenMaster", "Hero_DwarfMagi", "Hero_Ebulus", "Hero_Electrician", "Hero_Ellonia",
    "Hero_EmeraldWarden", "Hero_Empath", "Hero_Engineer", "Hero_Fade", "Hero_Fairy", "Hero_FlameDragon",
    "Hero_FlintBeastwood", "Hero_Flux", "Hero_ForsakenArcher", "Hero_Frosty", "Hero_Gauntlet", "Hero_Gemini",
    "Hero_Geomancer", "Hero_Gladiator", "Hero_Goldenveil", "Hero_Grinex", "Hero_Gunblade", "Hero_Hammerstorm",
    "Hero_Hantumon", "Hero_HellDemon", "Hero_Hellbringer", "Hero_Hiro", "Hero_Hunter", "Hero_Hydromancer",
    "Hero_Ichor", "Hero_Javaras", "Hero_Jereziah", "Hero_Kane", "Hero_Kenisis", "Hero_KingKlout", "Hero_Klanx",
    "Hero_Kraken", "Hero_Krixi", "Hero_Kunas", "Hero_Legionnaire", "Hero_Lodestone", "Hero_Magmar", "Hero_Maliken",
    "Hero_Martyr", "Hero_MasterOfArms", "Hero_Midas", "Hero_Mimix", "Hero_Moira", "Hero_Monarch", "Hero_MonkeyKing",
    "Hero_Moraxus", "Hero_Mumra", "Hero_Nitro", "Hero_Nomad", "Hero_Oogie", "Hero_Ophelia", "Hero_Panda",
    "Hero_Parallax", "Hero_Parasite", "Hero_Pearl", "Hero_Pestilence", "Hero_Plant", "Hero_PollywogPriest",
    "Hero_Predator", "Hero_Prisoner", "Hero_Prophet", "Hero_PuppetMaster", "Hero_Pyromancer", "Hero_Ra", "Hero_Rally",
    "Hero_Rampage", "Hero_Ravenor", "Hero_Revenant", "Hero_Rhapsody", "Hero_Riftmage", "Hero_Riptide", "Hero_Rocky",
    "Hero_Salomon", "Hero_SandWraith", "Hero_Sapphire", "Hero_Scar", "Hero_Scout", "Hero_ShadowBlade", "Hero_Shaman",
    "Hero_Shellshock", "Hero_Silhouette", "Hero_SirBenzington", "Hero_Skrap", "Hero_Solstice", "Hero_Soulstealer",
    "Hero_Succubis", "Hero_Taint", "Hero_Tarot", "Hero_Tempest", "Hero_Treant", "Hero_Tremble", "Hero_Tundra",
    "Hero_Valkyrie", "Hero_Vanya", "Hero_Vindicator", "Hero_Voodoo", "Hero_Warchief", "Hero_WitchSlayer",
    "Hero_WolfMan", "Hero_Xalynx", "Hero_Yogi", "Hero_Zephyr",
];

const SEASON: &str = "666";

const AWARD_PRIORITY: [&str; 11] = [
    "awd_mkill", "awd_masst", "awd_mbdmg", "awd_ledth", "awd_mann", "awd_mqk", "awd_lgks", "awd_msd", "awd_mhdd",
    "awd_hcs", "awd_mwk",
];

const AWARD_SUMMARY: [&str; 12] = [
    "mvp", "awd_mann", "awd_mqk", "awd_lgks", "awd_msd", "awd_mkill", "awd_masst", "awd_ledth", "awd_mbdmg", "awd_mwk",
    "awd_mhdd", "awd_hcs",
];

const PUBLIC_COUNTERS: &[&str] = &[
    "secs", "herokills", "heroassists", "deaths", "wards", "smackdown", "concedevotes", "buybacks", "herodmg", "heroexp",
    "herokillsgold", "goldlost2death", "secs_dead", "teamcreepkills", "teamcreepdmg", "teamcreepexp", "teamcreepgold",
    "neutralcreepkills", "neutralcreepdmg", "neutralcreepexp", "neutralcreepgold", "bdmg", "bdmgexp", "razed", "bgold",
    "denies", "exp_denied", "gold", "gold_spent", "exp", "actions", "consumables", "em_played", "time_earning_exp",
    "bloodlust", "doublekill", "triplekill", "quadkill", "annihilation", "ks3", "ks4", "ks5", "ks6", "ks7", "ks8", "ks9",
    "ks10", "ks15", "humiliation", "nemesis", "retribution",
];

const MODE_COUNTERS: &[&str] = &[
    "herokills", "herodmg", "heroexp", "herokillsgold", "heroassists", "deaths", "goldlost2death", "secs_dead",
    "teamcreepkills", "teamcreepdmg", "teamcreepexp", "teamcreepgold", "neutralcreepkills", "neutralcreepdmg",
    "neutralcreepexp", "neutralcreepgold", "bdmg", "bdmgexp", "razed", "bgold", "denies", "exp_denied", "gold",
    "gold_spent", "exp", "actions", "secs", "consumables", "wards", "em_played",
];

const MODE_STREAK_COUNTERS: &[&str] = &[
    "time_earning_exp", "bloodlust", "doublekill", "triplekill", "quadkill", "annihilation", "ks3", "ks4", "ks5", "ks6",
    "ks7", "ks8", "ks9", "ks10", "ks15", "smackdown", "humiliation", "nemesis", "retribution",
];

const MATCH_PLAYER_COUNTERS: &[&str] = &[
    "herokills", "herodmg", "heroexp", "herokillsgold", "heroassists", "deaths", "goldlost2death", "secs_dead",
    "teamcreepkills", "teamcreepdmg", "teamcreepexp", "teamcreepgold", "neutralcreepkills", "neutralcreepdmg",
    "neutralcreepexp", "neutralcreepgold", "bdmg", "bdmgexp", "razed", "bgold", "denies", "exp_denied", "gold",
    "gold_spent", "exp", "actions", "secs", "consumables", "wards", "time_earning_exp", "bloodlust", "doublekill",
    "triplekill", "quadkill", "annihilation", "ks3", "ks4", "ks5", "ks6", "ks7", "ks8", "ks9", "ks10", "ks15",
    "smackdown", "humiliation", "nemesis", "retribution", "used_token",
];

const HERO_FIELDS: [&str; 63] = [
    "ph_used", "ph_wins", "ph_losses", "ph_concedes", "ph_concedevotes", "ph_buybacks", "ph_discos", "ph_kicked",
    "ph_pub_skill", "ph_pub_count", "ph_amm_solo_rating", "ph_amm_solo_count", "ph_amm_team_rating",
    "ph_amm_team_count", "ph_avg_score", "ph_herokills", "ph_herodmg", "ph_heroexp", "ph_herokillsgold",
    "ph_heroassists", "ph_deaths", "ph_goldlost2death", "ph_secs_dead", "ph_teamcreepkills", "ph_teamcreepdmg",
    "ph_teamcreepexp", "ph_teamcreepgold", "ph_neutralcreepkills", "ph_neutralcreepdmg", "ph_neutralcreepexp",
    "ph_neutralcreepgold", "ph_bdmg", "ph_bdmgexp", "ph_razed", "ph_bgold", "ph_denies", "ph_exp_denied", "ph_gold",
    "ph_gold_spent", "ph_exp", "ph_actions", "ph_secs", "ph_consumables", "ph_wards", "ph_time_earning_exp",
    "ph_bloodlust", "ph_doublekill", "ph_triplekill", "ph_quadkill", "ph_annihilation", "ph_ks3", "ph_ks4", "ph_ks5",
    "ph_ks6", "ph_ks7", "ph_ks8", "ph_ks9", "ph_ks10", "ph_ks15", "ph_smackdown", "ph_humiliation", "ph_nemesis",
    "ph_retribution",
];

const UNTRACKED_HERO_FIELDS: [&str; 6] = [
    "ph_pub_skill", "ph_pub_count", "ph_amm_solo_rating", "ph_amm_solo_count", "ph_amm_team_rating", "ph_amm_team_count",
];

const HERO_LIST_FIELDS: [&str; 12] = [
    "used", "wins", "losses", "herokills", "deaths", "heroassists", "teamcreepkills", "denies", "exp", "gold", "actions",
    "time_earning_exp",
];

const KILL_STREAKS: [&str; 9] = ["ks15", "ks10", "ks9", "ks8", "ks7", "ks6", "ks5", "ks4", "ks3"];

const SERVER_FLAG_OFFICIAL: u16 = 1 << 0;
const SERVER_FLAG_NO_LEAVER: u16 = 1 << 2;
const SERVER_FLAG_VERIFIED_ONLY: u16 = 1 << 3;
const SERVER_FLAG_CASUAL: u16 = 1 << 8;
const SERVER_FLAG_GATED: u16 = 1 << 9;
const SERVER_FLAG_AUTO_BALANCE: u16 = 1 << 11;
const SERVER_FLAG_DEV_HEROES: u16 = 1 << 13;
const SERVER_FLAG_HARDCORE: u16 = 1 << 14;

const OTHER_THAN_PUBLIC: [(&str, Table, bool); 4] =
    [("rnk", Table::Ranked, true), ("cs", Table::Casual, true), ("mid", Table::MidWars, false), ("rift", Table::RiftWars, false)];
const OTHER_THAN_RANKED: [(&str, Table, bool); 4] =
    [("acc", Table::Public, true), ("cs", Table::Casual, true), ("mid", Table::MidWars, false), ("rift", Table::RiftWars, false)];
const OTHER_THAN_CASUAL: [(&str, Table, bool); 4] =
    [("acc", Table::Public, true), ("rnk", Table::Ranked, true), ("mid", Table::MidWars, false), ("rift", Table::RiftWars, false)];
const EVERY_MODE: [(&str, Table, bool); 5] = [
    ("acc", Table::Public, true),
    ("rnk", Table::Ranked, true),
    ("cs", Table::Casual, true),
    ("mid", Table::MidWars, false),
    ("rift", Table::RiftWars, false),
];

fn today() -> String {
    Utc::now().format("%m/%d/%Y").to_string()
}

fn datetime(timestamp: i64) -> DateTime<Utc> {
    Utc.timestamp_opt(timestamp, 0).single().unwrap_or_else(Utc::now)
}

fn round2(value: f64) -> f64 {
    (value * 100.0).round() / 100.0
}

fn count(counters: &Counters, key: &str) -> i64 {
    counters.get(key).copied().unwrap_or_default()
}

fn slot_id(account: &Account) -> String {
    account.selected_upgrades.iter().find_map(|item| item.strip_prefix("ai.custom_icon:")).unwrap_or("0").to_string()
}

fn without_clan_tag(nickname: &str) -> &str {
    nickname.rsplit(']').next().unwrap_or(nickname)
}

struct Subject<'a> {
    account: &'a Account,
    nickname: String,
    clan_name: String,
    stats: AccountStats,
}

impl<'a> Subject<'a> {
    fn load(state: &AppState, account: &'a Account) -> Self {
        let (nickname, clan_name) = {
            let store = state.accounts();
            let clan_name = store.clan_of(account).map(|clan| clan.name.clone()).unwrap_or_default();
            (store.name_with_tag(account), clan_name)
        };
        let stats = state.match_stats().account(account.id);
        Self { account, nickname, clan_name, stats }
    }

    fn table(&self, table: Table) -> &TableStats {
        self.stats.get(table)
    }

    fn identity(&self) -> PhpArray {
        PhpArray::new()
            .set("super_id", self.account.id.to_string())
            .set("nickname", self.nickname.clone())
            .set("standing", "3")
            .set("account_type", self.account.account_type.code().to_string())
            .set("account_id", self.account.id.to_string())
    }

    fn clan(&self, out: &mut PhpArray) {
        out.insert("name", self.clan_name.clone());
        out.insert("rank", self.account.clan_tier().name());
    }
}

fn dates(out: &mut PhpArray) {
    out.insert("last_activity", today());
    out.insert("create_date", today());
}

fn counter(table: &TableStats, key: &str) -> String {
    if key == "em_played" { "0".to_string() } else { table.total(key).to_string() }
}

fn counters(out: &mut PhpArray, prefix: &str, table: &TableStats, keys: &[&str]) {
    for key in keys {
        out.insert(format!("{prefix}{key}"), counter(table, key));
    }
}

fn results(out: &mut PhpArray, prefix: &str, table: &TableStats) {
    for (key, value) in [
        ("games_played", table.games_played),
        ("wins", table.wins),
        ("losses", table.losses),
        ("concedes", table.concedes),
        ("concedevotes", table.total("concedevotes")),
        ("buybacks", table.total("buybacks")),
        ("discos", table.discos),
        ("kicked", table.kicked),
    ] {
        out.insert(format!("{prefix}{key}"), value.to_string());
    }
}

fn totals(out: &mut PhpArray, stats: &AccountStats, table: &TableStats) {
    out.insert("discos", stats.total_discos().to_string());
    out.insert("possible_discos", table.games_played.to_string());
    out.insert("games_played", stats.total_games().to_string());
    out.insert("num_bot_games_won", stats.bot_wins().to_string());
    out.insert("total_games_played", stats.total_games() + stats.bot_wins());
    out.insert("total_discos", stats.total_discos());
}

fn other_modes(out: &mut PhpArray, stats: &AccountStats, modes: &[(&str, Table, bool)]) {
    for (prefix, table, with_seconds) in modes {
        let table = stats.get(*table);
        if *with_seconds {
            out.insert(format!("{prefix}_secs"), table.total("secs").to_string());
        }
        out.insert(format!("{prefix}_games_played"), table.games_played.to_string());
        out.insert(format!("{prefix}_discos"), table.discos.to_string());
    }
}

fn favourites(out: &mut PhpArray, table: &TableStats) {
    let mut heroes: Vec<(&str, i64)> = table.heroes.iter().map(|(hero, counters)| (hero.as_str(), count(counters, "used"))).collect();
    heroes.sort_by(|left, right| right.1.cmp(&left.1));
    for index in 0..5 {
        let favourite = heroes.get(index);
        let texture = favourite.map(|(hero, _)| hero.strip_prefix("Hero_").unwrap_or(hero).to_lowercase()).unwrap_or_default();
        let share = match favourite {
            Some((_, used)) if table.games_played > 0 => round2(*used as f64 / table.games_played as f64 * 100.0),
            _ => 0.0,
        };
        let number = index + 1;
        out.insert(format!("favHero{number}"), texture);
        out.insert(format!("favHero{number}Time"), share);
        out.insert(format!("favHero{number}_2"), favourite.map(|(hero, _)| hero.to_string()).unwrap_or_default());
    }
}

fn kda(table: &TableStats) -> String {
    if table.games_played == 0 {
        return "0/0/0".into();
    }
    let games = table.games_played as f64;
    let average = |key: &str| table.total(key) as f64 / games;
    format!("{:.1}/{:.1}/{:.1}", average("herokills"), average("deaths"), average("heroassists"))
}

fn averages(out: &mut PhpArray, table: &TableStats) {
    let games = table.games_played;
    let per_match = |key: &str| if games == 0 { 0.0 } else { round2(table.total(key) as f64 / games as f64) };
    let per_minute = |key: &str, seconds: &str| {
        let seconds = table.total(seconds);
        if seconds == 0 { 0.0 } else { round2(table.total(key) as f64 / (seconds as f64 / 60.0)) }
    };
    out.insert("matchIds", "");
    out.insert("matchDates", "");
    out.insert("k_d_a", kda(table));
    out.insert("avgGameLength", per_match("secs"));
    out.insert("avgXP_min", per_minute("exp", "time_earning_exp"));
    out.insert("avgDenies", per_match("denies"));
    out.insert("avgCreepKills", per_match("teamcreepkills"));
    out.insert("avgNeutralKills", per_match("neutralcreepkills"));
    out.insert("avgActions_min", per_minute("actions", "secs"));
    out.insert("avgWardsUsed", per_match("wards"));
}

fn upgrades(out: &mut PhpArray, account: &Account) {
    out.insert("slot_id", slot_id(account));
    out.insert("my_upgrades", profile::upgrades_list());
    out.insert("selected_upgrades", profile::selected_upgrades(account));
    out.insert("my_upgrades_info", profile::upgrades_info());
}

fn tokens(out: &mut PhpArray) {
    out.insert("dice_tokens", "100");
    out.insert("game_tokens", 100);
    out.insert("season_level", 100);
    out.insert("creep_level", 100);
    out.insert("timestamp", Utc::now().timestamp());
}

fn quest_stats() -> PhpArray {
    PhpArray::new().set("error", PhpArray::new().set("quest_status", 0).set("leaderboard_status", 0))
}

fn con_reward() -> PhpArray {
    PhpArray::new()
        .set("old_lvl", 5)
        .set("curr_lvl", 6)
        .set("next_lvl", 0)
        .set("require_rank", 0)
        .set("need_more_play", 0)
        .set("reward_taken", 0)
        .set("percentage_before", "0.92")
        .set("percentage", "1.00")
}

fn season(out: &mut PhpArray, prefix: &str, table: &TableStats) {
    out.insert(format!("prev_seasons_{prefix}_games_played"), 0);
    out.insert(format!("prev_seasons_{prefix}_discos"), 0);
    out.insert(format!("latest_season_{prefix}_games_played"), table.games_played.to_string());
    out.insert(format!("latest_season_{prefix}_discos"), table.discos.to_string());
    out.insert(format!("curr_season_{prefix}_games_played"), table.games_played.to_string());
    out.insert(format!("curr_season_{prefix}_discos"), table.discos.to_string());
}

fn season_results(out: &mut PhpArray, prefix: &str, table: &TableStats) {
    out.insert(format!("{prefix}_wins"), table.wins.to_string());
    out.insert(format!("{prefix}_losses"), table.losses.to_string());
}

fn finish(out: PhpArray) -> PhpArray {
    out.set("vested_threshold", 5).set_index(0, true)
}

fn player(subject: &Subject) -> PhpArray {
    let table = subject.table(Table::Public);
    let mut out = subject.identity().set("level", "1").set("level_exp", 0);
    dates(&mut out);
    subject.clan(&mut out);
    for (key, value) in [
        ("wins", table.wins),
        ("losses", table.losses),
        ("games_played", table.games_played),
        ("discos", table.discos),
        ("concedes", table.concedes),
        ("kicked", table.kicked),
    ] {
        out.insert(format!("acc_{key}"), value.to_string());
    }
    counters(&mut out, "acc_", table, PUBLIC_COUNTERS);
    out.insert("acc_pub_skill", format!("{:.3}", table.rating));
    totals(&mut out, &subject.stats, table);
    other_modes(&mut out, &subject.stats, &OTHER_THAN_PUBLIC);
    favourites(&mut out, table);
    upgrades(&mut out, subject.account);
    averages(&mut out, table);
    tokens(&mut out);
    finish(out)
}

fn matchmaking(subject: &Subject, kind: Table, prefix: &str, others: &[(&str, Table, bool)]) -> PhpArray {
    let table = subject.table(kind);
    let games = table.games_played.to_string();
    let mut out = subject.identity();
    results(&mut out, prefix, table);
    for (key, value) in [
        ("amm_solo_rating", "1500.000".to_string()),
        ("amm_solo_count", "0".to_string()),
        ("amm_solo_conf", "0.00".to_string()),
        ("amm_solo_prov", "0".to_string()),
        ("amm_solo_pset", "0".to_string()),
        ("amm_team_rating", format!("{:.3}", table.rating)),
        ("amm_team_count", games.clone()),
        ("amm_team_conf", "0.00".to_string()),
        ("amm_team_prov", games),
        ("amm_team_pset", "127".to_string()),
    ] {
        out.insert(format!("{prefix}{key}"), value);
    }
    counters(&mut out, prefix, table, MODE_COUNTERS);
    for (key, value) in [("level", "1"), ("level_exp", "0"), ("min_exp", "0"), ("max_exp", "0")] {
        out.insert(format!("{prefix}{key}"), value);
    }
    counters(&mut out, prefix, table, MODE_STREAK_COUNTERS);
    out.insert("level", "1");
    out.insert("level_exp", 0);
    totals(&mut out, &subject.stats, table);
    other_modes(&mut out, &subject.stats, others);
    dates(&mut out);
    subject.clan(&mut out);
    favourites(&mut out, table);
    out.insert("dice_tokens", "100");
    out.insert("season_level", 100);
    out.insert("slot_id", slot_id(subject.account));
    out.insert("my_upgrades", profile::upgrades_list());
    out.insert("selected_upgrades", profile::selected_upgrades(subject.account));
    out.insert("game_tokens", 100);
    out.insert("my_upgrades_info", profile::upgrades_info());
    out.insert("creep_level", 100);
    out.insert("timestamp", Utc::now().timestamp());
    averages(&mut out, table);
    out.insert("quest_stats", quest_stats());
    season(&mut out, "cam", &subject.stats.ranked);
    season_results(&mut out, "cam", &subject.stats.ranked);
    season(&mut out, "cam_cs", &subject.stats.casual);
    season_results(&mut out, "cam_cs", &subject.stats.casual);
    out.insert("con_reward", con_reward());
    finish(out)
}

fn campaign(subject: &Subject, casual: bool) -> PhpArray {
    let table = subject.table(if casual { Table::Casual } else { Table::Ranked });
    let prefix = if casual { "cam_cs_" } else { "cam_" };
    let rating = format!("{:.2}", table.rating);
    let games = table.games_played.to_string();
    let mut out = subject.identity().set("level", "1").set("level_exp", 0);
    dates(&mut out);
    out.insert("season", SEASON);
    subject.clan(&mut out);
    results(&mut out, prefix, table);
    for (key, value) in [
        ("amm_solo_rating", rating.clone()),
        ("amm_solo_count", games.clone()),
        ("amm_solo_conf", "0.00".to_string()),
        ("amm_solo_prov", "0".to_string()),
        ("amm_solo_pset", "0".to_string()),
        ("amm_team_rating", rating),
        ("amm_team_count", games),
        ("amm_team_conf", "0.00".to_string()),
        ("amm_team_prov", "0".to_string()),
        ("amm_team_pset", "0".to_string()),
    ] {
        out.insert(format!("{prefix}{key}"), value);
    }
    counters(&mut out, prefix, table, MODE_COUNTERS);
    out.insert(format!("{prefix}level"), "1");
    out.insert(format!("{prefix}level_exp"), "0");
    if !casual {
        out.insert(format!("{prefix}min_exp"), "0");
        out.insert(format!("{prefix}max_exp"), "0");
    }
    counters(&mut out, prefix, table, MODE_STREAK_COUNTERS);
    totals(&mut out, &subject.stats, table);
    other_modes(&mut out, &subject.stats, &EVERY_MODE);
    let ranking = (match_stats::medal(table.rating) >= IMMORTAL).then_some(1);
    out.insert("highest_level_current", table.highest_medal.to_string());
    out.insert("highest_ranking", ranking);
    out.insert("current_level", table.medal().to_string());
    out.insert("current_ranking", ranking);
    out.insert("level_percent", 0.0);
    out.insert("season_id", SEASON);
    if !casual {
        season(&mut out, "cam", &subject.stats.ranked);
    }
    season(&mut out, "cam_cs", &subject.stats.casual);
    if !casual {
        season_results(&mut out, "cam_cs", &subject.stats.casual);
    }
    out.insert("con_reward", con_reward());
    favourites(&mut out, table);
    upgrades(&mut out, subject.account);
    averages(&mut out, table);
    tokens(&mut out);
    out.insert("quest_stats", quest_stats());
    finish(out)
}

fn mastery(subject: &Subject) -> PhpArray {
    let mastery = &subject.stats.mastery;
    let heroes = PhpArray::list(HEROES.iter().filter_map(|hero| {
        let experience = mastery.experience(hero);
        (experience > 0).then(|| PhpArray::new().set("heroname", *hero).set("exp", experience))
    }));
    let rewards = PhpArray::list(match_stats::mastery_rewards().map(|reward| {
        let product = PhpArray::new()
            .set("product_id", reward.product_id)
            .set("product_name", reward.displayed_product_name())
            .set("product_local_content", reward.product_resource)
            .set("quantity", reward.quantity)
            .set("points", reward.currency.gold)
            .set("mmpoints", reward.currency.silver)
            .set("tickets", reward.currency.tickets);
        PhpArray::new().set("level", reward.level).set("alreadygot", mastery.claimed(reward.level)).set("reward", product)
    }));
    let out = PhpArray::new()
        .set("account_id", subject.account.id.to_string())
        .set("nickname", subject.nickname.clone())
        .set("name", subject.clan_name.clone())
        .set("rank", subject.account.clan_tier().name())
        .set("standing", "3")
        .set("create_date", today())
        .set("last_activity", today())
        .set("selected_upgrades", profile::selected_upgrades(subject.account))
        .set("level", 1)
        .set("level_exp", 0)
        .set("mastery_info", heroes)
        .set("mastery_rewards", rewards);
    finish(out)
}

pub fn show_stats(state: &AppState, account: &Account, table: &str, is_casual: bool) -> PhpArray {
    let subject = Subject::load(state, account);
    match table {
        "player" => player(&subject),
        "ranked" => matchmaking(&subject, Table::Ranked, "rnk_", &OTHER_THAN_RANKED),
        "casual" => matchmaking(&subject, Table::Casual, "cs_", &OTHER_THAN_CASUAL),
        "campaign" => campaign(&subject, false),
        "campaign_casual" => campaign(&subject, true),
        "campaign_history" | "history" => campaign(&subject, is_casual),
        "mastery" => mastery(&subject),
        _ => finish(PhpArray::new()),
    }
}

pub fn simple_stats(state: &AppState, account: &Account) -> PhpArray {
    let subject = Subject::load(state, account);
    let season = |table: &TableStats| {
        PhpArray::new()
            .set("wins", table.wins)
            .set("losses", table.losses)
            .set("win_streak", 0)
            .set("is_placement", i32::from(table.in_placement()))
            .set("current_level", table.medal())
    };
    let mut awards: Vec<(&str, i64)> = AWARD_PRIORITY.iter().map(|award| (*award, subject.stats.award(award))).collect();
    awards.sort_by(|left, right| right.1.cmp(&left.1));
    awards.truncate(4);
    let avatars = super::items::owned_count_with_prefix("aa");
    let out = PhpArray::new()
        .set("nickname", subject.nickname.clone())
        .set("account_id", account.id.to_string())
        .set("level", 1)
        .set("level_exp", 0)
        .set("avatar_num", avatars as i64)
        .set("hero_num", HEROES.len() as i64)
        .set("total_played", subject.stats.total_games())
        .set("season_id", 666)
        .set("season_level", 100)
        .set("creep_level", 100)
        .set("season_normal", season(&subject.stats.ranked))
        .set("season_casual", season(&subject.stats.casual))
        .set("mvp_num", subject.stats.award("mvp"))
        .set("award_top4_name", PhpArray::list(awards.iter().map(|(name, _)| *name)))
        .set("award_top4_num", PhpArray::list(awards.iter().map(|(_, count)| *count)))
        .set("slot_id", slot_id(account))
        .set("my_upgrades", profile::upgrades_list())
        .set("selected_upgrades", profile::selected_upgrades(account))
        .set("my_upgrades_info", profile::upgrades_info())
        .set("dice_tokens", 100)
        .set("game_tokens", 100)
        .set("timestamp", Utc::now().timestamp());
    finish(out)
}

pub fn award_summary(state: &AppState, account: &Account) -> PhpArray {
    let stats = state.match_stats().account(account.id);
    let mut out = PhpArray::new().set("account_id", account.id.to_string());
    for award in AWARD_SUMMARY {
        out.insert(award, stats.award(award).to_string());
    }
    finish(out)
}

fn hero_fields(out: &mut PhpArray, prefix: &str, counters: Option<&Counters>) {
    for field in HERO_FIELDS {
        let value = match counters {
            None => 0,
            Some(_) if UNTRACKED_HERO_FIELDS.contains(&field) => 0,
            Some(counters) if field == "ph_avg_score" => {
                let used = count(counters, "used");
                if used > 0 { count(counters, "score") / used } else { 0 }
            }
            Some(counters) => count(counters, field.strip_prefix("ph_").unwrap_or(field)),
        };
        out.insert(format!("{prefix}{field}"), value.to_string());
    }
}

pub fn hero_stats(state: &AppState, account: &Account, hero: &str) -> PhpArray {
    let stats = state.match_stats().account(account.id);
    let mut out = PhpArray::new().set("success", 1).set("errors", "");
    for (prefix, table) in [("rnk_", Table::Ranked), ("cs_", Table::Casual), ("", Table::Public)] {
        hero_fields(&mut out, prefix, stats.get(table).hero(hero).map(|(_, counters)| counters));
    }
    finish(out)
}

pub fn campaign_hero_stats(state: &AppState, account: &Account, hero: &str, casual: bool) -> PhpArray {
    let (stats, hero_id) = {
        let store = state.match_stats();
        (store.account(account.id), store.hero_product_id(account.id, hero))
    };
    let mut out = PhpArray::new();
    if let Some((_, counters)) = stats.get(if casual { Table::Casual } else { Table::Ranked }).hero(hero) {
        out.insert("season", SEASON);
        out.insert("account_id", account.id.to_string());
        out.insert("hero_id", hero_id.to_string());
        hero_fields(&mut out, if casual { "cam_cs_" } else { "cam_" }, Some(counters));
    }
    finish(out)
}

pub fn all_hero_stats(state: &AppState, account: &Account) -> PhpArray {
    let stats = state.match_stats().account(account.id);
    let list = |table: Table, prefix: &str| {
        PhpArray::list(stats.get(table).heroes.iter().map(|(hero, counters)| {
            let mut entry = PhpArray::new().set("cli_name", hero.clone());
            for field in HERO_LIST_FIELDS {
                entry.insert(format!("{prefix}{field}"), count(counters, field).to_string());
            }
            entry
        }))
    };
    let lists = PhpArray::new()
        .set("ranked", list(Table::Ranked, "rnk_ph_"))
        .set("casual", list(Table::Casual, "cs_ph_"))
        .set("campaign", list(Table::Ranked, "cam_ph_"))
        .set("campaign_casual", list(Table::Casual, "csc_ph_"));
    finish(PhpArray::new().set("all_hero_stats", lists))
}

pub fn hero_usage(state: &AppState, sort: &str) -> PhpArray {
    let usage = state.match_stats().hero_usage();
    let total_use: i64 = usage.iter().map(|(_, wins, losses)| wins + losses).sum();
    let percent = |part: i64, whole: i64| if whole > 0 { part as f64 / whole as f64 * 100.0 } else { 0.0 };
    let mut rows: Vec<(String, i64, i64, i64, f64, f64, f64)> = usage
        .into_iter()
        .map(|(hero, wins, losses)| {
            let uses = wins + losses;
            (hero, wins, losses, uses, percent(uses, total_use), percent(wins, uses), percent(losses, uses))
        })
        .collect();
    if rows.is_empty() {
        rows = HEROES.iter().map(|hero| (hero.to_string(), 0, 0, 0, 0.0, 0.0, 0.0)).collect();
    }
    match sort {
        "win" => rows.sort_by(|left, right| right.5.total_cmp(&left.5)),
        "loss" => rows.sort_by(|left, right| right.6.total_cmp(&left.6)),
        _ => rows.sort_by(|left, right| right.3.cmp(&left.3).then(right.1.cmp(&left.1))),
    }
    let data = rows
        .iter()
        .map(|(hero, wins, losses, uses, use_share, win_share, loss_share)| {
            format!("{hero}|{use_share:.1}|{win_share:.1}|{loss_share:.1}|{uses}|{wins}|{losses}")
        })
        .collect::<Vec<_>>()
        .join("`");
    finish(PhpArray::new().set("success", 1).set("errors", "").set("total_use", total_use).set("data", data))
}

pub fn match_history(state: &AppState, account: &Account, limit: usize) -> PhpArray {
    let mut out = PhpArray::new();
    let store = state.match_stats();
    for (index, (record, player)) in store.matches_for(account.id, limit).into_iter().enumerate() {
        out.insert(
            format!("m{index}"),
            PhpArray::new()
                .set("match_id", record.match_id.to_string())
                .set("wins", player.int("wins").to_string())
                .set("team", player.int("team").to_string())
                .set("herokills", player.int("herokills").to_string())
                .set("deaths", player.int("deaths").to_string())
                .set("heroassists", player.int("heroassists").to_string())
                .set("hero_id", player.int("hero_id").to_string())
                .set("secs", player.int("secs").to_string())
                .set("map", record.map.clone())
                .set("mdt", datetime(record.recorded).format("%Y-%m-%d %H:%M:%S").to_string())
                .set("hero_cli_name", player.hero.clone()),
        );
    }
    drop(store);
    finish(out)
}

pub fn last_matches(state: &AppState, nickname: &str, host_time: &str) -> PhpArray {
    let mut last = PhpArray::new();
    if let Some(account) = state.account_by_name(without_clan_tag(nickname)) {
        let match_ids: Vec<i32> = state.match_stats().matches_for(account.id, 50).into_iter().map(|(record, _)| record.match_id).collect();
        for match_id in match_ids {
            last.insert_index(match_id.into(), match_id.to_string());
        }
    }
    PhpArray::new().set("last_stats", last).set("hosttime", host_time)
}

fn mode_code(game_mode: &str) -> &'static str {
    let normalised: String = game_mode.chars().filter(char::is_ascii_alphanumeric).collect::<String>().to_ascii_lowercase();
    match normalised.strip_prefix("mode").unwrap_or(&normalised) {
        "normal" | "nm" => "nm",
        "allpick" | "ap" => "ap",
        "singledraft" | "sd" => "sd",
        "randomdraft" | "rd" => "rd",
        "deathmatch" | "dm" => "dm",
        "banningdraft" | "bd" => "bd",
        "banningpick" | "bp" => "bp",
        "allrandom" | "ar" => "ar",
        "captainsdraft" | "cd" => "cd",
        "captainsmode" | "cm" => "cm",
        "lockpick" | "lp" => "lp",
        "blindban" | "bb" => "bb",
        "botmatch" | "bm" => "bm",
        "forcepick" | "fp" => "fp",
        "krosmode" | "km" => "km",
        "solodiffhero" | "sm" => "sm",
        "solosamehero" | "ss" => "ss",
        "heroban" | "hb" => "hb",
        "midwarsbeta" | "mwb" => "mwb",
        _ => "",
    }
}

fn best_player(players: &[PlayerRecord], key: &str) -> Option<i32> {
    players
        .iter()
        .filter(|player| player.int(key) > 0)
        .min_by(|left, right| right.int(key).cmp(&left.int(key)).then(right.int("exp").cmp(&left.int("exp"))))
        .map(|player| player.account_id)
}

fn award(record: &MatchRecord, key: &str) -> String {
    let submitted = record.award_recipient(key);
    let recipient = match key {
        _ if submitted > 0 => submitted,
        "awd_lgks" => KILL_STREAKS.iter().find_map(|streak| best_player(&record.players, streak)).unwrap_or(-1),
        "awd_mwk" => best_player(&record.players, "wards").unwrap_or(-1),
        _ => submitted,
    };
    recipient.to_string()
}

fn match_summary(record: &MatchRecord, file_host: &str) -> PhpArray {
    let flag = |bit: u16| i32::from(record.server_flags & bit != 0);
    let mode = mode_code(&record.game_mode);
    let is_mode = |code: &str| i32::from(mode == code);
    let recorded = datetime(record.recorded);
    let file_size = record.int("file_size").max(0);
    let private = i32::from(!record.players.is_empty() && record.players.iter().all(|player| player.int("pub_count") == 0));
    let url = format!("http://{file_host}/replays/{}/M{}.honreplay", record.server_id, record.match_id);
    let mut summary = PhpArray::new()
        .set("match_id", record.match_id)
        .set("server_id", record.server_id)
        .set("name", record.server_name.clone())
        .set("map", record.map.clone())
        .set("map_version", record.text("map_version"))
        .set("time_played", record.time_played)
        .set("file_host", file_host)
        .set("file_size", file_size)
        .set("file_name", record.text("file_name"))
        .set("c_state", record.int("c_state"))
        .set("version", record.text("version"))
        .set("avgpsr", record.int("avgpsr"))
        .set("date", recorded.format("%d/%m/%Y").to_string())
        .set("time", recorded.format("%H:%M:%S").to_string())
        .set("mname", record.match_name.clone())
        .set("class", i32::from(record.arranged_match_type))
        .set("private", private);
    for code in ["nm", "sd", "rd", "dm", "bd", "bp", "ar", "cd", "cm", "lp", "bb", "bm"] {
        summary.insert(code, is_mode(code));
    }
    summary.insert(
        "km",
        match mode {
            "km" => 1,
            "sm" => 2,
            "ss" => 3,
            "hb" => 4,
            "mwb" => 5,
            _ => 0,
        },
    );
    summary.insert("league", 0);
    summary.insert("max_players", record.max_players);
    summary.insert("tier", 0);
    for (key, value) in [
        ("no_repick", 0),
        ("no_agi", 0),
        ("drp_itm", 0),
        ("no_timer", 0),
        ("rev_hs", 0),
        ("no_swap", 0),
        ("no_int", 0),
        ("alt_pick", 0),
        ("veto", 0),
        ("shuf", 0),
        ("no_str", 0),
        ("no_pups", 0),
        ("dup_h", 0),
        ("ap", is_mode("ap")),
        ("br", 0),
        ("em", 0),
        ("cas", flag(SERVER_FLAG_CASUAL)),
        ("rs", 0),
        ("nl", flag(SERVER_FLAG_NO_LEAVER)),
        ("officl", flag(SERVER_FLAG_OFFICIAL)),
        ("no_stats", 0),
        ("ab", flag(SERVER_FLAG_AUTO_BALANCE)),
        ("hardcore", flag(SERVER_FLAG_HARDCORE)),
        ("dev_heroes", flag(SERVER_FLAG_DEV_HEROES)),
        ("verified_only", flag(SERVER_FLAG_VERIFIED_ONLY)),
        ("gated", flag(SERVER_FLAG_GATED)),
        ("rapidfire", 0),
        ("bots", is_mode("bm")),
        ("fp", is_mode("fp")),
        ("sm", is_mode("sm")),
        ("ss", is_mode("ss")),
        ("mwb", is_mode("mwb")),
    ] {
        summary.insert(key, value);
    }
    summary = summary
        .set("timestamp", record.recorded)
        .set("url", url.clone())
        .set("size", file_size)
        .set("dir", format!("/replays/{}", record.server_id))
        .set("s3_url", url)
        .set("winning_team", record.winning_team.to_string())
        .set("gamemode", record.game_mode.clone())
        .set("mvp", record.award_recipient("mvp").to_string());
    for key in [
        "awd_mann", "awd_mqk", "awd_lgks", "awd_msd", "awd_mkill", "awd_masst", "awd_ledth", "awd_mbdmg", "awd_mwk",
        "awd_mhdd", "awd_hcs",
    ] {
        summary.insert(key, award(record, key));
    }
    summary
}

fn season_progress(record: &MatchRecord, player: &PlayerRecord, stats: &AccountStats) -> PhpArray {
    let season_table = matches!(record.table, Table::Ranked | Table::Casual).then(|| stats.get(record.table));
    let change = player.ranked_rating_change();
    let medal_of = |table: &TableStats, rating: f64| if table.in_placement() { 0 } else { match_stats::medal(rating) };
    let mut progress = PhpArray::new().set("account_id", player.account_id).set("match_id", record.match_id);
    match season_table {
        Some(table) => {
            let before = table.rating - change;
            progress = progress
                .set("is_casual", if record.table == Table::Casual { "1" } else { "0" })
                .set("mmr_before", before.to_string())
                .set("mmr_after", table.rating.to_string())
                .set("medal_before", medal_of(table, before).to_string())
                .set("medal_after", medal_of(table, table.rating).to_string());
        }
        None => {
            progress = progress
                .set("is_casual", "0")
                .set("mmr_before", "0")
                .set("mmr_after", "0")
                .set("medal_before", "0")
                .set("medal_after", "0");
        }
    }
    let placement = season_table.and_then(|table| table.placement.clone()).unwrap_or_default();
    let ranking = season_table.filter(|table| match_stats::medal(table.rating) >= IMMORTAL).map(|_| "1");
    progress
        .set("season", SEASON)
        .set("placement_matches", placement.len() as i64)
        .set("placement_wins", placement)
        .set("ranking", ranking)
}

fn match_player(record: &MatchRecord, player: &PlayerRecord, stats: &AccountStats) -> PhpArray {
    let current = stats.get(record.table);
    let mut entry = PhpArray::new()
        .set("match_id", record.match_id)
        .set("account_id", player.account_id)
        .set("nickname", player.nickname.clone())
        .set("clan_id", player.clan_id.to_string())
        .set("hero_id", player.int("hero_id").to_string())
        .set("position", player.int("position").to_string())
        .set("team", player.int("team").to_string())
        .set("level", player.int("level").to_string())
        .set("wins", current.wins.to_string())
        .set("losses", current.losses.to_string())
        .set("concedes", current.concedes.to_string())
        .set("concedevotes", player.int("concedevotes").to_string())
        .set("buybacks", player.int("buybacks").to_string())
        .set("discos", current.discos.to_string())
        .set("kicked", current.kicked.to_string())
        .set("pub_skill", stats.public.rating.to_string())
        .set("pub_count", stats.public.games_played.to_string())
        .set("amm_solo_rating", stats.ranked.rating.to_string())
        .set("amm_solo_count", stats.ranked.games_played.to_string())
        .set("amm_team_rating", stats.ranked.rating.to_string())
        .set("amm_team_count", stats.ranked.games_played.to_string())
        .set("avg_score", format!("{:.2}", current.performance_score() as f64));
    for key in MATCH_PLAYER_COUNTERS {
        entry.insert(*key, player.int(key).to_string());
    }
    entry.insert("cli_name", player.hero.clone());
    entry.insert("tag", player.clan_tag.clone());
    entry.insert("alt_avatar_name", player.text("alt_avatar_name"));
    entry.insert("campaign_info", season_progress(record, player, stats));
    for index in 0..10 {
        let key = format!("gameplaystat{index}");
        let value = player.float(&key).to_string();
        entry.insert(key, value);
    }
    entry
}

fn performance(entry: &mut PhpArray, record: &MatchRecord, player: &PlayerRecord, stats: &AccountStats) {
    let current = stats.get(record.table);
    let change = player.ranked_rating_change();
    let finished = player.int("discos") == 0;
    let benefit = player.int("benefit");
    let victory = |win: i64, loss: i64| match (finished, player.int("wins") == 1, player.int("losses") == 1) {
        (true, true, _) => win * benefit,
        (true, false, true) => loss * benefit,
        _ => 0,
    };
    let bonus = |amount: i64, key: &str| if finished { amount * player.int(key) } else { 0 };
    for (key, value) in [
        ("perf_amm_team_rating", format!("{:.2}", stats.ranked.rating - change)),
        ("perf_amm_team_rating_delta", format!("{change:.2}")),
        ("perf_victory_exp", victory(30, 10).to_string()),
        ("perf_victory_gc", victory(10, 5).to_string()),
        ("perf_first_exp", "0".to_string()),
        ("perf_first_gc", "0".to_string()),
        ("perf_quick_exp", "0".to_string()),
        ("perf_quick_gc", "0".to_string()),
        ("perf_consec_played", "0".to_string()),
        ("perf_consec_exp", "0".to_string()),
        ("perf_consec_gc", "0".to_string()),
        ("perf_annihilation_exp", bonus(50 * benefit, "annihilation").to_string()),
        ("perf_annihilation_gc", bonus(10 * benefit, "annihilation").to_string()),
        ("perf_bloodlust_exp", bonus(10 * benefit, "bloodlust").to_string()),
        ("perf_bloodlust_gc", bonus(5 * benefit, "bloodlust").to_string()),
        ("perf_ks15_exp", bonus(35, "ks15").to_string()),
        ("perf_ks15_gc", bonus(10 * benefit, "ks15").to_string()),
        ("perf_social_bonus_gc", "0".to_string()),
        ("perf_wins", current.wins.to_string()),
        ("perf_wins_delta", player.int("wins").to_string()),
        ("perf_wins_gc", "0".to_string()),
        ("perf_herokills", current.total("herokills").to_string()),
        ("perf_herokills_delta", player.int("herokills").to_string()),
        ("perf_herokills_gc", "0".to_string()),
        ("perf_heroassists", current.total("heroassists").to_string()),
        ("perf_heroassists_delta", player.int("heroassists").to_string()),
        ("perf_heroassists_gc", "0".to_string()),
        ("perf_wards", current.total("wards").to_string()),
        ("perf_wards_delta", player.int("wards").to_string()),
        ("perf_wards_gc", "0".to_string()),
        ("perf_smackdown", current.total("smackdown").to_string()),
        ("perf_smackdown_delta", player.int("smackdown").to_string()),
        ("perf_smackdown_gc", "0".to_string()),
        ("perf_level", "1".to_string()),
        ("perf_level_exp", "0".to_string()),
        ("perf_level_delta", player.int("exp").to_string()),
        ("perf_level_gc", "0".to_string()),
        ("perf_legacy_gc", "0".to_string()),
        ("perf_multiplier_mmpoints", "0".to_string()),
        ("perf_multiplier_exp", "0".to_string()),
    ] {
        entry.insert(key, value);
    }
}

fn inventory(record: &MatchRecord, player: &PlayerRecord) -> PhpArray {
    let mut entry = PhpArray::new().set("account_id", player.account_id).set("match_id", record.match_id);
    for slot in 0..6 {
        entry.insert(format!("slot_{}", slot + 1), player.inventory.get(slot).cloned());
    }
    entry
}

fn match_mastery(requester: Option<(&PlayerRecord, &AccountStats)>, can_boost: bool) -> PhpArray {
    let progression = requester.and_then(|(player, _)| player.mastery).unwrap_or_default();
    let (boosts, super_boosts) = requester.map(|(_, stats)| (stats.mastery.boosts, stats.mastery.super_boosts)).unwrap_or_default();
    let can_boost = requester.is_some() && can_boost;
    PhpArray::new()
        .set("cli_name", requester.map(|(player, _)| player.hero.clone()).unwrap_or_default())
        .set("mastery_exp_original", progression.experience_after_match())
        .set("mastery_exp_match", progression.match_experience)
        .set("mastery_exp_bonus", 0)
        .set("mastery_exp_boost", progression.boost_experience)
        .set("mastery_exp_super_boost", progression.super_boost_experience)
        .set("mastery_exp_heroes_count", progression.heroes_at_maximum)
        .set("mastery_exp_heroes_addon", progression.bonus_experience)
        .set("mastery_exp_to_boost", progression.regular_boost_experience())
        .set("mastery_exp_event", 0)
        .set("mastery_canboost", can_boost)
        .set("mastery_super_canboost", can_boost)
        .set("mastery_boost_product_id", match_stats::MASTERY_BOOST_PRODUCT)
        .set("mastery_super_boost_product_id", match_stats::SUPER_MASTERY_BOOST_PRODUCT)
        .set("mastery_boostnum", boosts)
        .set("mastery_super_boostnum", super_boosts)
}

pub fn match_stats(state: &AppState, account: &Account, match_id: i32, file_host: &str) -> Option<PhpArray> {
    let (record, stats, can_boost) = {
        let store = state.match_stats();
        let record = store.match_record(match_id)?.clone();
        let stats: Vec<AccountStats> = record.players.iter().map(|player| store.account(player.account_id)).collect();
        let can_boost = store.mastery_boost_refusal(account.id, match_id).is_none();
        (record, stats, can_boost)
    };
    let mut players = PhpArray::new();
    let mut inventories = PhpArray::new();
    for (player, player_stats) in record.players.iter().zip(&stats) {
        let mut entry = match_player(&record, player, player_stats);
        if player.account_id == account.id {
            performance(&mut entry, &record, player, player_stats);
        }
        players.insert_index(player.account_id.into(), entry);
        inventories.insert_index(player.account_id.into(), inventory(&record, player));
    }
    let requester = record.players.iter().zip(&stats).find(|(player, _)| player.account_id == account.id);
    let keyed = |value: PhpArray| {
        let mut map = PhpArray::new();
        map.insert_index(match_id.into(), value);
        map
    };
    let out = PhpArray::new()
        .set("points", account.gold_coins.to_string())
        .set("mmpoints", account.silver_coins.to_string())
        .set("match_summ", keyed(match_summary(&record, file_host)))
        .set("match_player_stats", keyed(players))
        .set("inventory", keyed(inventories))
        .set("match_mastery", match_mastery(requester, can_boost))
        .set("dice_tokens", 100)
        .set("game_tokens", 100)
        .set("season_level", 100)
        .set("creep_level", 100)
        .set("my_upgrades", profile::upgrades_list())
        .set("my_upgrades_info", profile::upgrades_info())
        .set("selected_upgrades", profile::selected_upgrades(account))
        .set("slot_id", slot_id(account))
        .set("timestamp", Utc::now().timestamp())
        .set("quest_system", quest_stats())
        .set("season_system", PhpArray::new().set("drop_diamonds", 0).set("cur_diamonds", 0).set("box_price", PhpArray::new()))
        .set("con_reward", con_reward());
    Some(finish(out))
}

pub fn reset_stats(state: &AppState, account: &Account, flag: impl Fn(&str) -> bool, password_md5: &str) -> serde_json::Value {
    let refuse = |reason: &str| serde_json::json!({ "success": false, "errors": reason });
    if !password_md5.is_empty() && !account.check_password_md5(password_md5) {
        return refuse("wrong password");
    }
    let mut tables = Vec::new();
    let mut ratings = Vec::new();
    for (key, table) in [("public", Table::Public), ("midwars", Table::MidWars), ("connormalstats", Table::Ranked), ("concasualstats", Table::Casual)] {
        if flag(key) {
            tables.push(table);
        }
    }
    for (key, table) in [("psr", Table::Public), ("mmmidwars", Table::MidWars)] {
        if flag(key) {
            ratings.push(table);
        }
    }
    if tables.is_empty() && ratings.is_empty() {
        return refuse("no options provided");
    }
    if let Err(error) = state.match_stats().reset_stats(account.id, &tables, &ratings) {
        tracing::warn!("could not reset the stats of {}: {error:#}", account.name);
        return refuse("internal error");
    }
    tracing::info!("{} reset stats {tables:?} and ratings {ratings:?}", account.name);
    serde_json::json!({ "success": true })
}

pub fn account_mastery(state: &AppState, account: &Account) -> PhpArray {
    let mastery = state.match_stats().account(account.id).mastery;
    let info = HEROES.iter().map(|hero| format!("{hero},{}", mastery.experience(hero))).collect::<Vec<_>>().join(",");
    PhpArray::new()
        .set("error_code", 0)
        .set("error_msg", "")
        .set("account_id", account.id)
        .set("mastery_info", info)
}

fn mastery_result(code: i32, message: &str) -> PhpArray {
    PhpArray::new().set("error_code", code).set("error_msg", message)
}

fn mastery_outcome(state: &AppState, account: &Account, outcome: Result<Currency, MasteryRefusal>) -> PhpArray {
    match outcome {
        Ok(reward) => {
            reward.grant(state, account.id);
            mastery_result(0, "")
        }
        Err(refusal) => {
            debug!("mastery request from {} refused with code {}: {}", account.name, refusal.code, refusal.message);
            mastery_result(refusal.code, &refusal.message)
        }
    }
}

pub fn take_mastery_reward(state: &AppState, account: &Account, level: &str) -> PhpArray {
    let Ok(level) = level.trim().parse::<i32>() else {
        return mastery_result(2, "Invalid Value For Form Parameter \"level\"");
    };
    let outcome = state.match_stats().take_mastery_reward(account.id, level);
    mastery_outcome(state, account, outcome)
}

pub fn boost_match_mastery(state: &AppState, account: &Account, match_id: &str, is_super_boost: &str) -> PhpArray {
    let Ok(match_id) = match_id.trim().parse::<i32>() else {
        return mastery_result(2, "Invalid Value For Form Parameter \"match_id\"");
    };
    let super_boost = match is_super_boost.trim() {
        "0" => false,
        "1" => true,
        _ => return mastery_result(2, "Invalid Value For Form Parameter \"is_super_boost\""),
    };
    let outcome = state.match_stats().boost_mastery(account.id, match_id, super_boost);
    mastery_outcome(state, account, outcome)
}
