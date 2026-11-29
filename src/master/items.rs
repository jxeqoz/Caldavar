use std::collections::HashMap;
use std::sync::LazyLock;

use crate::php::PhpArray;
use crate::store::Account;

const STORE_ITEMS: &str = include_str!("store_items.txt");

pub const DEFAULT_SELECTED: [&str; 3] = ["ai.Default Icon", "cc.white", "t.Standard"];

pub struct Item {
    pub id: i32,
    pub code: &'static str,
    pub resource: &'static str,
}

impl Item {
    pub fn prefix(&self) -> &'static str {
        self.code.split('.').next().unwrap_or_default()
    }
}

static ITEMS: LazyLock<Vec<Item>> = LazyLock::new(|| {
    STORE_ITEMS
        .lines()
        .filter_map(|line| {
            let mut fields = line.splitn(3, '|');
            let id = fields.next()?.trim().parse().ok()?;
            let code = fields.next()?.trim();
            let resource = fields.next().unwrap_or_default().trim();
            Some(Item { id, code, resource })
        })
        .collect()
});

static OWNED: LazyLock<Vec<&'static str>> = LazyLock::new(|| {
    let mut owned: Vec<&'static str> = DEFAULT_SELECTED.to_vec();
    for item in ITEMS.iter() {
        if !owned.contains(&item.code) {
            owned.push(item.code);
        }
    }
    owned
});

static BY_CODE: LazyLock<HashMap<&'static str, &'static Item>> =
    LazyLock::new(|| ITEMS.iter().map(|item| (item.code, item)).collect());

static BY_BARE_CODE: LazyLock<HashMap<&'static str, &'static str>> = LazyLock::new(|| {
    let mut map = HashMap::new();
    for code in OWNED.iter() {
        if let Some((_, bare)) = code.split_once('.') {
            map.entry(bare).or_insert(*code);
        }
    }
    map
});

static OWNED_LIST: LazyLock<PhpArray> = LazyLock::new(|| PhpArray::list(OWNED.iter().copied()));

static OWNED_INFO: LazyLock<PhpArray> = LazyLock::new(|| {
    let mut info = PhpArray::new();
    for code in OWNED.iter() {
        info.insert(
            *code,
            PhpArray::new()
                .set("data", "")
                .set("start_time", "")
                .set("end_time", "")
                .set("used", 0)
                .set("score", "0"),
        );
    }
    info
});

pub fn owned_count() -> usize {
    OWNED.len()
}

pub fn owned_list() -> PhpArray {
    OWNED_LIST.clone()
}

pub fn owned_info() -> PhpArray {
    OWNED_INFO.clone()
}

pub fn resolve(code: &str) -> Option<String> {
    let code = code.trim();
    if code.starts_with("custom_icon:") {
        return Some(format!("ai.{code}"));
    }
    if OWNED.contains(&code) {
        return Some(code.to_string());
    }
    BY_BARE_CODE.get(code).map(|code| code.to_string())
}

pub fn normalise_selection<'a>(codes: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    let mut selected: Vec<String> = Vec::new();
    for item in codes.into_iter().filter_map(resolve) {
        let prefix = item.split('.').next().unwrap_or_default().to_string();
        if prefix == "aa" || selected.iter().any(|existing| existing.starts_with(&format!("{prefix}."))) {
            continue;
        }
        selected.push(item);
    }
    selected
}

static BY_ID: LazyLock<HashMap<i32, &'static Item>> = LazyLock::new(|| ITEMS.iter().map(|item| (item.id, item)).collect());

pub fn by_id(id: i32) -> Option<&'static Item> {
    BY_ID.get(&id).copied()
}

pub fn by_prefix(prefix: &str) -> Vec<&'static Item> {
    ITEMS.iter().filter(|item| item.prefix() == prefix).collect()
}

static NAMES: LazyLock<HashMap<i32, &'static str>> = LazyLock::new(|| {
    include_str!("item_names.txt")
        .lines()
        .filter_map(|line| line.split_once('|'))
        .filter_map(|(id, name)| Some((id.parse().ok()?, name)))
        .collect()
});

