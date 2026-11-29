use anyhow::bail;
use tracing::{debug, info};

use super::opcodes::{self, reject, status};
use super::packet::{PacketReader, PacketWriter};
use super::world::ChatClient;
use super::{Connection, channels, matchmaking, servers, social, wordle};
use crate::crypto::chat_auth_hash;
use crate::state::AppState;



pub fn handle(state: &AppState, connection: &mut Connection, opcode: u16, body: &[u8]) -> anyhow::Result<()> {
    let mut reader = PacketReader::new(body);
    if opcode == opcodes::CL_CONNECT {
        return login(state, connection, &mut reader);
    }
    let Some(account_id) = connection.identity else {
        debug!("ignoring opcode 0x{opcode:04X} before login");
        return Ok(());
    };

    match opcode {
        // CChatManager::JoiningGame `0x1806A5830`
        opcodes::JOINING_GAME => {
            let address = reader.str().unwrap_or_default();
            let mut world = state.world();
            if let Some(client) = world.clients.get_mut(&account_id) {
                client.status = status::JOINING_GAME;
                client.server_address = address;
            }
            world.broadcast_presence(account_id);
        }
        // CChatManager::FinishedJoiningGame `0x1806A54F0`
        opcodes::JOINED_GAME => {
            let match_name = reader.str().unwrap_or_default();
            let match_id = reader.i32().unwrap_or_default();
            let join_match_channel = reader.u8().unwrap_or(0) != 0;
            let mut world = state.world();
            if let Some(client) = world.clients.get_mut(&account_id) {
                client.status = status::IN_GAME;
                client.match_name = match_name;
                client.match_id = match_id;
                client.last_played_match_id = match_id;
            }
            if join_match_channel && match_id > 0 {
                world.join_match_channel(account_id, match_id);
            }
            world.broadcast_presence(account_id);
        }
        // CChatManager::LeftGame `0x1806A4640`
        opcodes::LEFT_GAME => {
            let mut world = state.world();
            if let Some(client) = world.clients.get_mut(&account_id) {
                client.status = status::CONNECTED;
                client.server_address.clear();
                client.match_name.clear();
                client.match_id = 0;
            }
            world.leave_match_channels(account_id);
            world.broadcast_presence(account_id);
        }
        opcodes::TMM_CAMPAIGN_STATS => {
            connection.send(campaign_stats(account_id));
            connection.send(popularity());
        }
        // CChatManager::RequestTMMPopularityUpdate `0x1806E9920`
        opcodes::TMM_POPULARITY_UPDATE => connection.send(popularity()),
        opcodes::TRACK_PLAYER_ACTION => {}
        // CChatManager::SubmitChatMessage `0x1806E9D20`
        opcodes::CHANNEL_MSG => {
            let mut world = state.world();
            if !wordle::handle_message(state, &mut world, account_id, body)? {
                channels::handle(&mut world, account_id, opcode, &mut reader)?;
            }
        }
        opcodes::JOIN_CHANNEL | opcodes::JOIN_CHANNEL_PASSWORD => {
            let name = PacketReader::new(body).str().unwrap_or_default();
            let mut world = state.world();
            if opcode == opcodes::JOIN_CHANNEL && name == "WORDLE" {
                wordle::join(state, &mut world, account_id);
            } else {
                channels::handle(&mut world, account_id, opcode, &mut reader)?;
                wordle::welcome(state, &world, account_id, &name);
            }
        }
        // RequestSMUpload `0x180714E20`
        opcodes::UPLOAD_REQUEST => {
            let match_id = reader.i32()?;
            let extension = reader.str().unwrap_or_default();
            servers::request_upload(state, account_id, match_id, &extension);
        }
        _ => {
            let handled = channels::handle(&mut state.world(), account_id, opcode, &mut reader)?
                || social::handle(state, account_id, opcode, &mut reader)?
                || matchmaking::handle(state, account_id, opcode, &mut reader)?;
            if !handled {
                debug!("account {account_id}: unhandled client opcode 0x{opcode:04X} ({} bytes)", body.len());
            }
        }
    }
    Ok(())
}

