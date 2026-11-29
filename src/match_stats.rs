use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, OnceLock};

use anyhow::Context;
use serde::{Deserialize, Serialize};
use tracing::{info, warn};

use crate::state::AppState;

pub const PLACEMENT_MATCHES: usize = 6;
pub const DEFAULT_RATING: f64 = 1500.0;
const MINIMUM_RATING: f64 = 1000.0;
const SERVER_FLAG_CASUAL: u16 = 1 << 8;

pub const AWARDS: [&str; 11] = [
    "awd_mann", "awd_mqk", "awd_lgks", "awd_msd", "awd_mkill", "awd_masst", "awd_ledth", "awd_mbdmg", "awd_mwk", "awd_mhdd",
    "awd_hcs",
];

pub const HERO_COUNTERS: &[&str] = &[
    "wins", "losses", "concedes", "concedevotes", "buybacks", "discos", "kicked", "score", "herokills", "herodmg", "heroexp",
    "herokillsgold", "heroassists", "deaths", "goldlost2death", "secs_dead", "teamcreepkills", "teamcreepdmg",
    "teamcreepexp", "teamcreepgold", "neutralcreepkills", "neutralcreepdmg", "neutralcreepexp", "neutralcreepgold", "bdmg",
    "bdmgexp", "razed", "bgold", "denies", "exp_denied", "gold", "gold_spent", "exp", "actions", "secs", "consumables",
    "wards", "time_earning_exp", "bloodlust", "doublekill", "triplekill", "quadkill", "annihilation", "ks3", "ks4", "ks5",
    "ks6", "ks7", "ks8", "ks9", "ks10", "ks15", "smackdown", "humiliation", "nemesis", "retribution",
];

pub type Counters = BTreeMap<String, i64>;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Currency {
    pub gold: i64,
    pub silver: i64,
    pub tickets: i64,
}

impl Currency {
    const fn new(gold: i64, silver: i64, tickets: i64) -> Self {
        Self { gold, silver, tickets }
    }

    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    pub fn grant(self, state: &AppState, account_id: i32) {
        if self.is_empty() {
            return;
        }
        let (gold, silver, tickets) = (self.gold, self.silver, self.tickets);
        match state.accounts().add_currency(account_id, gold, silver, tickets) {
            Ok(account) => info!("{} received {gold} gold coins, {silver} silver coins and {tickets} plinko tickets", account.name),
            Err(error) => {
                warn!("could not give account {account_id} {gold} gold coins, {silver} silver coins and {tickets} plinko tickets: {error:#}")
            }
        }
    }
}

impl std::ops::AddAssign for Currency {
    fn add_assign(&mut self, other: Self) {
        self.gold += other.gold;
        self.silver += other.silver;
        self.tickets += other.tickets;
    }
}

const MATCH_REWARDS: [(Currency, Currency); 5] = [
    (Currency::new(20, 200, 10), Currency::new(10, 100, 5)),
    (Currency::new(24, 240, 14), Currency::new(12, 120, 7)),
    (Currency::new(30, 300, 16), Currency::new(15, 150, 8)),
    (Currency::new(36, 360, 18), Currency::new(18, 180, 9)),
    (Currency::new(40, 400, 20), Currency::new(20, 200, 10)),
];
const POST_SIGNUP_BONUS: Currency = Currency::new(100, 1000, 10);
const POST_SIGNUP_BONUS_MATCHES: i64 = 25;

pub const MAXIMUM_MASTERY_LEVEL: i32 = 15;
const MASTERY_LEVELS: [i32; 16] =
    [0, 1400, 3000, 5000, 7000, 9100, 11300, 13600, 16000, 18500, 21000, 23600, 26400, 29400, 32600, 36100];
const MAXIMUM_MASTERY_EXPERIENCE: i32 = MASTERY_LEVELS[MAXIMUM_MASTERY_LEVEL as usize];
const MASTERY_EXPERIENCE_FACTOR: i64 = 20;
const MAXIMUM_HERO_LEVEL: i64 = 25;
const HERO_MASTERY_LEVEL_REWARDS: [(i32, Currency); 6] = [
    (4, Currency::new(0, 1000, 0)),
    (6, Currency::new(0, 0, 100)),
    (8, Currency::new(0, 2000, 0)),
    (9, Currency::new(0, 0, 200)),
    (12, Currency::new(0, 2000, 0)),
    (14, Currency::new(0, 0, 200)),
];

pub const MASTERY_BOOST_PRODUCT: i32 = 3609;
pub const SUPER_MASTERY_BOOST_PRODUCT: i32 = 4605;
const MASTERY_BOOST_BUNDLE_PRODUCT: i32 = 4606;
const MASTERY_BOOST_BUNDLE_SIZE: i32 = 10;

const MASTERY_REWARD_PRODUCTS: [(i32, &str, &str); 9] = [
    (3609, "Mastery Boost", "/ui/fe2/store/icons/mastery_boost.tga"),
    (3860, "Iron Mastery Badge", "/ui/fe2/store/icons/mastery_iron_badge.tga"),
    (3861, "Bronze Mastery Badge", "/ui/fe2/store/icons/mastery_bronze_badge.tga"),
    (4225, "Silver Mastery Badge", "/ui/fe2/store/icons/mastery_silver_badge.tga"),
    (4634, "Gold Mastery Badge", "/ui/fe2/store/icons/mastery_gold_badge.tga"),
    (4635, "Epic Mastery Badge", "/ui/fe2/store/icons/mastery_epic_badge.tga"),
    (4605, "Super Mastery Boost", "/ui/fe2/store/icons/mastery_super_boost.tga"),
    (4606, "Mastery Boost Bundle", "/ui/fe2/store/icons/mastery_boost_bundle.tga"),
    (162, "Sub-Account", "/ui/fe2/store/icons/sub_account.tga"),
];

