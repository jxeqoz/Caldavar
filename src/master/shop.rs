use std::sync::LazyLock;

use rand::RngExt;
use tracing::info;

use super::items::{self, Item};
use crate::php::PhpArray;
use crate::state::AppState;
use crate::store::{Account, Redeem};

const PLINKO_GOLD_COST: i64 = 50;
const PLINKO_TICKET_COST: i64 = 100;
const PLINKO_TIER_ORDER: [i32; 6] = [5, 3, 4, 1, 6, 2];
const PLINKO_LAST_UPDATE: &str = "1502806719,1639282922,1639282923,1639282922,1502424000,1639282922";
const PLINKO_DROP_PERCENT: [f64; 6] = [4.0, 6.0, 10.0, 20.0, 8.0, 52.0];
const PLINKO_EXHAUSTED_TICKETS: [i64; 4] = [300, 225, 150, 75];
const PLINKO_CONSOLATION_TICKETS: [i64; 2] = [50, 25];
const VIEW_CHEST_PAGE: usize = 56;
const DAILY_SPECIALS: usize = 5;

const TICKET_EXCHANGE: [(i32, i64, i32, &str, &str, &str); 1] =
    [(1, 1300, 1792, "Super-Taunt", "Misc", "/ui/fe2/store/icons/taunt_super.tga")];

mod exchange_status {
    pub const BAD_COOKIE: i32 = 50;
    pub const SUCCESS: i32 = 51;
    pub const NOT_ENOUGH_TICKETS: i32 = 52;
    pub const INVALID_ITEM: i32 = 54;
}

mod popup {
    pub const ERROR: i32 = 1;
    pub const REDEEM_SUCCESS: i32 = 6;
}

mod store_error {
    pub const ITEM_MISSING: i32 = 24;
    pub const ALREADY_OWNED: i32 = 33;
    pub const CODE_USED: i32 = 45;
    pub const CODE_INVALID: i32 = 47;
}

static PLINKO_TIERS: LazyLock<Vec<Vec<&'static Item>>> = LazyLock::new(|| {
    let mut tiers = vec![Vec::new(); 4];
    for line in include_str!("plinko_tiers.txt").lines() {
        let Some((tier, ids)) = line.split_once('|') else { continue };
        let Some(index) = tier.parse::<usize>().ok().and_then(|tier| tier.checked_sub(1)).filter(|index| *index < 4) else {
            continue;
        };
        tiers[index] = ids.split(',').filter_map(|id| id.parse().ok()).filter_map(items::by_id).collect();
    }
    tiers
});

fn tier_items(tier: i32) -> &'static [&'static Item] {
    usize::try_from(tier - 1).ok().and_then(|index| PLINKO_TIERS.get(index)).map(Vec::as_slice).unwrap_or_default()
}

pub fn casino(account: &Account) -> PhpArray {
    let amounts: Vec<String> = PLINKO_TIER_ORDER.iter().map(|tier| tier_items(*tier).len().to_string()).collect();
    PhpArray::new()
        .set("status_code", 1)
        .set("tiers", PhpArray::list(PLINKO_TIER_ORDER))
        .set("ticket_cost", PLINKO_TICKET_COST)
        .set("gold_cost", PLINKO_GOLD_COST)
        .set("user_gold", account.gold_coins)
        .set("silver", account.silver_coins)
        .set("user_tickets", account.plinko_tickets)
        .set("amount_of_products", amounts.join(","))
        .set("last_update_time", PLINKO_LAST_UPDATE)
}

fn roll_tier() -> i32 {
    let roll = rand::rng().random_range(0.0..100.0);
    let mut cumulative = 0.0;
    for (index, percent) in PLINKO_DROP_PERCENT.iter().enumerate() {
        cumulative += percent;
        if roll < cumulative {
            return index as i32 + 1;
        }
    }
    6
}