pub struct Bundle {
    pub id: i32,
    pub code: &'static str,
    pub resource: &'static str,
    pub name: &'static str,
    pub gold: i32,
    pub silver: i32,
}

static BUNDLES: LazyLock<Vec<Bundle>> = LazyLock::new(|| {
    include_str!("store_bundles.txt")
        .lines()
        .filter_map(|line| {
            let fields: Vec<&'static str> = line.split('|').collect();
            let [id, code, resource, name, gold, silver] = fields.as_slice() else { return None };
            Some(Bundle {
                id: id.parse().ok()?,
                code,
                resource,
                name,
                gold: gold.parse().unwrap_or_default(),
                silver: silver.parse().unwrap_or_default(),
            })
        })
        .collect()
});

const FEATURED_ITEMS: [i32; 2] = [5514, 5516];
const FEATURED_BUNDLES: [(i32, &[usize]); 3] = [(5519, &[0]), (5520, &[1]), (5518, &[0, 1])];
const STORE_PAGE_SIZE: usize = 12;

fn bundle(id: i32) -> Option<&'static Bundle> {
    BUNDLES.iter().find(|bundle| bundle.id == id)
}

fn shown_price(gold: i32) -> String {
    if (9001..=9010).contains(&gold) && gold != 9006 { "9011".into() } else { gold.to_string() }
}

fn listing_tail(listing: PhpArray, account: &Account, category: i32, page: usize, total_pages: usize, host_time: &str) -> PhpArray {
    listing
        .set("totalPages", total_pages as i64)
        .set("totalPoints", account.gold_coins)
        .set("totalMMPoints", account.silver_coins)
        .set("categoryID", category)
        .set("currentPage", page as i64)
        .set("customAccountIcon", 0)
        .set("customAccountIconCost", 350)
        .set("customAccountIconCostMMP", 1000)
        .set("accountIconsUnlocked", 1)
        .set("timestamp", chrono::Utc::now().timestamp())
        .set("vaultHighlight", "NULL")
        .set("selectedUpgrades", selected_ids(account))
        .set("popupCode", -1)
        .set("responseCode", 1)
        .set("requestHostTime", host_time)
        .set("errorCode", 0)
}

fn featured_listing(account: &Account, host_time: &str) -> PhpArray {
    let featured: Vec<&Item> = FEATURED_ITEMS.iter().filter_map(|id| by_id(*id)).collect();
    let bundles: Vec<(&Bundle, &[usize])> =
        FEATURED_BUNDLES.iter().filter_map(|(id, included)| bundle(*id).map(|bundle| (bundle, *included))).collect();
    let join = |values: Vec<String>| values.join("|");
    let slots = featured.len().max(3);
    let repeat = |value: &str| join(vec![value.to_string(); slots]);
    let listing = PhpArray::new()
        .set("productPrices", "")
        .set("productNames", join(featured.iter().map(|item| item.bare_code().to_string()).collect()))
        .set("productIDs", join(featured.iter().map(|item| item.id.to_string()).collect()))
        .set("productAlreadyOwned", repeat("1"))
        .set("productLocalContent", join(featured.iter().map(|item| item.resource.to_string()).collect()))
        .set("productEligibility", "")
        .set("productIsBundle", repeat("1"))
        .set("productQuantity", repeat("-1"))
        .set("productWebContent", repeat("-1"))
        .set("productDescription", repeat("-1"))
        .set("specialBundles", repeat("-1~-1~-1~-1~-1"))
        .set("productCharges", repeat("-1~-1~-1~-1~-1~-1"))
        .set("productDurations", repeat("-1~-1~-1~-1~-1~-1~-1"))
        .set("productTimes", repeat("0,0"))
        .set("purchasable", repeat("1"))
        .set("productPremium", repeat("0"))
        .set("premium_mmp_cost", repeat("9002"))
        .set("productStats", repeat("-1~~0~0"))
        .set("productEnhancements", repeat(""))
        .set("productEnhancementIDs", repeat(""))
        .set("bundleIDs", join(bundles.iter().map(|(bundle, _)| bundle.id.to_string()).collect()))
        .set("bundleAlreadyOwned", join(bundles.iter().map(|_| "1".to_string()).collect()))
        .set(
            "bundleIncludedProducts",
            join(
                bundles
                    .iter()
                    .map(|(_, included)| {
                        (0..featured.len()).map(|index| if included.contains(&index) { "1" } else { "0" }).collect::<Vec<_>>().join("~")
                    })
                    .collect(),
            ),
        )
        .set("bundleNames", join(bundles.iter().map(|(bundle, _)| bundle.name.to_string()).collect()))
        .set("bundleLocalPaths", join(bundles.iter().map(|(bundle, _)| bundle.resource.to_string()).collect()))
        .set("bundleCosts", join(bundles.iter().map(|(bundle, _)| bundle.gold.to_string()).collect()))
        .set("chargesRemaining", "")
        .set("durationsRemaining", "");
    listing_tail(listing, account, 68, 1, 1, host_time)
}