const MASTERY_REWARDS: [(i32, i32, i32, i64, i64, i64); 421] = [
    (1, 3609, 5, 0, 0, 0), (2, 3860, 1, 0, 0, 0), (3, 0, 0, 0, 750, 0), (5, 3609, 5, 0, 0, 0), (7, 0, 0, 0, 1500, 0),
    (10, 3861, 1, 0, 0, 0), (15, 0, 0, 0, 2250, 0), (20, 4606, 1, 0, 0, 0), (25, 0, 0, 0, 3000, 0), (30, 0, 0, 0, 0, 150),
    (35, 4225, 1, 0, 0, 0), (40, 4606, 1, 0, 0, 0), (45, 0, 0, 0, 0, 300), (50, 0, 0, 500, 0, 0), (55, 4605, 1, 0, 0, 0),
    (60, 4634, 1, 0, 0, 0), (65, 4606, 1, 0, 0, 0), (70, 0, 0, 0, 0, 450), (75, 4605, 1, 0, 0, 0), (80, 4635, 1, 0, 0, 0),
    (85, 4606, 1, 0, 0, 0), (90, 0, 0, 0, 3750, 0), (95, 4605, 1, 0, 0, 0), (100, 0, 0, 1000, 0, 0), (105, 0, 0, 0, 5000, 0),
    (110, 0, 0, 0, 0, 500), (115, 3609, 5, 0, 0, 0), (120, 0, 0, 0, 5000, 0), (125, 0, 0, 0, 0, 500), (130, 3609, 5, 0, 0, 0),
    (135, 0, 0, 0, 5000, 0), (140, 0, 0, 0, 0, 500), (145, 3609, 5, 0, 0, 0), (150, 0, 0, 0, 5000, 0), (155, 0, 0, 0, 0, 500),
    (160, 3609, 5, 0, 0, 0), (165, 0, 0, 0, 5000, 0), (170, 0, 0, 0, 0, 500), (175, 3609, 5, 0, 0, 0), (180, 0, 0, 0, 5000, 0),
    (185, 0, 0, 0, 0, 500), (190, 3609, 5, 0, 0, 0), (195, 4605, 1, 0, 0, 0), (200, 0, 0, 2500, 0, 0), (205, 0, 0, 0, 5000, 0),
    (210, 0, 0, 0, 0, 500), (215, 3609, 5, 0, 0, 0), (220, 0, 0, 0, 5000, 0), (225, 0, 0, 0, 0, 500), (230, 3609, 5, 0, 0, 0),
    (235, 0, 0, 0, 5000, 0), (240, 0, 0, 0, 0, 500), (245, 3609, 5, 0, 0, 0), (250, 0, 0, 0, 5000, 0), (255, 0, 0, 0, 0, 500),
    (260, 3609, 5, 0, 0, 0), (265, 0, 0, 0, 5000, 0), (270, 0, 0, 0, 0, 500), (275, 3609, 5, 0, 0, 0), (280, 0, 0, 0, 5000, 0),
    (285, 0, 0, 0, 0, 500), (290, 3609, 5, 0, 0, 0), (295, 4605, 1, 0, 0, 0), (300, 0, 0, 2500, 0, 0), (305, 0, 0, 0, 5000, 0),
    (310, 0, 0, 0, 0, 500), (315, 3609, 5, 0, 0, 0), (320, 0, 0, 0, 5000, 0), (325, 0, 0, 0, 0, 500), (330, 3609, 5, 0, 0, 0),
    (335, 0, 0, 0, 5000, 0), (340, 0, 0, 0, 0, 500), (345, 3609, 5, 0, 0, 0), (350, 0, 0, 0, 5000, 0), (355, 0, 0, 0, 0, 500),
    (360, 3609, 5, 0, 0, 0), (365, 0, 0, 0, 5000, 0), (370, 0, 0, 0, 0, 500), (375, 3609, 5, 0, 0, 0), (380, 0, 0, 0, 5000, 0),
    (385, 0, 0, 0, 0, 500), (390, 3609, 5, 0, 0, 0), (395, 4605, 1, 0, 0, 0), (400, 0, 0, 2500, 0, 0), (405, 0, 0, 0, 5000, 0),
    (410, 0, 0, 0, 0, 500), (415, 3609, 5, 0, 0, 0), (420, 0, 0, 0, 5000, 0), (425, 0, 0, 0, 0, 500), (430, 3609, 5, 0, 0, 0),
    (435, 0, 0, 0, 5000, 0), (440, 0, 0, 0, 0, 500), (445, 3609, 5, 0, 0, 0), (450, 0, 0, 0, 5000, 0), (455, 0, 0, 0, 0, 500),
    (460, 3609, 5, 0, 0, 0), (465, 0, 0, 0, 5000, 0), (470, 0, 0, 0, 0, 500), (475, 3609, 5, 0, 0, 0), (480, 0, 0, 0, 5000, 0),
    (485, 0, 0, 0, 0, 500), (490, 3609, 5, 0, 0, 0), (495, 4605, 1, 0, 0, 0), (500, 0, 0, 2500, 0, 0), (505, 0, 0, 0, 5000, 0),
    (510, 0, 0, 0, 0, 500), (515, 3609, 5, 0, 0, 0), (520, 0, 0, 0, 5000, 0), (525, 0, 0, 0, 0, 500), (530, 3609, 5, 0, 0, 0),
    (535, 0, 0, 0, 5000, 0), (540, 0, 0, 0, 0, 500), (545, 3609, 5, 0, 0, 0), (550, 0, 0, 0, 5000, 0), (555, 0, 0, 0, 0, 500),
    (560, 3609, 5, 0, 0, 0), (565, 0, 0, 0, 5000, 0), (570, 0, 0, 0, 0, 500), (575, 3609, 5, 0, 0, 0), (580, 0, 0, 0, 5000, 0),
    (585, 0, 0, 0, 0, 500), (590, 3609, 5, 0, 0, 0), (595, 4605, 1, 0, 0, 0), (600, 0, 0, 2500, 0, 0), (605, 0, 0, 0, 5000, 0),
    (610, 0, 0, 0, 0, 500), (615, 3609, 5, 0, 0, 0), (620, 0, 0, 0, 5000, 0), (625, 0, 0, 0, 0, 500), (630, 3609, 5, 0, 0, 0),
    (635, 0, 0, 0, 5000, 0), (640, 0, 0, 0, 0, 500), (645, 3609, 5, 0, 0, 0), (650, 0, 0, 0, 5000, 0), (655, 0, 0, 0, 0, 500),
    (660, 3609, 5, 0, 0, 0), (665, 0, 0, 0, 5000, 0), (670, 0, 0, 0, 0, 500), (675, 3609, 5, 0, 0, 0), (680, 0, 0, 0, 5000, 0),
    (685, 0, 0, 0, 0, 500), (690, 3609, 5, 0, 0, 0), (695, 4605, 1, 0, 0, 0), (700, 0, 0, 2500, 0, 0), (705, 0, 0, 0, 5000, 0),
    (710, 0, 0, 0, 0, 500), (715, 3609, 5, 0, 0, 0), (720, 0, 0, 0, 5000, 0), (725, 0, 0, 0, 0, 500), (730, 3609, 5, 0, 0, 0),
    (735, 0, 0, 0, 5000, 0), (740, 0, 0, 0, 0, 500), (745, 3609, 5, 0, 0, 0), (750, 0, 0, 0, 5000, 0), (755, 0, 0, 0, 0, 500),
    (760, 3609, 5, 0, 0, 0), (765, 0, 0, 0, 5000, 0), (770, 0, 0, 0, 0, 500), (775, 3609, 5, 0, 0, 0), (780, 0, 0, 0, 5000, 0),
    (785, 0, 0, 0, 0, 500), (790, 3609, 5, 0, 0, 0), (795, 4605, 1, 0, 0, 0), (800, 0, 0, 2500, 0, 0), (805, 0, 0, 0, 5000, 0),
    (810, 0, 0, 0, 0, 500), (815, 3609, 5, 0, 0, 0), (820, 0, 0, 0, 5000, 0), (825, 0, 0, 0, 0, 500), (830, 3609, 5, 0, 0, 0),
    (835, 0, 0, 0, 5000, 0), (840, 0, 0, 0, 0, 500), (845, 3609, 5, 0, 0, 0), (850, 0, 0, 0, 5000, 0), (855, 0, 0, 0, 0, 500),
    (860, 3609, 5, 0, 0, 0), (865, 0, 0, 0, 5000, 0), (870, 0, 0, 0, 0, 500), (875, 3609, 5, 0, 0, 0), (880, 0, 0, 0, 5000, 0),
    (885, 0, 0, 0, 0, 500), (890, 3609, 5, 0, 0, 0), (895, 4605, 1, 0, 0, 0), (900, 0, 0, 2500, 0, 0), (905, 0, 0, 0, 5000, 0),
    (910, 0, 0, 0, 0, 500), (915, 3609, 5, 0, 0, 0), (920, 0, 0, 0, 5000, 0), (925, 0, 0, 0, 0, 500), (930, 3609, 5, 0, 0, 0),
    (935, 0, 0, 0, 5000, 0), (940, 0, 0, 0, 0, 500), (945, 3609, 5, 0, 0, 0), (950, 0, 0, 0, 5000, 0), (955, 0, 0, 0, 0, 500),
    (960, 3609, 5, 0, 0, 0), (965, 0, 0, 0, 5000, 0), (970, 0, 0, 0, 0, 500), (975, 3609, 5, 0, 0, 0), (980, 0, 0, 0, 5000, 0),
    (985, 0, 0, 0, 0, 500), (990, 3609, 5, 0, 0, 0), (995, 4605, 1, 0, 0, 0), (1000, 0, 0, 2500, 0, 0), (1005, 0, 0, 0, 5000, 0),
    (1010, 0, 0, 0, 0, 500), (1015, 3609, 5, 0, 0, 0), (1020, 0, 0, 0, 5000, 0), (1025, 0, 0, 0, 0, 500), (1030, 3609, 5, 0, 0, 0),
    (1035, 0, 0, 0, 5000, 0), (1040, 0, 0, 0, 0, 500), (1045, 3609, 5, 0, 0, 0), (1050, 0, 0, 0, 5000, 0), (1055, 0, 0, 0, 0, 500),
    (1060, 3609, 5, 0, 0, 0), (1065, 0, 0, 0, 5000, 0), (1070, 0, 0, 0, 0, 500), (1075, 3609, 5, 0, 0, 0), (1080, 0, 0, 0, 5000, 0),
    (1085, 0, 0, 0, 0, 500), (1090, 3609, 5, 0, 0, 0), (1095, 4605, 1, 0, 0, 0), (1100, 0, 0, 2500, 0, 0), (1105, 0, 0, 0, 5000, 0),
    (1110, 0, 0, 0, 0, 500), (1115, 3609, 5, 0, 0, 0), (1120, 0, 0, 0, 5000, 0), (1125, 0, 0, 0, 0, 500), (1130, 3609, 5, 0, 0, 0),
    (1135, 0, 0, 0, 5000, 0), (1140, 0, 0, 0, 0, 500), (1145, 3609, 5, 0, 0, 0), (1150, 0, 0, 0, 5000, 0), (1155, 0, 0, 0, 0, 500),
    (1160, 3609, 5, 0, 0, 0), (1165, 0, 0, 0, 5000, 0), (1170, 0, 0, 0, 0, 500), (1175, 3609, 5, 0, 0, 0), (1180, 0, 0, 0, 5000, 0),
    (1185, 0, 0, 0, 0, 500), (1190, 3609, 5, 0, 0, 0), (1195, 4605, 1, 0, 0, 0), (1200, 0, 0, 2500, 0, 0), (1205, 0, 0, 0, 5000, 0),
    (1210, 0, 0, 0, 0, 500), (1215, 3609, 5, 0, 0, 0), (1220, 0, 0, 0, 5000, 0), (1225, 0, 0, 0, 0, 500), (1230, 3609, 5, 0, 0, 0),
    (1235, 0, 0, 0, 5000, 0), (1240, 0, 0, 0, 0, 500), (1245, 3609, 5, 0, 0, 0), (1250, 0, 0, 0, 5000, 0), (1255, 0, 0, 0, 0, 500),
    (1260, 3609, 5, 0, 0, 0), (1265, 0, 0, 0, 5000, 0), (1270, 0, 0, 0, 0, 500), (1275, 3609, 5, 0, 0, 0), (1280, 0, 0, 0, 5000, 0),
    (1285, 0, 0, 0, 0, 500), (1290, 3609, 5, 0, 0, 0), (1295, 4605, 1, 0, 0, 0), (1300, 0, 0, 2500, 0, 0), (1305, 0, 0, 0, 5000, 0),
    (1310, 0, 0, 0, 0, 500), (1315, 3609, 5, 0, 0, 0), (1320, 0, 0, 0, 5000, 0), (1325, 0, 0, 0, 0, 500), (1330, 3609, 5, 0, 0, 0),
    (1335, 0, 0, 0, 5000, 0), (1340, 0, 0, 0, 0, 500), (1345, 3609, 5, 0, 0, 0), (1350, 0, 0, 0, 5000, 0), (1355, 0, 0, 0, 0, 500),
    (1360, 3609, 5, 0, 0, 0), (1365, 0, 0, 0, 5000, 0), (1370, 0, 0, 0, 0, 500), (1375, 3609, 5, 0, 0, 0), (1380, 0, 0, 0, 5000, 0),
    (1385, 0, 0, 0, 0, 500), (1390, 3609, 5, 0, 0, 0), (1395, 4605, 1, 0, 0, 0), (1400, 0, 0, 2500, 0, 0), (1405, 0, 0, 0, 5000, 0),
    (1410, 0, 0, 0, 0, 500), (1415, 3609, 5, 0, 0, 0), (1420, 0, 0, 0, 5000, 0), (1425, 0, 0, 0, 0, 500), (1430, 3609, 5, 0, 0, 0),
    (1435, 0, 0, 0, 5000, 0), (1440, 0, 0, 0, 0, 500), (1445, 3609, 5, 0, 0, 0), (1450, 0, 0, 0, 5000, 0), (1455, 0, 0, 0, 0, 500),
    (1460, 3609, 5, 0, 0, 0), (1465, 0, 0, 0, 5000, 0), (1470, 0, 0, 0, 0, 500), (1475, 3609, 5, 0, 0, 0), (1480, 0, 0, 0, 5000, 0),
    (1485, 0, 0, 0, 0, 500), (1490, 3609, 5, 0, 0, 0), (1495, 4605, 1, 0, 0, 0), (1500, 0, 0, 2500, 0, 0), (1505, 0, 0, 0, 5000, 0),
    (1510, 0, 0, 0, 0, 500), (1515, 3609, 5, 0, 0, 0), (1520, 0, 0, 0, 5000, 0), (1525, 0, 0, 0, 0, 500), (1530, 3609, 5, 0, 0, 0),
    (1535, 0, 0, 0, 5000, 0), (1540, 0, 0, 0, 0, 500), (1545, 3609, 5, 0, 0, 0), (1550, 0, 0, 0, 5000, 0), (1555, 0, 0, 0, 0, 500),
    (1560, 3609, 5, 0, 0, 0), (1565, 0, 0, 0, 5000, 0), (1570, 0, 0, 0, 0, 500), (1575, 3609, 5, 0, 0, 0), (1580, 0, 0, 0, 5000, 0),
    (1585, 0, 0, 0, 0, 500), (1590, 3609, 5, 0, 0, 0), (1595, 4605, 1, 0, 0, 0), (1600, 0, 0, 2500, 0, 0), (1605, 0, 0, 0, 5000, 0),
    (1610, 0, 0, 0, 0, 500), (1615, 3609, 5, 0, 0, 0), (1620, 0, 0, 0, 5000, 0), (1625, 0, 0, 0, 0, 500), (1630, 3609, 5, 0, 0, 0),
    (1635, 0, 0, 0, 5000, 0), (1640, 0, 0, 0, 0, 500), (1645, 3609, 5, 0, 0, 0), (1650, 0, 0, 0, 5000, 0), (1655, 0, 0, 0, 0, 500),
    (1660, 3609, 5, 0, 0, 0), (1665, 0, 0, 0, 5000, 0), (1670, 0, 0, 0, 0, 500), (1675, 3609, 5, 0, 0, 0), (1680, 0, 0, 0, 5000, 0),
    (1685, 0, 0, 0, 0, 500), (1690, 3609, 5, 0, 0, 0), (1695, 4605, 1, 0, 0, 0), (1700, 0, 0, 2500, 0, 0), (1705, 0, 0, 0, 5000, 0),
    (1710, 0, 0, 0, 0, 500), (1715, 3609, 5, 0, 0, 0), (1720, 0, 0, 0, 5000, 0), (1725, 0, 0, 0, 0, 500), (1730, 3609, 5, 0, 0, 0),
    (1735, 0, 0, 0, 5000, 0), (1740, 0, 0, 0, 0, 500), (1745, 3609, 5, 0, 0, 0), (1750, 0, 0, 0, 5000, 0), (1755, 0, 0, 0, 0, 500),
    (1760, 3609, 5, 0, 0, 0), (1765, 0, 0, 0, 5000, 0), (1770, 0, 0, 0, 0, 500), (1775, 3609, 5, 0, 0, 0), (1780, 0, 0, 0, 5000, 0),
    (1785, 0, 0, 0, 0, 500), (1790, 3609, 5, 0, 0, 0), (1795, 4605, 1, 0, 0, 0), (1800, 0, 0, 2500, 0, 0), (1805, 0, 0, 0, 5000, 0),
    (1810, 0, 0, 0, 0, 500), (1815, 3609, 5, 0, 0, 0), (1820, 0, 0, 0, 5000, 0), (1825, 0, 0, 0, 0, 500), (1830, 3609, 5, 0, 0, 0),
    (1835, 0, 0, 0, 5000, 0), (1840, 0, 0, 0, 0, 500), (1845, 3609, 5, 0, 0, 0), (1850, 0, 0, 0, 5000, 0), (1855, 0, 0, 0, 0, 500),
    (1860, 3609, 5, 0, 0, 0), (1865, 0, 0, 0, 5000, 0), (1870, 0, 0, 0, 0, 500), (1875, 3609, 5, 0, 0, 0), (1880, 0, 0, 0, 5000, 0),
    (1885, 0, 0, 0, 0, 500), (1890, 3609, 5, 0, 0, 0), (1895, 4605, 1, 0, 0, 0), (1900, 0, 0, 2500, 0, 0), (1905, 0, 0, 0, 5000, 0),
    (1910, 0, 0, 0, 0, 500), (1915, 3609, 5, 0, 0, 0), (1920, 0, 0, 0, 5000, 0), (1925, 0, 0, 0, 0, 500), (1930, 3609, 5, 0, 0, 0),
    (1935, 0, 0, 0, 5000, 0), (1940, 0, 0, 0, 0, 500), (1945, 3609, 5, 0, 0, 0), (1950, 0, 0, 0, 5000, 0), (1955, 0, 0, 0, 0, 500),
    (1960, 3609, 5, 0, 0, 0), (1965, 0, 0, 0, 5000, 0), (1970, 0, 0, 0, 0, 500), (1975, 3609, 5, 0, 0, 0), (1980, 0, 0, 0, 5000, 0),
    (1985, 0, 0, 0, 0, 500), (1990, 3609, 5, 0, 0, 0), (1995, 4605, 1, 0, 0, 0), (2000, 0, 0, 2500, 0, 0), (2005, 0, 0, 0, 5000, 0),
    (2010, 0, 0, 0, 0, 500), (2015, 3609, 5, 0, 0, 0), (2020, 0, 0, 0, 5000, 0), (2025, 0, 0, 0, 0, 500), (2030, 3609, 5, 0, 0, 0),
    (2035, 0, 0, 0, 5000, 0), (2040, 0, 0, 0, 0, 500), (2045, 3609, 5, 0, 0, 0), (2050, 0, 0, 0, 5000, 0), (2055, 0, 0, 0, 0, 500),
    (2060, 3609, 5, 0, 0, 0), (2065, 0, 0, 0, 5000, 0), (2070, 0, 0, 0, 0, 500), (2075, 3609, 5, 0, 0, 0), (2080, 0, 0, 2500, 0, 0),
    (2085, 162, 1, 0, 0, 0),
];