pub fn casino_drop(state: &AppState, account: &Account, currency: &str) -> PhpArray {
    let failed = || PhpArray::new().set("status_code", 1);
    let (gold, tickets) = match currency {
        "gold" if account.gold_coins >= PLINKO_GOLD_COST => (-PLINKO_GOLD_COST, 0),
        "tickets" if account.plinko_tickets >= PLINKO_TICKET_COST => (0, -PLINKO_TICKET_COST),
        _ => return failed(),
    };
    let tier = roll_tier();
    let prize = match tier {
        1..=4 => {
            let pool = tier_items(tier);
            if pool.is_empty() { None } else { Some(pool[rand::rng().random_range(0..pool.len())]) }
        }
        _ => None,
    };
    let won_tickets = match (tier, prize) {
        (1..=4, None) => PLINKO_EXHAUSTED_TICKETS[(tier - 1) as usize],
        (5 | 6, _) => PLINKO_CONSOLATION_TICKETS[(tier - 5) as usize],
        _ => 0,
    };
    let Ok(updated) = state.accounts().add_currency(account.id, gold, 0, tickets + won_tickets) else { return failed() };
    info!("{} dropped a plinko ball ({currency}): tier {tier}, prize {:?}, {won_tickets} tickets", account.name, prize.map(|item| item.code));
    let (product_id, name, path, kind) = match prize {
        Some(item) => (item.id, item.bare_code(), item.resource, item.type_name()),
        None => (-1, "Ticket", "Ticket", "Ticket"),
    };
    PhpArray::new()
        .set("status_code", 1)
        .set("random_tier", tier)
        .set("product_id", product_id)
        .set("product_name", name)
        .set("product_path", path)
        .set("product_type", kind)
        .set("ticket_amount", won_tickets)
        .set("user_tickets", updated.plinko_tickets)
        .set("user_gold", updated.gold_coins)
        .set("products_exhausted", if prize.is_some() { 0 } else { 1 })
}

pub fn casino_view_chest(tier: i32, target_index: usize) -> PhpArray {
    if !(1..=4).contains(&tier) {
        return PhpArray::new().set("status_code", 0);
    }
    let target_index = target_index.max(1);
    let page: Vec<&Item> = tier_items(tier).iter().skip(target_index - 1).take(VIEW_CHEST_PAGE).copied().collect();
    let join = |field: fn(&Item) -> String| page.iter().map(|item| field(item)).collect::<Vec<_>>().join(",");
    PhpArray::new()
        .set("tier_id", tier)
        .set("target_index", target_index as i64)
        .set("first_item_index", target_index as i64)
        .set("items_amount", page.len() as i64)
        .set("product_names", join(|item| item.bare_code().to_string()))
        .set("product_types", join(|item| item.prefix().to_string()))
        .set("product_paths", join(|item| item.resource.to_string()))
        .set("product_ids", join(|item| item.id.to_string()))
}

pub fn ticket_exchange(account: &Account) -> PhpArray {
    let mut entries = PhpArray::new();
    for (index, (id, cost, product_id, name, kind, path)) in TICKET_EXCHANGE.iter().enumerate() {
        entries.insert_index(
            index as i64,
            PhpArray::new()
                .set("id", *id)
                .set("cost", *cost)
                .set("product_id", *product_id)
                .set("name", *name)
                .set("type", *kind)
                .set("local_path", *path),
        );
    }
    PhpArray::new().set("status_code", exchange_status::SUCCESS).set("items", entries).set("user_tickets", account.plinko_tickets)
}

fn exchange_result(status: i32, tickets: i64) -> PhpArray {
    PhpArray::new()
        .set("status_code", status)
        .set("tickets_remaining", tickets)
        .set("grabBag", "0")
        .set("grabBagTheme", "")
        .set("grabBagIDs", "")
        .set("grabBagTypes", "")
        .set("grabBagLocalPaths", "")
        .set("grabBagProductNames", "")
}

pub fn ticket_exchange_bad_cookie() -> PhpArray {
    exchange_result(exchange_status::BAD_COOKIE, 0)
}