fn bundle_listing(account: &Account, page: usize, host_time: &str) -> PhpArray {
    let total_pages = BUNDLES.len().div_ceil(STORE_PAGE_SIZE).max(1);
    let page = page.clamp(1, total_pages);
    let shown: Vec<&Bundle> = BUNDLES.iter().skip((page - 1) * STORE_PAGE_SIZE).take(STORE_PAGE_SIZE).collect();
    let join = |values: Vec<String>| values.join("|");
    let repeat = |value: &str| join(vec![value.to_string(); shown.len()]);
    let listing = PhpArray::new()
        .set("productPrices", join(shown.iter().map(|bundle| shown_price(bundle.gold)).collect()))
        .set("productIDs", join(shown.iter().map(|bundle| bundle.id.to_string()).collect()))
        .set("productAlreadyOwned", repeat("1"))
        .set("purchasable", repeat("1"))
        .set("productPremium", repeat("0"))
        .set("premium_mmp_cost", join(shown.iter().map(|bundle| bundle.silver.to_string()).collect()))
        .set("productCodes", join(shown.iter().map(|bundle| bundle.code.to_string()).collect()))
        .set("productLocalContent", join(shown.iter().map(|bundle| bundle.resource.to_string()).collect()))
        .set("productIsBundle", repeat("1"))
        .set("productsRequired", repeat(""))
        .set("productEligibility", "")
        .set("productCharges", repeat("-1~-1~-1~-1~-1~-1"))
        .set("productDurations", repeat("-1~-1~-1~-1~-1~-1~-1"))
        .set("chargesRemaining", "")
        .set("durationsRemaining", "")
        .set("vaultCategory74", repeat("0~0"));
    listing_tail(listing, account, 7, page, total_pages, host_time)
}

pub fn bundle_contents(bundle_id: i32) -> serde_json::Value {
    let Some(bundle) = bundle(bundle_id) else {
        return serde_json::json!({ "info": { "bundle_id": bundle_id.to_string(), "is_owned": true }, "list": [] });
    };
    let contents: Vec<&Item> = match FEATURED_BUNDLES.iter().find(|(id, _)| *id == bundle_id) {
        Some((_, included)) => included.iter().filter_map(|index| FEATURED_ITEMS.get(*index)).filter_map(|id| by_id(*id)).collect(),
        None => ITEMS.iter().filter(|item| item.resource == bundle.resource && item.prefix() != "ai").collect(),
    };
    let list: Vec<serde_json::Value> = contents
        .iter()
        .map(|item| {
            serde_json::json!({
                "product_id": item.id.to_string(),
                "item_code": item.code,
                "gold_coins": 0,
                "silver_coins": 0,
                "local_content": item.resource,
                "is_owned": true,
            })
        })
        .collect();
    serde_json::json!({
        "info": {
            "bundle_id": bundle.id.to_string(),
            "grab_bag": false,
            "prize_quantity": 0,
            "max_purchasable": 0,
            "gold_coins": bundle.gold,
            "silver_coins": bundle.silver,
            "is_owned": true,
            "ui_theme": "default",
            "model": "",
        },
        "list": list,
    })
}