pub fn mastery_level(experience: i32) -> i32 {
    MASTERY_LEVELS[1..].iter().filter(|threshold| experience >= **threshold).count() as i32
}

fn next_mastery_threshold(experience: i32) -> i32 {
    MASTERY_LEVELS.iter().copied().find(|threshold| *threshold > experience).unwrap_or(MAXIMUM_MASTERY_EXPERIENCE)
}

fn hero_mastery_level_reward(level: i32) -> Currency {
    HERO_MASTERY_LEVEL_REWARDS.iter().find(|(reward_level, _)| *reward_level == level).map(|(_, reward)| *reward).unwrap_or_default()
}

fn match_reward(match_id: i32, player: &PlayerRecord) -> Currency {
    let group = player.int("group_num");
    let (win, loss) = match group {
        -1 | 1 => MATCH_REWARDS[0],
        2..=5 => MATCH_REWARDS[group as usize - 1],
        _ => {
            warn!("match {match_id}: unexpected group number {group} for {}, giving solo rewards", player.nickname);
            MATCH_REWARDS[0]
        }
    };
    if player.int("wins") == 1 { win } else { loss }
}

#[derive(Debug, Clone, Copy)]
pub struct MasteryReward {
    pub level: i32,
    pub product_id: i32,
    pub product_name: &'static str,
    pub product_resource: &'static str,
    pub quantity: i32,
    pub currency: Currency,
}