// BuildChatConnect `0x1806D38D0`
// CopyLoginToChatManager `0x1806E01C0`
fn login(state: &AppState, connection: &mut Connection, reader: &mut PacketReader) -> anyhow::Result<()> {
    if connection.identity.is_some() {
        bail!("second login on the same connection");
    }
    let account_id = reader.i32()?;
    let cookie = reader.str()?;
    let ip = reader.str()?;
    let auth_hash = reader.str()?;
    let _protocol_version = reader.i32()?;
    for _ in 0..4 {
        reader.u8()?;
    }
    let _os_build = reader.str()?;
    let _os_architecture = reader.str()?;
    let version = [reader.u8()?, reader.u8()?, reader.u8()?, reader.u8()?];
    let _crash_state = reader.u8()?;
    let chat_mode = reader.u8()?;
    let region = reader.str()?;
    let _language = reader.str()?;

    let refuse = |reason: u8, why: &str| {
        info!("chat login refused for account {account_id} from {}: {why}", connection.address);
        // HandleChatReject `0x1806BD610`
        connection.send(PacketWriter::new(opcodes::CL_REJECT).u8(reason).finish());
        connection.peer.close();
    };

    let Some(session) = state.session(&cookie) else {
        refuse(reject::AUTH_FAILED, "unknown cookie");
        return Ok(());
    };
    let Some(account) = state.account_by_id(account_id) else {
        refuse(reject::UNKNOWN, "unknown account");
        return Ok(());
    };
    if session.account_id != account.id {
        refuse(reject::AUTH_FAILED, "cookie belongs to another account");
        return Ok(());
    }
    if state.config.verify_chat_auth_hash && !chat_auth_hash(account_id, &ip, &cookie).eq_ignore_ascii_case(&auth_hash) {
        refuse(reject::AUTH_FAILED, "auth hash mismatch");
        return Ok(());
    }
    let version = version.map(|part| part.to_string()).join(".");
    if version != state.config.game_version {
        refuse(reject::BAD_VERSION, &format!("client version {version}"));
        return Ok(());
    }

    let mut world = state.world();
    if let Some(previous) = world.clients.get(&account_id) {
        previous.peer.send(PacketWriter::new(opcodes::CL_REJECT).u8(reject::ACCOUNT_SHARING).finish());
        previous.peer.send(PacketWriter::new(opcodes::LOGOUT).u8(1).finish());
        previous.peer.close();
    }
    remove_client(&mut world, account_id);
    let profile = social::Profile::load(&state.accounts(), &account);

    connection.identity = Some(account_id);
    // HandleChatAccept `0x1806BDA80`
    connection.send(PacketWriter::new(opcodes::CL_ACCEPT).finish());
    // HandleChatOptions `0x180694E90`
    connection.send(
        PacketWriter::new(opcodes::OPTIONS)
            .bool(false)
            .bool(true)
            .bool(false)
            .bool(false)
            .bool(false)
            .bool(true)
            .str("")
            .finish(),
    );

    let mut client = ChatClient {
        peer: connection.peer.clone(),
        account_id,
        name: account.name.clone(),
        display_name: account.name.clone(),
        status: status::CONNECTED,
        chat_mode: chat_mode.min(opcodes::chat_mode::INVISIBLE),
        chat_mode_reason: String::new(),
        channels: Vec::new(),
        group_id: None,
        reached_via: connection.local_address.ip().to_canonical().to_string(),
        friends: Vec::new(),
        ignored: Vec::new(),
        staff: false,
        clan: None,
        name_colour: String::new(),
        icon: String::new(),
        chat_symbol: String::new(),
        server_address: String::new(),
        match_name: String::new(),
        match_id: 0,
        last_played_match_id: 0,
        last_messages: Vec::new(),
    };
    profile.apply(&mut client);
    world.clients.insert(account_id, client);
    connection.send(world.initial_status(account_id));
    world.broadcast_presence(account_id);
    info!("{} (account {account_id}) logged in to chat from {} region {region}", account.name, connection.address);
    Ok(())
}

pub fn disconnected(state: &AppState, connection: &Connection) {
    let Some(account_id) = connection.identity else { return };
    let mut world = state.world();
    let still_current = world
        .clients
        .get(&account_id)
        .is_some_and(|client| client.peer.connection_id == connection.peer.connection_id);
    if !still_current {
        return;
    }
    let visible = world.clients.get(&account_id).is_some_and(|client| !client.invisible());
    remove_client(&mut world, account_id);
    drop(world);
    info!("account {account_id} left chat");
    if visible {
        let now = chrono::Utc::now().timestamp();
        if let Err(error) = state.accounts().update_account(account_id, |account| account.last_seen.replace(now) != Some(now)) {
            tracing::warn!("could not record when account {account_id} was last seen: {error:#}");
        }
    }
}