impl Item {
    pub fn full_name(&self) -> &'static str {
        NAMES.get(&self.id).copied().unwrap_or_else(|| display_name(self))
    }

    pub fn bare_code(&self) -> &'static str {
        self.code.split_once('.').map(|(_, bare)| bare).unwrap_or(self.code)
    }

    pub fn type_name(&self) -> &'static str {
        match self.prefix() {
            "cc" => "Chat Color",
            "cs" => "Chat Symbol",
            "ai" => "Account Icon",
            "aa" => "Alt Avatar",
            "av" => "Alt Announcement",
            "t" => "Taunt",
            "c" => "Couriers",
            "h" => "Hero",
            "eap" => "EAP",
            "s" => "Status",
            "w" => "Ward",
            "en" => "Enhancement",
            _ => "Misc",
        }
    }

    pub fn category_name(&self) -> &'static str {
        match self.prefix() {
            "aa" => "Alt Avatar",
            "av" => "Alt Announcement",
            "c" => "Couriers",
            "h" => "Hero",
            "w" => "Ward",
            "t" => "Taunt",
            "eap" => "EAP",
            "cc" => "Name Color",
            "cs" => "Symbol",
            "ai" => "Account Icon",
            "en" => "Enhancement",
            "ma" => "Mastery",
            _ => "Misc",
        }
    }
}

pub fn owned_count_with_prefix(prefix: &str) -> usize {
    ITEMS.iter().filter(|item| item.prefix() == prefix).count()
}

fn display_name(item: &Item) -> &'static str {
    let bare = item.code.split_once('.').map(|(_, bare)| bare).unwrap_or(item.code);
    if item.prefix() == "aa" { bare.rsplit('.').next().unwrap_or(bare) } else { bare }
}

const PRODUCT_CATEGORIES: [(&str, &str); 10] = [
    ("Alt Avatar", "aa"),
    ("Taunt", "t"),
    ("Misc", "m"),
    ("Alt Announcement", "av"),
    ("Couriers", "c"),
    ("Hero", "h"),
    ("Ward", "w"),
    ("EAP", "eap"),
    ("Mastery", "ma"),
    ("Enhancement", "en"),
];

// CHost::ProcessProductListResponse `0x1808C2290`
// CHost::IsProductEnabled `0x1808C1C40`
// CClientAccount::CanAccessAltAvatar `0x1807391B0`
static PRODUCTS: LazyLock<PhpArray> = LazyLock::new(|| {
    let mut categories = PhpArray::new();
    for (category, prefix) in PRODUCT_CATEGORIES {
        let mut products = PhpArray::new();
        for item in ITEMS.iter().filter(|item| item.prefix() == prefix) {
            let bare = item.code.split_once('.').map(|(_, bare)| bare).unwrap_or(item.code);
            products.insert_index(
                item.id.into(),
                PhpArray::new()
                    .set("name", bare)
                    .set("cname", display_name(item))
                    .set("cost", 0)
                    .set("purchasable", true)
                    .set("premium", false)
                    .set("premium_mmp_cost", 0)
                    .set("dynamic", 0)
                    .set("local_path", None::<i32>),
            );
        }
        categories.insert(category, products);
    }
    let checksum = crate::crypto::name_id(&OWNED.join(","));
    PhpArray::new().set("products", categories).set("crc", checksum)
});

pub fn products() -> PhpArray {
    PRODUCTS.clone()
}

fn store_category_items(category: i32) -> Vec<&'static Item> {
    let prefix = match category {
        2 => "aa",
        3 => "ai",
        4 | 59 | 60 | 61 => "cs",
        5 => "av",
        6 => "m",
        16 => "cc",
        27 => "t",
        57 => "c",
        58 => "eap",
        71 => "h",
        74 => "w",
        75 => "en",
        76 => "cr",
        77 => "tb",
        78 => "te",
        79 => "sc",
        _ => return Vec::new(),
    };
    ITEMS
        .iter()
        .filter(|item| item.prefix() == prefix)
        .filter(|item| match category {
            59 => item.code.to_lowercase().contains("flag"),
            60 => !item.code.to_lowercase().contains("flag"),
            61 => false,
            _ => true,
        })
        .collect()
}