impl MasteryReward {
    pub fn displayed_product_name(&self) -> String {
        if self.quantity > 1 && !self.product_name.ends_with('s') {
            format!("{}s", self.product_name)
        } else {
            self.product_name.to_string()
        }
    }
}

pub fn mastery_rewards() -> impl Iterator<Item = MasteryReward> {
    MASTERY_REWARDS.iter().map(|&(level, product_id, quantity, gold, silver, tickets)| {
        let (product_name, product_resource) = MASTERY_REWARD_PRODUCTS
            .iter()
            .find(|(id, _, _)| *id == product_id)
            .map(|(_, name, resource)| (*name, *resource))
            .unwrap_or_default();
        MasteryReward { level, product_id, product_name, product_resource, quantity, currency: Currency::new(gold, silver, tickets) }
    })
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct MasteryProgression {
    pub experience_before_match: i32,
    pub match_experience: i32,
    pub heroes_at_maximum: i32,
    pub bonus_experience: i32,
    pub boost_experience: i32,
    pub super_boost_experience: i32,
}

impl MasteryProgression {
    pub fn experience_after_match(&self) -> i32 {
        self.experience_before_match
            + self.match_experience
            + self.bonus_experience
            + self.boost_experience
            + self.super_boost_experience
    }

    pub fn regular_boost_experience(&self) -> i32 {
        self.match_experience + self.bonus_experience
    }

    fn boosted(&self) -> bool {
        self.boost_experience > 0 || self.super_boost_experience > 0
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Mastery {
    pub heroes: BTreeMap<String, i32>,
    pub claimed_rewards: Vec<i32>,
    pub boosts: i32,
    pub super_boosts: i32,
}

impl Mastery {
    pub fn experience(&self, hero: &str) -> i32 {
        self.heroes.iter().find(|(name, _)| name.eq_ignore_ascii_case(hero)).map(|(_, experience)| *experience).unwrap_or_default()
    }

    pub fn level(&self, hero: &str) -> i32 {
        mastery_level(self.experience(hero))
    }

    pub fn total_level(&self) -> i32 {
        self.heroes.values().map(|experience| mastery_level(*experience)).sum()
    }

    fn heroes_at_maximum(&self) -> i32 {
        self.heroes.values().filter(|experience| mastery_level(**experience) == MAXIMUM_MASTERY_LEVEL).count() as i32
    }

    pub fn claimed(&self, level: i32) -> bool {
        self.claimed_rewards.contains(&level)
    }

    fn gain(&mut self, hero: &str, experience: i32) -> Currency {
        let current = self.experience(hero);
        let previous_level = mastery_level(current);
        let key = self.heroes.keys().find(|name| name.eq_ignore_ascii_case(hero)).cloned().unwrap_or_else(|| hero.to_string());
        self.heroes.insert(key, (current + experience).min(MAXIMUM_MASTERY_EXPERIENCE));
        let level = self.level(hero);
        if level == previous_level + 1 { hero_mastery_level_reward(level) } else { Currency::default() }
    }

    fn accumulate(&mut self, table: Table, player: &PlayerRecord) -> Option<(MasteryProgression, Currency)> {
        let match_experience = table.mastery_experience(player.int("level"));
        if match_experience == 0 || player.hero.is_empty() {
            return None;
        }
        let heroes_at_maximum = self.heroes_at_maximum();
        let bonus_experience = table.mastery_bonus(match_experience, heroes_at_maximum);
        let progression = MasteryProgression {
            experience_before_match: self.experience(&player.hero),
            match_experience,
            heroes_at_maximum,
            bonus_experience,
            ..MasteryProgression::default()
        };
        let reward = self.gain(&player.hero, match_experience + bonus_experience);
        Some((progression, reward))
    }
}

#[derive(Debug, Clone)]
pub struct MasteryRefusal {
    pub code: i32,
    pub message: String,
}

impl MasteryRefusal {
    fn new(code: i32, message: impl Into<String>) -> Self {
        Self { code, message: message.into() }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Table {
    #[serde(rename = "public")]
    Public,
    #[serde(rename = "ranked")]
    Ranked,
    #[serde(rename = "casual")]
    Casual,
    #[serde(rename = "midwars")]
    MidWars,
    #[serde(rename = "riftwars")]
    RiftWars,
    #[serde(rename = "coop")]
    Coop,
}

impl Table {
    pub const PLAYED: [Table; 5] = [Table::Public, Table::Ranked, Table::Casual, Table::MidWars, Table::RiftWars];
    pub const ALL: [Table; 6] = [Table::Public, Table::Ranked, Table::Casual, Table::MidWars, Table::RiftWars, Table::Coop];

    pub fn resolve(arranged_match_type: u8, server_flags: u16, map: &str, ranked: bool) -> Self {
        let casual = server_flags & SERVER_FLAG_CASUAL != 0 || map.eq_ignore_ascii_case("caldavar_old");
        let matchmaking = if casual { Table::Casual } else { Table::Ranked };
        let midwars = map.eq_ignore_ascii_case("midwars");
        match arranged_match_type {
            5 => Table::Coop,
            4 if midwars => Table::MidWars,
            4 | 1 | 9 | 10 => matchmaking,
            7 => Table::RiftWars,
            6 => Table::Casual,
            _ if midwars => Table::MidWars,
            _ if map.eq_ignore_ascii_case("riftwars") => Table::RiftWars,
            _ if ranked => matchmaking,
            _ => Table::Public,
        }
    }

    fn mastery_experience(self, hero_level: i64) -> i32 {
        let hero_level = hero_level.clamp(0, MAXIMUM_HERO_LEVEL);
        let experience = match self {
            Table::Ranked => hero_level * MASTERY_EXPERIENCE_FACTOR,
            Table::Casual | Table::MidWars => hero_level * (MASTERY_EXPERIENCE_FACTOR / 2),
            _ => 0,
        };
        experience as i32
    }

    fn mastery_bonus(self, match_experience: i32, heroes_at_maximum: i32) -> i32 {
        let bonus = match self {
            Table::Ranked => heroes_at_maximum,
            Table::Casual | Table::MidWars => (heroes_at_maximum + 1) / 2,
            _ => 0,
        };
        bonus.min(match_experience / 2)
    }
}

pub fn medal(rating: f64) -> i32 {
    const THRESHOLDS: [f64; 20] = [
        1250.0, 1275.0, 1300.0, 1330.0, 1360.0, 1400.0, 1435.0, 1470.0, 1505.0, 1540.0, 1575.0, 1610.0, 1645.0, 1685.0,
        1725.0, 1765.0, 1805.0, 1850.0, 1900.0, 1950.0,
    ];
    THRESHOLDS.iter().filter(|threshold| rating >= **threshold).count() as i32
}

pub fn campaign_level(rating: f64) -> i32 {
    const THRESHOLDS: [f64; 20] = [
        800.0, 850.0, 900.0, 950.0, 1000.0, 1050.0, 1100.0, 1150.0, 1200.0, 1250.0, 1300.0, 1350.0, 1400.0, 1450.0, 1500.0,
        1550.0, 1600.0, 1700.0, 1800.0, 2000.0,
    ];
    THRESHOLDS.iter().filter(|threshold| rating >= **threshold).count() as i32 + 1
}

pub const IMMORTAL: i32 = 20;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct TableStats {
    pub games_played: i64,
    pub wins: i64,
    pub losses: i64,
    pub discos: i64,
    pub concedes: i64,
    pub kicked: i64,
    pub rating: f64,
    pub placement: Option<String>,
    pub highest_medal: i32,
    pub heroes: BTreeMap<String, Counters>,
    pub awards: Counters,
}

impl Default for TableStats {
    fn default() -> Self {
        Self {
            games_played: 0,
            wins: 0,
            losses: 0,
            discos: 0,
            concedes: 0,
            kicked: 0,
            rating: DEFAULT_RATING,
            placement: None,
            highest_medal: 0,
            heroes: BTreeMap::new(),
            awards: Counters::new(),
        }
    }
}

impl TableStats {
    fn with_placement() -> Self {
        Self { placement: Some(String::new()), ..Self::default() }
    }

    pub fn in_placement(&self) -> bool {
        self.placement.as_ref().is_some_and(|placement| placement.len() < PLACEMENT_MATCHES)
    }

    pub fn medal(&self) -> i32 {
        if self.in_placement() { 0 } else { medal(self.rating) }
    }

    pub fn total(&self, key: &str) -> i64 {
        self.heroes.values().filter_map(|counters| counters.get(key)).sum()
    }

    pub fn award(&self, key: &str) -> i64 {
        self.awards.get(key).copied().unwrap_or_default()
    }

    pub fn hero(&self, name: &str) -> Option<(&str, &Counters)> {
        self.heroes
            .iter()
            .find(|(hero, _)| hero.eq_ignore_ascii_case(name))
            .map(|(hero, counters)| (hero.as_str(), counters))
    }

    pub fn performance_score(&self) -> i64 {
        (self.total("herokills") + self.total("heroassists")) / self.total("deaths").max(1)
    }

    fn apply(&mut self, table: Table, awards: &[(String, i32)], player: &PlayerRecord) {
        let flag = |key: &str| player.int(key) == 1;
        self.games_played += 1;
        self.wins += i64::from(flag("wins"));
        self.losses += i64::from(flag("losses"));
        self.discos += i64::from(flag("discos"));
        self.concedes += i64::from(flag("concedes"));
        self.kicked += i64::from(flag("kicked"));

        let hero = self.heroes.entry(player.hero.clone()).or_default();
        *hero.entry("used".into()).or_default() += 1;
        for key in HERO_COUNTERS {
            let value = player.int(key);
            if value != 0 {
                *hero.entry((*key).to_string()).or_default() += value;
            }
        }

        for (award, recipient) in awards {
            if *recipient == player.account_id {
                *self.awards.entry(award.clone()).or_default() += 1;
            }
        }

        if let Some(placement) = self.placement.as_mut() {
            if placement.len() < PLACEMENT_MATCHES && !flag("discos") {
                placement.push(if flag("wins") { '1' } else { '0' });
            }
        }

        let change = player.rating_change(table);
        if change != 0.0 {
            self.rating = (self.rating + change).max(MINIMUM_RATING);
        }
        self.highest_medal = self.highest_medal.max(self.medal());
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AccountStats {
    pub public: TableStats,
    pub ranked: TableStats,
    pub casual: TableStats,
    pub midwars: TableStats,
    pub riftwars: TableStats,
    pub coop: TableStats,
    pub mastery: Mastery,
}

impl Default for AccountStats {
    fn default() -> Self {
        Self {
            public: TableStats::default(),
            ranked: TableStats::with_placement(),
            casual: TableStats::with_placement(),
            midwars: TableStats::default(),
            riftwars: TableStats::default(),
            coop: TableStats::default(),
            mastery: Mastery::default(),
        }
    }
}

impl AccountStats {
    pub fn get(&self, table: Table) -> &TableStats {
        match table {
            Table::Public => &self.public,
            Table::Ranked => &self.ranked,
            Table::Casual => &self.casual,
            Table::MidWars => &self.midwars,
            Table::RiftWars => &self.riftwars,
            Table::Coop => &self.coop,
        }
    }

    fn get_mut(&mut self, table: Table) -> &mut TableStats {
        match table {
            Table::Public => &mut self.public,
            Table::Ranked => &mut self.ranked,
            Table::Casual => &mut self.casual,
            Table::MidWars => &mut self.midwars,
            Table::RiftWars => &mut self.riftwars,
            Table::Coop => &mut self.coop,
        }
    }

    pub fn total_games(&self) -> i64 {
        Table::PLAYED.iter().map(|table| self.get(*table).games_played).sum()
    }

    pub fn total_discos(&self) -> i64 {
        Table::PLAYED.iter().map(|table| self.get(*table).discos).sum()
    }

    pub fn bot_wins(&self) -> i64 {
        self.coop.wins
    }

    fn matches_played(&self) -> i64 {
        Table::ALL.iter().map(|table| self.get(*table).games_played).sum()
    }

    pub fn award(&self, key: &str) -> i64 {
        Table::ALL.iter().map(|table| self.get(*table).award(key)).sum()
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PlayerRecord {
    pub account_id: i32,
    pub nickname: String,
    pub clan_id: i32,
    pub clan_tag: String,
    pub hero: String,
    pub stats: BTreeMap<String, String>,
    pub inventory: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mastery: Option<MasteryProgression>,
}

fn parse_int(value: Option<&String>) -> i64 {
    let Some(value) = value.map(|value| value.trim()) else {
        return 0;
    };
    value.parse::<i64>().ok().or_else(|| value.parse::<f64>().ok().map(|value| value as i64)).unwrap_or_default()
}

fn parse_float(value: Option<&String>) -> f64 {
    value.and_then(|value| value.trim().parse::<f64>().ok()).filter(|value| value.is_finite()).unwrap_or_default()
}

impl PlayerRecord {
    pub fn int(&self, key: &str) -> i64 {
        parse_int(self.stats.get(key))
    }

    pub fn float(&self, key: &str) -> f64 {
        parse_float(self.stats.get(key))
    }

    pub fn text(&self, key: &str) -> &str {
        self.stats.get(key).map(String::as_str).unwrap_or_default()
    }

    pub fn ranked_rating_change(&self) -> f64 {
        self.float("amm_team_rating")
    }

    pub fn rating_change(&self, table: Table) -> f64 {
        match table {
            Table::Public if self.int("pub_count") == 1 => self.float("pub_skill"),
            Table::Public => 0.0,
            _ if self.int("amm_team_count") == 1 => self.ranked_rating_change(),
            _ => 0.0,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct MatchRecord {
    pub match_id: i32,
    pub server_id: i32,
    pub host: String,
    pub recorded: i64,
    pub table: Table,
    pub arranged_match_type: u8,
    pub server_flags: u16,
    pub server_name: String,
    pub match_name: String,
    pub max_players: i32,
    pub map: String,
    pub game_mode: String,
    pub time_played: i64,
    pub winning_team: i32,
    pub stats: BTreeMap<String, String>,
    pub team_stats: BTreeMap<String, BTreeMap<String, String>>,
    pub players: Vec<PlayerRecord>,
}

impl Default for MatchRecord {
    fn default() -> Self {
        Self {
            match_id: 0,
            server_id: 0,
            host: String::new(),
            recorded: 0,
            table: Table::Public,
            arranged_match_type: 0,
            server_flags: 0,
            server_name: String::new(),
            match_name: String::new(),
            max_players: 0,
            map: String::new(),
            game_mode: String::new(),
            time_played: 0,
            winning_team: 0,
            stats: BTreeMap::new(),
            team_stats: BTreeMap::new(),
            players: Vec::new(),
        }
    }
}

impl MatchRecord {
    pub fn int(&self, key: &str) -> i64 {
        parse_int(self.stats.get(key))
    }

    pub fn text(&self, key: &str) -> &str {
        self.stats.get(key).map(String::as_str).unwrap_or_default()
    }

    pub fn award_recipient(&self, key: &str) -> i32 {
        match self.stats.get(key).map(|value| value.trim()).filter(|value| !value.is_empty()) {
            Some(value) => value.parse().unwrap_or(-1),
            None => -1,
        }
    }

    fn awards(&self) -> Vec<(String, i32)> {
        std::iter::once("mvp")
            .chain(AWARDS)
            .map(|key| (key.to_string(), self.award_recipient(key)))
            .filter(|(_, recipient)| *recipient > 0)
            .collect()
    }

    pub fn winning_team_of(players: &[PlayerRecord]) -> i32 {
        let mut teams: Vec<i64> = players
            .iter()
            .filter(|player| player.int("wins") == 1 && player.int("losses") == 0)
            .map(|player| player.int("team"))
            .collect();
        teams.sort_unstable();
        teams.dedup();
        match teams.as_slice() {
            [team] => *team as i32,
            _ => 0,
        }
    }
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct StatsData {
    matches: Vec<MatchRecord>,
    accounts: BTreeMap<i32, AccountStats>,
}

pub struct MatchStats {
    path: PathBuf,
    data: StatsData,
}

impl MatchStats {
    pub fn open(path: &Path) -> anyhow::Result<Self> {
        let data = if path.exists() {
            let text = std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
            serde_json::from_str(&text).with_context(|| format!("parsing {}", path.display()))?
        } else {
            StatsData::default()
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

    pub fn account(&self, account_id: i32) -> AccountStats {
        self.data.accounts.get(&account_id).cloned().unwrap_or_default()
    }

    pub fn match_record(&self, match_id: i32) -> Option<&MatchRecord> {
        self.data.matches.iter().find(|record| record.match_id == match_id)
    }

    pub fn matches_for(&self, account_id: i32, limit: usize) -> Vec<(&MatchRecord, &PlayerRecord)> {
        let mut matches: Vec<(&MatchRecord, &PlayerRecord)> = self
            .data
            .matches
            .iter()
            .rev()
            .filter_map(|record| record.players.iter().find(|player| player.account_id == account_id).map(|player| (record, player)))
            .collect();
        matches.sort_by(|left, right| right.0.recorded.cmp(&left.0.recorded));
        matches.truncate(limit);
        matches
    }

    pub fn hero_product_id(&self, account_id: i32, hero: &str) -> i64 {
        self.data
            .matches
            .iter()
            .rev()
            .flat_map(|record| record.players.iter())
            .filter(|player| player.account_id == account_id && player.hero.eq_ignore_ascii_case(hero))
            .map(|player| player.int("hero_id"))
            .find(|id| *id > 0)
            .unwrap_or_default()
    }

    pub fn hero_usage(&self) -> Vec<(String, i64, i64)> {
        let mut usage: Vec<(String, i64, i64)> = Vec::new();
        for stats in self.data.accounts.values() {
            for table in Table::ALL {
                for (hero, counters) in &stats.get(table).heroes {
                    let wins = counters.get("wins").copied().unwrap_or_default();
                    let losses = counters.get("losses").copied().unwrap_or_default();
                    match usage.iter_mut().find(|(name, _, _)| name.eq_ignore_ascii_case(hero)) {
                        Some(entry) => {
                            entry.1 += wins;
                            entry.2 += losses;
                        }
                        None => usage.push((hero.clone(), wins, losses)),
                    }
                }
            }
        }
        usage.sort_by(|left, right| left.0.cmp(&right.0));
        usage
    }

    pub fn record(&mut self, mut record: MatchRecord) -> anyhow::Result<Vec<(i32, Currency)>> {
        let players = std::mem::take(&mut record.players);
        let match_id = record.match_id;
        let (position, created) = match self.data.matches.iter().position(|existing| existing.match_id == match_id) {
            Some(position) => {
                warn!("statistics for match {match_id} were already submitted; only new players are added");
                (position, false)
            }
            None => {
                self.data.matches.push(record);
                (self.data.matches.len() - 1, true)
            }
        };
        let table = self.data.matches[position].table;
        let awards = self.data.matches[position].awards();
        let mut rewards = Vec::new();
        for mut player in players {
            if self.data.matches[position].players.iter().any(|existing| existing.account_id == player.account_id) {
                warn!("statistics for {} in match {match_id} were already submitted", player.nickname);
                continue;
            }
            let stats = self.data.accounts.entry(player.account_id).or_default();
            let mut reward = match_reward(match_id, &player);
            if stats.matches_played() < POST_SIGNUP_BONUS_MATCHES {
                reward += POST_SIGNUP_BONUS;
            }
            stats.get_mut(table).apply(table, &awards, &player);
            if let Some((progression, level_reward)) = stats.mastery.accumulate(table, &player) {
                player.mastery = Some(progression);
                reward += level_reward;
            }
            rewards.push((player.account_id, reward));
            self.data.matches[position].players.push(player);
        }
        if created || !rewards.is_empty() {
            self.save()?;
        }
        Ok(rewards)
    }

    pub fn reset_stats(&mut self, account_id: i32, tables: &[Table], ratings: &[Table]) -> anyhow::Result<()> {
        let stats = self.data.accounts.entry(account_id).or_default();
        for table in tables {
            let current = stats.get_mut(*table);
            let placement = if *table == Table::Public { None } else { current.placement.take() };
            *current = TableStats { rating: current.rating, placement, ..TableStats::default() };
        }
        for table in ratings {
            stats.get_mut(*table).rating = DEFAULT_RATING;
        }
        self.save()
    }

    pub fn set_file_size(&mut self, match_id: i32, size: i64) -> anyhow::Result<()> {
        let Some(record) = self.data.matches.iter_mut().find(|record| record.match_id == match_id) else { return Ok(()) };
        record.stats.insert("file_size".to_string(), size.to_string());
        self.save()
    }

    pub fn rename_player(&mut self, account_id: i32, nickname: &str) -> anyhow::Result<()> {
        let mut changed = false;
        for player in self.data.matches.iter_mut().flat_map(|record| record.players.iter_mut()) {
            if player.account_id == account_id && player.nickname != nickname {
                player.nickname = nickname.to_string();
                changed = true;
            }
        }
        if changed { self.save() } else { Ok(()) }
    }

    fn save_mastery(&self, account_id: i32) {
        if let Err(error) = self.save() {
            warn!("could not save the mastery of account {account_id}: {error:#}");
        }
    }

    fn latest_mastery_match(&self, account_id: i32) -> Option<i32> {
        self.data
            .matches
            .iter()
            .enumerate()
            .filter(|(_, record)| record.players.iter().any(|player| player.account_id == account_id && player.mastery.is_some()))
            .max_by_key(|(index, record)| (record.recorded, *index))
            .map(|(_, record)| record.match_id)
    }

    pub fn mastery_boost_refusal(&self, account_id: i32, match_id: i32) -> Option<MasteryRefusal> {
        let participant = self.match_record(match_id).and_then(|record| record.players.iter().find(|player| player.account_id == account_id));
        let Some((player, progression)) = participant.and_then(|player| player.mastery.map(|progression| (player, progression))) else {
            return Some(MasteryRefusal::new(6, format!("No Mastery Data Exists For Match ID {match_id}")));
        };
        if progression.boosted() {
            return Some(MasteryRefusal::new(4, "A Hero Mastery Boost Has Already Been Applied To This Match"));
        }
        let level = self.data.accounts.get(&account_id).map(|stats| stats.mastery.level(&player.hero)).unwrap_or_default();
        if level >= MAXIMUM_MASTERY_LEVEL {
            return Some(MasteryRefusal::new(1, "Hero Mastery Boosts Cannot Be Applied To A Hero At The Maximum Mastery Level"));
        }
        if self.latest_mastery_match(account_id) != Some(match_id) {
            return Some(MasteryRefusal::new(5, "Hero Mastery Boosts May Only Be Applied To Your Most Recent Mastery Match"));
        }
        None
    }

    pub fn boost_mastery(&mut self, account_id: i32, match_id: i32, super_boost: bool) -> Result<Currency, MasteryRefusal> {
        if let Some(refusal) = self.mastery_boost_refusal(account_id, match_id) {
            return Err(refusal);
        }
        let data = &mut self.data;
        let participant = data
            .matches
            .iter_mut()
            .find(|record| record.match_id == match_id)
            .and_then(|record| record.players.iter_mut().find(|player| player.account_id == account_id));
        let (Some(player), Some(stats)) = (participant, data.accounts.get_mut(&account_id)) else {
            return Err(MasteryRefusal::new(6, format!("No Mastery Data Exists For Match ID {match_id}")));
        };
        let Some(progression) = player.mastery.as_mut() else {
            return Err(MasteryRefusal::new(6, format!("No Mastery Data Exists For Match ID {match_id}")));
        };
        let mastery = &mut stats.mastery;
        let current = mastery.experience(&player.hero);
        let gained = if super_boost {
            if mastery.super_boosts < 1 {
                return Err(MasteryRefusal::new(3, "Not Enough Super Mastery Boosts"));
            }
            mastery.super_boosts -= 1;
            progression.super_boost_experience = next_mastery_threshold(current) - current;
            progression.super_boost_experience
        } else {
            if mastery.boosts < 1 {
                return Err(MasteryRefusal::new(3, "Not Enough Mastery Boosts"));
            }
            mastery.boosts -= 1;
            progression.boost_experience = progression.regular_boost_experience();
            progression.boost_experience
        };
        let reward = mastery.gain(&player.hero, gained);
        info!("account {account_id} boosted {} by {gained} mastery experience in match {match_id}", player.hero);
        self.save_mastery(account_id);
        Ok(reward)
    }

    pub fn take_mastery_reward(&mut self, account_id: i32, level: i32) -> Result<Currency, MasteryRefusal> {
        let Some(reward) = mastery_rewards().find(|reward| reward.level == level) else {
            return Err(MasteryRefusal::new(5, format!("No Level {level} Reward Found")));
        };
        let requires = || MasteryRefusal::new(4, format!("Level {level} Reward Requires A Total Mastery Level Of {level}"));
        let Some(stats) = self.data.accounts.get_mut(&account_id) else {
            return Err(requires());
        };
        let mastery = &mut stats.mastery;
        if mastery.claimed(level) {
            return Err(MasteryRefusal::new(3, format!("Level {level} Reward Has Already Been Obtained")));
        }
        if mastery.total_level() < level {
            return Err(requires());
        }
        match reward.product_id {
            MASTERY_BOOST_PRODUCT => mastery.boosts += reward.quantity,
            MASTERY_BOOST_BUNDLE_PRODUCT => mastery.boosts += MASTERY_BOOST_BUNDLE_SIZE,
            SUPER_MASTERY_BOOST_PRODUCT => mastery.super_boosts += reward.quantity,
            _ => {}
        }
        mastery.claimed_rewards.push(level);
        info!("account {account_id} claimed the level {level} mastery reward");
        self.save_mastery(account_id);
        Ok(reward.currency)
    }
}

static STORE: OnceLock<Mutex<MatchStats>> = OnceLock::new();

fn lock(mutex: &Mutex<MatchStats>) -> MutexGuard<'_, MatchStats> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub fn install(store: MatchStats) -> &'static Mutex<MatchStats> {
    STORE.get_or_init(|| Mutex::new(store))
}

pub fn account_stats(account_id: i32) -> AccountStats {
    STORE.get().map(|store| lock(store).account(account_id)).unwrap_or_default()
}
