use std::collections::BTreeMap;
use std::sync::LazyLock;

use chrono::NaiveDateTime;
use serde::Deserialize;
use tracing::{info, warn};

use crate::php::PhpArray;
use crate::state::AppState;
use crate::store::{Account, AccountStore};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Guide {
    guide_id: i32,
    name: String,
    hero_name: String,
    hero_identifier: String,
    intro: String,
    content: String,
    starting_items: Vec<String>,
    early_game_items: Vec<String>,
    core_items: Vec<String>,
    luxury_items: Vec<String>,
    ability_queue: Vec<String>,
    up_votes: i64,
    down_votes: i64,
    public: bool,
    featured: bool,
    timestamp_created: String,
}

impl Guide {
    fn created(&self) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(&self.timestamp_created, "%Y-%m-%dT%H:%M:%S%.f").unwrap_or_default()
    }

    fn rating(&self, (up, down): (i64, i64)) -> f64 {
        let up = self.up_votes + up;
        let total = up + self.down_votes + down;
        if total <= 0 { 0.0 } else { up as f64 / total as f64 }
    }
}

static GUIDES: LazyLock<Vec<Guide>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("guides.json")).unwrap_or_else(|error| {
        warn!("could not read the bundled hero guides: {error}");
        Vec::new()
    })
});

fn find(guide_id: &str) -> Option<&'static Guide> {
    let guide_id: i32 = guide_id.trim().parse().ok()?;
    GUIDES.iter().find(|guide| guide.guide_id == guide_id)
}

fn host_time(text: &str) -> i64 {
    text.trim().parse().unwrap_or_default()
}

fn player_votes(store: &AccountStore) -> BTreeMap<i32, (i64, i64)> {
    let mut votes: BTreeMap<i32, (i64, i64)> = BTreeMap::new();
    for account in store.accounts() {
        for (guide_id, up) in &account.guide_votes {
            let entry = votes.entry(*guide_id).or_default();
            if *up {
                entry.0 += 1;
            } else {
                entry.1 += 1;
            }
        }
    }
    votes
}

fn finish(body: PhpArray, time: &str) -> PhpArray {
    body.set("hosttime", host_time(time)).set("vested_threshold", 5).set_index(0, true)
}

pub fn not_found(time: &str) -> PhpArray {
    finish(PhpArray::new().set("errors", "no_guides_found").set("success", 0), time)
}

fn is_default(account: &Account, guide: &Guide) -> bool {
    account.guide_defaults.get(&guide.hero_identifier) == Some(&guide.guide_id)
}

pub fn list(state: &AppState, account: &Account, hero: &str, time: &str) -> PhpArray {
    let votes = player_votes(&state.accounts());
    let author = state.config.server_name.as_str();
    let entries: Vec<String> = GUIDES
        .iter()
        .filter(|guide| guide.public && guide.hero_identifier.eq_ignore_ascii_case(hero.trim()))
        .map(|guide| {
            format!(
                "{}|{}|{}|{}|{}|{}|{}|not_yours|{}",
                guide.guide_id,
                guide.created().format("%d %B %Y %H:%M:%S"),
                if guide.featured { "" } else { author },
                guide.name,
                if is_default(account, guide) { "is_def" } else { "not_def" },
                if account.guide_favorites.contains(&guide.guide_id) { "is_fav" } else { "not_fav" },
                guide.rating(votes.get(&guide.guide_id).copied().unwrap_or_default()),
                u8::from(guide.featured),
            )
        })
        .collect();
    if entries.is_empty() {
        return not_found(time);
    }
    finish(PhpArray::new().set("errors", "").set("success", 1).set("guide_list", entries.join("`")), time)
}