fn remove_client(world: &mut super::world::World, account_id: i32) {
    if !world.clients.contains_key(&account_id) {
        return;
    }
    world.broadcast_offline(account_id);
    world.leave_all_channels(account_id);
    matchmaking::leave_group(world, account_id);
    world.clan_invites.retain(|target, invite| *target != account_id && invite.origin != account_id);
    let abandoned: Vec<i32> = world
        .clan_creations
        .values()
        .filter(|creation| creation.founder == account_id || creation.members.contains(&account_id))
        .map(|creation| creation.founder)
        .collect();
    for founder in abandoned {
        world.clan_creations.remove(&founder);
    }
    world.clients.remove(&account_id);
}

fn campaign_stats(account_id: i32) -> Vec<u8> {
    let stats = crate::match_stats::account_stats(account_id);
    let mut packet = PacketWriter::new(opcodes::TMM_CAMPAIGN_STATS);
    for table in [&stats.ranked, &stats.casual] {
        let placement = table.placement.clone().unwrap_or_default();
        let level = if table.in_placement() { 0 } else { crate::match_stats::campaign_level(table.rating) };
        packet = packet
            .f32(table.rating as f32)
            .i32(level)
            .i32(table.wins as i32)
            .i32(table.losses as i32)
            .i32(0)
            .i32(table.games_played as i32)
            .i32(placement.len() as i32)
            .str(&placement);
    }
    packet.u8(1).u8(1).finish()
}

fn popularity() -> Vec<u8> {
    const MAPS: [(&str, u8); 3] = [("caldavar", 0), ("midwars", 2), ("riftwars", 3)];
    const GAME_TYPES: [u8; 7] = [1, 2, 3, 4, 5, 6, 7];
    const MODES: [&str; 25] = [
        "ap", "apg", "apd", "sd", "bd", "bp", "ar", "lp", "bb", "bbg", "bbr", "bm", "cm", "br", "km", "rd", "bdr",
        "cp", "fp", "sp", "ss", "sm", "hb", "mwb", "rb",
    ];
    const REGIONS: [(&str, u8); 9] = [
        ("USE", 0),
        ("USW", 1),
        ("EU", 2),
        ("PH", 5),
        ("TH", 6),
        ("RU", 9),
        ("AU", 11),
        ("LAT", 12),
        ("NEWERTH", 17),
    ];
    const MAP_MODES: [(&str, &[&str]); 3] = [("caldavar", &["rb"]), ("midwars", &["hb", "sd"]), ("riftwars", &["km"])];

    let join = |items: Vec<String>| items.join("|");
    let disabled_by_map: Vec<String> = MAP_MODES
        .iter()
        .flat_map(|(map, enabled)| {
            MODES.iter().filter(|mode| !enabled.contains(mode)).map(move |mode| format!("{map}->{mode}"))
        })
        .collect();

    let mut legend = String::from("maps:");
    for (map, index) in MAPS {
        legend.push_str(&format!("{map}-{index}|"));
    }
    legend.push_str("modes:");
    for (index, mode) in MODES.iter().enumerate() {
        legend.push_str(&format!("{mode}-{index}|"));
    }
    legend.push_str("regions:");
    for (region, index) in REGIONS {
        legend.push_str(&format!("{region}-{index}|"));
    }

    let mut packet = PacketWriter::new(opcodes::TMM_POPULARITY_UPDATE)
        .u8(1)
        .str(&join(MAPS.iter().map(|(map, _)| map.to_string()).collect()))
        .str(&join(GAME_TYPES.iter().map(u8::to_string).collect()))
        .str(&join(MODES.iter().map(|mode| mode.to_string()).collect()))
        .str(&join(REGIONS.iter().map(|(region, _)| region.to_string()).collect()))
        .str("")
        .str("")
        .str(&join(disabled_by_map))
        .str("")
        .str("")
        .str(&legend);

    let rank_types = 2;
    let maps = MAPS.len();
    let game_types = GAME_TYPES.len();
    let blocks = maps * game_types * rank_types
        + game_types * maps * rank_types
        + MODES.len() * maps * game_types * rank_types
        + REGIONS.len() * maps * game_types * rank_types;
    packet = packet.bytes(&vec![10u8; blocks]);
    packet.i32(0).finish()
}