pub fn ticket_exchange_purchase(state: &AppState, account: &Account, product_id: i32) -> PhpArray {
    let Some((_, cost, ..)) = TICKET_EXCHANGE.iter().find(|entry| entry.2 == product_id) else {
        return exchange_result(exchange_status::INVALID_ITEM, 0);
    };
    if items::by_id(product_id).is_none() {
        return exchange_result(exchange_status::INVALID_ITEM, 0);
    }
    if account.plinko_tickets < *cost {
        return exchange_result(exchange_status::NOT_ENOUGH_TICKETS, 0);
    }
    match state.accounts().add_currency(account.id, 0, 0, -cost) {
        Ok(updated) => {
            info!("{} exchanged {cost} tickets for product {product_id}", account.name);
            exchange_result(exchange_status::SUCCESS, updated.plinko_tickets)
        }
        Err(_) => exchange_result(exchange_status::INVALID_ITEM, 0),
    }
}

pub fn daily_special() -> serde_json::Value {
    let avatars = items::by_prefix("aa");
    let mut seed = chrono::Utc::now().date_naive().to_epoch_days() as u64 ^ 0x9E37_79B9_7F4A_7C15;
    let mut picked: Vec<&Item> = Vec::new();
    while picked.len() < DAILY_SPECIALS.min(avatars.len()) {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        let item = avatars[(seed >> 33) as usize % avatars.len()];
        if !picked.iter().any(|existing| existing.id == item.id) {
            picked.push(item);
        }
    }
    let list: Vec<serde_json::Value> = picked
        .iter()
        .enumerate()
        .map(|(index, item)| {
            let bare = item.bare_code();
            let hero = bare.split_once('_').and_then(|(_, rest)| rest.split_once('.')).map(|(hero, _)| hero).unwrap_or_default();
            serde_json::json!({
                "panel_index": index + 1,
                "product_id": item.id.to_string(),
                "hero_name": hero,
                "item_name": bare,
                "item_cname": item.full_name(),
                "item_type": item.category_name(),
                "purchasable": true,
                "item_code": item.code,
                "local_content": item.resource,
                "plinko_only": 0,
                "gold_coins": 0,
                "silver_coins": 0,
                "discount_off": 0,
                "discount_silver": 0,
                "current_gold_coins": 0,
                "current_silver_coins": 0,
                "tag_title": "",
                "tag_date_limit": "",
                "item_page": 0,
                "is_owned": true,
            })
        })
        .collect();
    serde_json::json!({ "list": list, "vested_threshold": 5 })
}

pub fn purchase_failed(item_exists: bool) -> (i32, i32) {
    (popup::ERROR, if item_exists { store_error::ALREADY_OWNED } else { store_error::ITEM_MISSING })
}

pub fn redeem(state: &AppState, account: &Account, code: &str, host_time: &str) -> PhpArray {
    let error = |code: i32| {
        PhpArray::new()
            .set("responseCode", 0)
            .set("popupCode", popup::ERROR)
            .set("errorCode", code)
            .set("redeemed", "")
            .set("requestHostTime", host_time)
    };
    if code.trim().is_empty() {
        return error(store_error::CODE_INVALID);
    }
    match state.accounts().redeem(account.id, code) {
        Ok(Redeem::Done(entry, updated)) => {
            info!("{} redeemed code {} (+{} gold, +{} silver, +{} tickets)", account.name, entry.code, entry.gold, entry.silver, entry.tickets);
            let part = |amount: i64| if amount > 0 { amount.to_string() } else { String::new() };
            PhpArray::new()
                .set("responseCode", 0)
                .set("popupCode", popup::REDEEM_SUCCESS)
                .set("errorCode", 0)
                .set("redeemed", format!("{},{},", part(entry.gold), part(entry.silver)))
                .set("totalPoints", updated.gold_coins)
                .set("totalMMPoints", updated.silver_coins)
                .set("requestHostTime", host_time)
        }
        Ok(Redeem::Used) => error(store_error::CODE_USED),
        Ok(Redeem::Invalid) | Err(_) => error(store_error::CODE_INVALID),
    }
}