pub fn detail(state: &AppState, account: &Account, guide_id: &str, time: &str) -> PhpArray {
    let Some(guide) = find(guide_id) else { return not_found(time) };
    let votes = player_votes(&state.accounts()).get(&guide.guide_id).copied().unwrap_or_default();
    let up_votes = guide.up_votes + votes.0;
    let vote = match account.guide_votes.get(&guide.guide_id) {
        Some(true) => "1",
        Some(false) => "0",
        None => "",
    };
    finish(
        PhpArray::new()
            .set("errors", "")
            .set("success", 1)
            .set("datetime", guide.created().format("%d/%m/%y %H:%M:%S").to_string())
            .set("author_name", state.config.server_name.clone())
            .set("hero_cli_name", guide.hero_identifier.clone())
            .set("guide_name", guide.name.clone())
            .set("hero_name", guide.hero_name.clone())
            .set("default", u8::from(is_default(account, guide)))
            .set("favorite", u8::from(account.guide_favorites.contains(&guide.guide_id)))
            .set("rating", guide.rating(votes))
            .set("vote", vote)
            .set("thumb", if up_votes > 0 { up_votes.to_string() } else { "noVote".to_string() })
            .set("premium", guide.featured)
            .set("i_start", guide.starting_items.join("|"))
            .set("i_laning", guide.early_game_items.join("|"))
            .set("i_core", guide.core_items.join("|"))
            .set("i_luxury", guide.luxury_items.join("|"))
            .set("abilQ", guide.ability_queue.join("|"))
            .set("txt_intro", guide.intro.clone())
            .set("txt_guide", guide.content.clone()),
        time,
    )
}

fn save(state: &AppState, account: &Account, change: impl FnOnce(&mut Account) -> bool) -> bool {
    match state.accounts().update_account(account.id, change) {
        Ok(_) => true,
        Err(error) => {
            warn!("could not save the guide choice of {}: {error:#}", account.name);
            false
        }
    }
}

fn refused(time: &str) -> PhpArray {
    finish(PhpArray::new().set("errors", "no_guides_found").set("set", 0).set("success", 0), time)
}

pub fn vote(state: &AppState, account: &Account, guide_id: &str, up: bool, time: &str) -> PhpArray {
    let Some(guide) = find(guide_id) else { return refused(time) };
    let id = guide.guide_id;
    if !save(state, account, |account| account.guide_votes.insert(id, up) != Some(up)) {
        return refused(time);
    }
    info!("{} voted guide {id} {}", account.name, if up { "up" } else { "down" });
    let votes = player_votes(&state.accounts()).get(&id).copied().unwrap_or_default();
    finish(
        PhpArray::new()
            .set("errors", "")
            .set("vote", if up { "1" } else { "0" })
            .set("guide_vote", guide.rating(votes))
            .set("success", 1),
        time,
    )
}

pub fn set_default(state: &AppState, account: &Account, guide_id: &str, chosen: bool, time: &str) -> PhpArray {
    let Some(guide) = find(guide_id) else { return refused(time) };
    let (id, hero) = (guide.guide_id, guide.hero_identifier.clone());
    let saved = save(state, account, |account| {
        if chosen {
            account.guide_defaults.insert(hero, id) != Some(id)
        } else if account.guide_defaults.get(&hero) == Some(&id) {
            account.guide_defaults.remove(&hero).is_some()
        } else {
            false
        }
    });
    if !saved {
        return refused(time);
    }
    finish(PhpArray::new().set("errors", "").set("set", u8::from(chosen)).set("success", 1).set("guide_default", id), time)
}

pub fn set_favorite(state: &AppState, account: &Account, guide_id: &str, chosen: bool, time: &str) -> PhpArray {
    let Some(guide) = find(guide_id) else { return refused(time) };
    let id = guide.guide_id;
    let saved = save(state, account, |account| {
        if chosen { account.guide_favorites.insert(id) } else { account.guide_favorites.remove(&id) }
    });
    if !saved {
        return refused(time);
    }
    finish(PhpArray::new().set("errors", "").set("set", u8::from(chosen)).set("success", 1).set("guide_favorite", id), time)
}