pub fn store_listing(account: &Account, category: i32, page: usize, host_time: &str) -> PhpArray {
    match category {
        68 => return featured_listing(account, host_time),
        7 => return bundle_listing(account, page, host_time),
        _ => {}
    }
    let all = store_category_items(category);
    let paginated = matches!(category, 5 | 27 | 16 | 75 | 57 | 78 | 74 | 6 | 7);
    let page_size = if paginated { 12 } else { all.len().max(1) };
    let total_pages = all.len().div_ceil(page_size).max(1);
    let page = page.clamp(1, total_pages);
    let shown: Vec<&Item> = all.iter().skip((page - 1) * page_size).take(page_size).copied().collect();
    let join = |values: Vec<String>| values.join("|");
    let repeat = |value: &str| join(vec![value.to_string(); shown.len()]);

    let mut listing = PhpArray::new()
        .set("productPrices", repeat("0"))
        .set("productIDs", join(shown.iter().map(|item| item.id.to_string()).collect()))
        .set("productAlreadyOwned", repeat("1"))
        .set("purchasable", repeat("1"))
        .set("productPremium", repeat("0"))
        .set("premium_mmp_cost", repeat("0"))
        .set("productCodes", join(shown.iter().map(|item| item.code.to_string()).collect()))
        .set("productLocalContent", join(shown.iter().map(|item| item.resource.to_string()).collect()))
        .set("productIsBundle", repeat("0"))
        .set("productsRequired", repeat(""))
        .set("productEligibility", "")
        .set("totalPages", total_pages as i64)
        .set("totalPoints", account.gold_coins)
        .set("totalMMPoints", account.silver_coins)
        .set("categoryID", category)
        .set("currentPage", page as i64)
        .set("customAccountIcon", 0)
        .set("customAccountIconCost", 350)
        .set("customAccountIconCostMMP", 1000)
        .set("accountIconsUnlocked", 1)
        .set("timestamp", chrono::Utc::now().timestamp())
        .set("vaultHighlight", "NULL")
        .set("selectedUpgrades", selected_ids(account));
    if matches!(category, 27 | 6) {
        listing = listing.set("tauntUnlocked", 1).set("tauntUnlockCost", 0).set("tauntUnlockCostMMP", 0);
    }
    listing.set("popupCode", -1).set("responseCode", 1).set("requestHostTime", host_time).set("errorCode", 0)
}

const VAULT_CATEGORIES: [(i32, &str); 14] = [
    (3, "ai"),
    (16, "cc"),
    (4, "cs"),
    (27, "t"),
    (77, "tb"),
    (5, "av"),
    (57, "c"),
    (74, "w"),
    (78, "te"),
    (76, "cr"),
    (79, "sc"),
    (75, "en"),
    (6, "m"),
    (58, "eap"),
];

pub fn selected_ids(account: &Account) -> String {
    account
        .selected_upgrades
        .iter()
        .filter_map(|code| match BY_CODE.get(code.as_str()) {
            Some(item) => Some(item.id.to_string()),
            None => code.strip_prefix("ai.").filter(|icon| icon.starts_with("custom_icon:")).map(str::to_string),
        })
        .collect::<Vec<_>>()
        .join("|")
}

pub fn vault(account: &Account, host_time: &str) -> PhpArray {
    let mut response = PhpArray::new();
    for (category, prefix) in VAULT_CATEGORIES {
        let entries: Vec<String> = ITEMS
            .iter()
            .filter(|item| item.prefix() == prefix)
            .map(|item| format!("{}`{}`{}", item.id, item.code, item.resource))
            .collect();
        response.insert(format!("vaultCategory{category}"), entries.join("|"));
    }
    response
        .set("requestHostTime", host_time)
        .set("responseCode", 2)
        .set("totalPoints", account.gold_coins)
        .set("totalMMPoints", account.silver_coins)
        .set("selectedUpgrades", selected_ids(account))
}
