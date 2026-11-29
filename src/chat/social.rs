use tracing::{info, warn};

use super::opcodes::{self, chat_mode, status};
use super::packet::{PacketReader, PacketWriter};
use super::world::{ChatClient, ClanCreation, ClanInvite, ClientClan, World, strip_clan_tag};
use crate::state::AppState;
use crate::store::{Account, AccountStore, AccountType, ClanTier, FRIEND_LIMIT};

const MESSAGE_MAX_CHARS: usize = 250;

mod buddy_add {
    pub const FAILED: u8 = 0;
    pub const SENT: u8 = 1;
    pub const RECEIVED: u8 = 2;
    pub const DUPLICATE: u8 = 3;
    pub const IGNORED: u8 = 4;
    pub const LIMIT: u8 = 5;
}

mod buddy_approve {
    pub const FAILED: u8 = 0;
    pub const APPROVER: u8 = 1;
    pub const REQUESTER: u8 = 2;
    pub const LIMIT: u8 = 3;
}

pub struct Profile {
    pub display_name: String,
    pub staff: bool,
    pub clan: Option<ClientClan>,
    pub friends: Vec<i32>,
    pub ignored: Vec<i32>,
    pub name_colour: String,
    pub icon: String,
    pub chat_symbol: String,
}

impl Profile {
    pub fn load(store: &AccountStore, account: &Account) -> Self {
        let clan = store.clan_of(account).map(|clan| ClientClan {
            id: clan.id,
            name: clan.name.clone(),
            tag: clan.tag.clone(),
            tier: account.clan_tier().code(),
        });
        Self {
            display_name: store.name_with_tag(account),
            staff: account.account_type == AccountType::Staff,
            clan,
            friends: account.friends.clone(),
            ignored: account.ignored.clone(),
            name_colour: account.name_colour(),
            icon: account.icon(),
            chat_symbol: account.chat_symbol(),
        }
    }

    pub fn apply(self, client: &mut ChatClient) -> bool {
        let changed = client.display_name != self.display_name
            || client.clan != self.clan
            || client.name_colour != self.name_colour
            || client.icon != self.icon
            || client.chat_symbol != self.chat_symbol;
        client.display_name = self.display_name;
        client.staff = self.staff;
        client.clan = self.clan;
        client.friends = self.friends;
        client.ignored = self.ignored;
        client.name_colour = self.name_colour;
        client.icon = self.icon;
        client.chat_symbol = self.chat_symbol;
        changed
    }
}

pub fn refresh(state: &AppState, world: &mut World, account_ids: &[i32]) -> Vec<i32> {
    let profiles: Vec<(i32, Profile)> = {
        let store = state.accounts();
        account_ids
            .iter()
            .filter_map(|id| store.by_id(*id).map(|account| (*id, Profile::load(&store, account))))
            .collect()
    };
    let mut changed = Vec::new();
    for (id, profile) in profiles {
        if let Some(client) = world.clients.get_mut(&id) {
            if profile.apply(client) {
                changed.push(id);
            }
        }
    }
    changed
}

// HandleUpdateStatus `0x1806C4680`
fn exchange_presence(world: &World, first: i32, second: i32) {
    for (from, to) in [(first, second), (second, first)] {
        if let Some(client) = world.clients.get(&from) {
            world.send_to(to, client.update_status(client.visible_status()));
        }
    }
}

pub fn handle(state: &AppState, account_id: i32, opcode: u16, reader: &mut PacketReader) -> anyhow::Result<bool> {
    let mut world = state.world();
    let world = &mut *world;
    match opcode {
        opcodes::WHISPER => {
            let target = reader.str()?;
            let message = reader.str()?;
            whisper(world, account_id, &target, &message);
        }
        opcodes::SET_CHAT_MODE_TYPE => {
            let mode = reader.u8()?;
            let reason = reader.str().unwrap_or_default();
            set_chat_mode(world, account_id, mode, reason);
        }
        opcodes::REQUEST_BUDDY_ADD => {
            let target = reader.str()?;
            buddy_request(state, world, account_id, &target)?;
        }
        opcodes::REQUEST_BUDDY_APPROVE => {
            let requester = reader.str()?;
            buddy_approve(state, world, account_id, &requester)?;
        }
        opcodes::NOTIFY_BUDDY_REMOVE => {
            let removed = reader.i32()?;
            refresh(state, world, &[account_id, removed]);
            if let Some(client) = world.clients.get(&account_id) {
                world.send_to(removed, client.update_status(status::DISCONNECTED));
            }
        }
        opcodes::IM => {
            let target = reader.str()?;
            let message = reader.str()?;
            let send_info = reader.u8().unwrap_or(0);
            instant_message(world, account_id, &target, &message, send_info == 1);
        }
        opcodes::WHISPER_BUDDIES => {
            let message = reader.str()?;
            whisper_buddies(world, account_id, &message);
        }
        opcodes::MESSAGE_ALL => {
            let kind = reader.u8()?;
            let _value = reader.i32()?;
            let message = reader.str()?;
            message_all(world, account_id, kind, &message);
        }
        opcodes::USER_INFO => {
            let target = reader.str()?;
            user_info(state, world, account_id, &target);
        }
        // RequestUserStatus `0x18070E7A0`
        opcodes::CL_GET_USER_STATUS => {
            let target = reader.str()?;
            user_status(world, account_id, &target);
        }
        // CChatManager::JoinGame `0x180702D30`
        opcodes::STAFF_JOIN_MATCH_REQUEST => {
            let target = reader.str()?;
            staff_join_match(world, account_id, &target);
        }
        opcodes::INVITE_USER_ID => {
            let target = reader.i32()?;
            invite(world, account_id, Some(target));
        }
        opcodes::INVITE_USER_NAME => {
            let target = reader.str()?;
            let target = world.client_id_by_name(&target);
            invite(world, account_id, target);
        }
        opcodes::INVITE_REJECTED => {
            let inviter = reader.i32()?;
            invite_rejected(world, account_id, inviter);
        }
        opcodes::REQUEST_GAME_INFO => {
            let target = reader.str()?;
            game_info(world, account_id, &target);
        }
        opcodes::PLAYER_SPECTATE_REQUEST => {
            let _sub_type = reader.u8()?;
            let spectatee = reader.str()?;
            let mentor = reader.u8()?;
            let server = reader.str()?;
            spectate(world, account_id, &spectatee, mentor, &server);
        }
        // CClientAccount::RefreshUpgrades `0x180737510`
        opcodes::CL_REFRESH_UPGRADES => {
            if !refresh(state, world, &[account_id]).is_empty() {
                world.broadcast_presence(account_id);
            }
        }
        opcodes::CLAN_WHISPER => {
            let message = reader.str()?;
            clan_whisper(world, account_id, &message);
        }
        opcodes::CLAN_CREATE_REQUEST => {
            let name = reader.str()?;
            let tag = reader.str()?;
            let mut members = Vec::new();
            for _ in 0..4 {
                members.push(reader.str().unwrap_or_default());
            }
            clan_create(state, world, account_id, name.trim(), tag.trim(), &members);
        }
        opcodes::CLAN_ADD_MEMBER => {
            let target = reader.str()?;
            clan_invite(world, account_id, &target);
        }
        opcodes::CLAN_ADD_ACCEPTED => clan_accept(state, world, account_id)?,
        opcodes::CLAN_ADD_REJECTED => clan_reject(world, account_id),
        opcodes::CLAN_PROMOTE_NOTIFY | opcodes::CLAN_DEMOTE_NOTIFY => {
            let target = reader.i32()?;
            clan_rank_notify(state, world, account_id, target);
        }
        opcodes::CLAN_REMOVE_NOTIFY => {
            let target = reader.i32()?;
            clan_remove_notify(state, world, account_id, target);
        }
        _ => return Ok(false),
    }
    Ok(true)
}

fn truncate(message: &str) -> String {
    message.chars().take(MESSAGE_MAX_CHARS).collect()
}

// HandleChatModeAutoResponse `0x1806B7C90`
fn auto_response(world: &World, to: i32, from: &ChatClient, text: &str) {
    let reason = if from.chat_mode_reason.is_empty() { text.to_string() } else { from.chat_mode_reason.clone() };
    world.send_to(
        to,
        PacketWriter::new(opcodes::CHAT_MODE_AUTO_RESPONSE).u8(from.chat_mode).str(&from.name).str(&reason).finish(),
    );
}

// HandleWhisper `0x1806C9140`
// HandleWhisperFailed `0x1806C8C80`
fn whisper(world: &mut World, account_id: i32, target_name: &str, message: &str) {
    if message.is_empty() || !world.clients.get_mut(&account_id).is_some_and(ChatClient::allow_message) {
        return;
    }
    let message = truncate(message);
    let Some(sender) = world.clients.get(&account_id) else { return };
    let failed = || PacketWriter::new(opcodes::WHISPER_FAILED).str(target_name).str(&message).finish();
    let Some(target) = world.client_by_name(target_name) else {
        sender.peer.send(failed());
        return;
    };
    match target.chat_mode {
        chat_mode::INVISIBLE => sender.peer.send(failed()),
        chat_mode::DND => {
            sender.peer.send(failed());
            auto_response(world, account_id, target, "Do Not Disturb");
        }
        mode => {
            target.peer.send(PacketWriter::new(opcodes::WHISPER).str(&sender.name).str(&message).finish());
            if mode == chat_mode::AFK {
                auto_response(world, account_id, target, "Away From Keyboard");
            }
        }
    }
}

// HandleSetChatModeType `0x1806B80B0`
fn set_chat_mode(world: &mut World, account_id: i32, mode: u8, reason: String) {
    let Some(client) = world.clients.get_mut(&account_id) else { return };
    let was_invisible = client.invisible();
    client.chat_mode = mode.min(chat_mode::INVISIBLE);
    client.chat_mode_reason = reason.clone();
    client.peer.send(PacketWriter::new(opcodes::SET_CHAT_MODE_TYPE).u8(client.chat_mode).str(&reason).finish());
    if was_invisible != client.invisible() {
        world.broadcast_presence(account_id);
    }
}

// HandleInstantMessage `0x1806C7A40`
// HandleInstantMessageFailed `0x1806C7430`
fn instant_message(world: &mut World, account_id: i32, target_name: &str, message: &str, send_info: bool) {
    if message.is_empty() || !world.clients.get_mut(&account_id).is_some_and(ChatClient::allow_message) {
        return;
    }
    let message = truncate(message);
    let Some(sender) = world.clients.get(&account_id) else { return };
    let Some(target) = world.client_by_name(target_name).filter(|target| !target.invisible()) else {
        sender.peer.send(PacketWriter::new(opcodes::IM_FAILED).str(target_name).finish());
        return;
    };
    if send_info {
        target.peer.send(sender.write_info(PacketWriter::new(opcodes::IM).u8(1)).str(&message).finish());
        sender.peer.send(target.write_info(PacketWriter::new(opcodes::IM).u8(2)).str(&message).finish());
    } else {
        target.peer.send(PacketWriter::new(opcodes::IM).u8(0).str(&sender.name).str(&message).finish());
    }
}

// HandleWhisperBuddies `0x1806C8E50`
fn whisper_buddies(world: &mut World, account_id: i32, message: &str) {
    if message.is_empty() || !world.clients.get_mut(&account_id).is_some_and(ChatClient::allow_message) {
        return;
    }
    let Some(sender) = world.clients.get(&account_id) else { return };
    let frame = PacketWriter::new(opcodes::WHISPER_BUDDIES).str(&sender.name).str(&truncate(message)).finish();
    for friend in &sender.friends {
        if world.clients.get(friend).is_some_and(|client| client.chat_mode != chat_mode::DND) {
            world.send_to(*friend, frame.clone());
        }
    }
}

// HandleMessageAll `0x1806BE640`
fn message_all(world: &World, account_id: i32, kind: u8, message: &str) {
    let Some(sender) = world.clients.get(&account_id).filter(|client| client.staff) else { return };
    if kind != 0 {
        warn!("{} asked for a scheduled-match broadcast, which is not supported", sender.name);
        return;
    }
    let frame = PacketWriter::new(opcodes::MESSAGE_ALL).str(&sender.name).str(message).finish();
    for client in world.clients.values() {
        client.peer.send(frame.clone());
    }
}

fn plural(count: i64, unit: &str) -> String {
    format!("{count} {unit}{} ago", if count == 1 { "" } else { "s" })
}

fn last_seen_text(last_seen: Option<i64>) -> String {
    use chrono::TimeZone;
    let Some(when) = last_seen.and_then(|timestamp| chrono::Utc.timestamp_opt(timestamp, 0).single()) else {
        return "an unknown time".to_string();
    };
    let seconds = (chrono::Utc::now() - when).num_seconds().max(0);
    let relative = match seconds {
        0..60 => "just now".to_string(),
        60..3_600 => plural(seconds / 60, "minute"),
        3_600..86_400 => plural(seconds / 3_600, "hour"),
        _ => plural(seconds / 86_400, "day"),
    };
    format!("{} UTC ({relative})", when.format("%B %d, %Y at %-I:%M%p"))
}

// HandleUserInfoOffline `0x1806C2670`
fn offline_info(state: &AppState, target_name: &str) -> Vec<u8> {
    let store = state.accounts();
    match store.by_name(strip_clan_tag(target_name)).filter(|account| account.account_type != AccountType::ServerHost) {
        Some(account) => PacketWriter::new(opcodes::USER_INFO_OFFLINE)
            .str(&store.name_with_tag(account))
            .str(&last_seen_text(account.last_seen))
            .finish(),
        None => PacketWriter::new(opcodes::USER_INFO_NO_EXIST).str(target_name).finish(),
    }
}

// HandleUserStatus `0x1806C3120`
fn user_status(world: &World, account_id: i32, target_name: &str) {
    let (name, shown) = match world.client_by_name(target_name) {
        Some(target) => (target.name.clone(), target.visible_status()),
        None => (strip_clan_tag(target_name).to_string(), status::DISCONNECTED),
    };
    world.send_to(account_id, PacketWriter::new(opcodes::CL_USER_STATUS).str(&name).u8(shown).finish());
}

fn staff_join_match(world: &World, account_id: i32, target_name: &str) {
    let Some(staff) = world.clients.get(&account_id).filter(|client| client.staff) else { return };
    let target = world
        .client_by_name(target_name)
        .filter(|target| target.status == status::JOINING_GAME || target.status == status::IN_GAME)
        .filter(|target| !target.server_address.is_empty());
    let Some(target) = target else {
        super::channels::system_message(world, account_id, "Staff", &format!("{target_name} is not in a match."));
        return;
    };
    let address = match server_for_address(world, &target.server_address) {
        Some(server) => format!("{}:{}", crate::state::address_for_peer(&server.address, &staff.reached_via), server.port),
        None => target.server_address.clone(),
    };
    info!("{} joins the match of {} at {address}", staff.name, target.name);
    // ChatCommandDispatch `0x1806D1020`
    staff.peer.send(PacketWriter::new(opcodes::STAFF_JOIN_MATCH_RESPONSE).str(&address).finish());
}

// HandleUserInfoNoExist `0x1806C28E0`
// HandleUserInfoOnline `0x1806C19A0`
// HandleUserInfoInGame `0x1806C2070`
fn user_info(state: &AppState, world: &World, account_id: i32, target_name: &str) {
    let reply = match world.client_by_name(target_name).filter(|target| !target.invisible()) {
        None => offline_info(state, target_name),
        Some(target) if target.status == status::JOINING_GAME => {
            PacketWriter::new(opcodes::USER_INFO_IN_GAME).str(&target.name).str("").str("").finish()
        }
        Some(target) if target.status == status::IN_GAME => {
            PacketWriter::new(opcodes::USER_INFO_IN_GAME).str(&target.name).str(&target.match_name).str("").finish()
        }
        Some(target) => {
            let visible: Vec<&str> = target
                .channels
                .iter()
                .filter_map(|key| world.channels.get(key))
                .filter(|channel| channel.flags & (super::world::CHANNEL_HIDDEN | super::world::CHANNEL_SERVER) == 0)
                .map(|channel| channel.name.as_str())
                .collect();
            let mut packet = PacketWriter::new(opcodes::USER_INFO_ONLINE).str(&target.name).i32(visible.len() as i32);
            for name in visible {
                packet = packet.str(name);
            }
            packet.finish()
        }
    };
    world.send_to(account_id, reply);
}

// CChatManager::SendServerInvite `0x1807086F0`
// CChatManager::SendServerInvite `0x1807087F0`
// HandleInvitedToServer `0x1806C2B20`
fn invite(world: &World, account_id: i32, target: Option<i32>) {
    let Some(sender) = world.clients.get(&account_id) else { return };
    let target = target.filter(|id| *id != account_id).and_then(|id| world.clients.get(&id));
    let Some(target) = target.filter(|target| !target.invisible()) else {
        sender.peer.send(PacketWriter::new(opcodes::INVITE_FAILED_USER).finish());
        return;
    };
    if sender.status != status::JOINING_GAME && sender.status != status::IN_GAME {
        sender.peer.send(PacketWriter::new(opcodes::INVITE_FAILED_GAME).finish());
        return;
    }
    if target.chat_mode == chat_mode::DND {
        return;
    }
    let mut packet = PacketWriter::new(opcodes::INVITED_TO_SERVER)
        .str(&sender.display_name)
        .i32(sender.account_id)
        .u8(sender.status)
        .u8(sender.flags())
        .str(&sender.name_colour)
        .str(&sender.icon)
        .str(&sender.server_address);
    if sender.status == status::IN_GAME {
        packet = packet.str(&sender.match_name).i32(sender.match_id);
    }
    target.peer.send(packet.i32(0).finish());
}

// CChatManager::RejectServerInvite `0x180708900`
fn invite_rejected(world: &World, account_id: i32, inviter: i32) {
    let Some(rejecter) = world.clients.get(&account_id) else { return };
    if inviter == account_id {
        return;
    }
    if let Some(inviter) = world.clients.get(&inviter).filter(|client| client.chat_mode != chat_mode::DND) {
        inviter.peer.send(PacketWriter::new(opcodes::INVITE_REJECTED).str(&rejecter.display_name).i32(account_id).finish());
    }
}

fn server_for_address<'a>(world: &'a World, address: &str) -> Option<&'a super::world::MatchServer> {
    world.servers.values().find(|server| {
        let own = format!("{}:{}", server.address, server.port);
        own.eq_ignore_ascii_case(address) || address.ends_with(&format!(":{}", server.port))
    })
}

fn game_phase(phase: i32, time_ms: i32) -> String {
    let duration = || {
        if time_ms <= 0 {
            return "Pre-Match".to_string();
        }
        let seconds = time_ms / 1000;
        format!("{}:{:02}:{:02}", seconds / 3600, seconds / 60 % 60, seconds % 60)
    };
    match phase {
        0 => "Ready To Host".into(),
        1 => "Lobby".into(),
        2 => "Banning".into(),
        3 => "Hero Select".into(),
        4..=6 => duration(),
        7 => "Finished".into(),
        8 => "Blind Banning".into(),
        9 => "Locking".into(),
        10 => "Lock Picking".into(),
        11 => "Shuffle Picking".into(),
        _ => "0:00:00".into(),
    }
}

// HandleRequestGameInfo `0x18069DE90`
fn game_info(world: &World, account_id: i32, target_name: &str) {
    let Some(target) = world.client_by_name(target_name) else { return };
    if target.status != status::JOINING_GAME && target.status != status::IN_GAME {
        return;
    }
    let Some(server) = server_for_address(world, &target.server_address) else { return };
    let game = &server.game;
    const CASUAL: u16 = 1 << 8;
    const GATED: u16 = 1 << 9;
    const HARDCORE: u16 = 1 << 14;
    let mut packet = PacketWriter::new(opcodes::REQUEST_GAME_INFO)
        .str(&target.name)
        .str(&game.game_name)
        .str(&game.map_name)
        .bool(game.flags & CASUAL != 0)
        .bool(game.flags & HARDCORE != 0)
        .bool(game.flags & GATED != 0)
        .str(&game.mode_name)
        .str(&game_phase(game.phase, game.time_ms));
    for index in 0..12 {
        packet = packet.str(game.team_and_players.get(index).map(String::as_str).unwrap_or_default());
    }
    world.send_to(account_id, packet.finish());
}

// CChatManager::SpectatePlayer `0x180702F90`
fn spectate(world: &World, account_id: i32, spectatee: &str, mentor: u8, server_address: &str) {
    let Some(spectator) = world.clients.get(&account_id) else { return };
    let Some(server) = server_for_address(world, server_address) else {
        warn!("{} asked to spectate on unknown server {server_address}", spectator.name);
        return;
    };
    let Some(peer) = server.chat.as_ref() else { return };
    peer.send(
        PacketWriter::new(opcodes::PLAYER_SPECTATE_REQUEST).u8(0).str(&spectator.name).str(spectatee).u8(mentor).finish(),
    );
}

// HandlePlayerSpectateRequest `0x18069C600`
pub fn spectate_response(world: &World, reader: &mut PacketReader) -> anyhow::Result<()> {
    let _sub_type = reader.u8()?;
    let spectator = reader.str()?;
    let spectatee = reader.str()?;
    let result = reader.u8()?;
    if let Some(client) = world.client_by_name(&spectator) {
        client.peer.send(PacketWriter::new(opcodes::PLAYER_SPECTATE_REQUEST).u8(1).str(&spectatee).u8(result).finish());
    }
    Ok(())
}

fn add_response(status_code: u8, notification_id: i32, name: &str) -> PacketWriter {
    PacketWriter::new(opcodes::REQUEST_BUDDY_ADD_RESPONSE).u8(status_code).i32(notification_id).str(name)
}

fn write_party(packet: PacketWriter, world: &World, store: &AccountStore, account: &Account) -> PacketWriter {
    let clan = store.clan_of(account);
    let shown_status = world.clients.get(&account.id).map(ChatClient::visible_status).unwrap_or(status::DISCONNECTED);
    let flags = world.clients.get(&account.id).map(ChatClient::flags).unwrap_or_default();
    packet
        .i32(account.id)
        .u8(shown_status)
        .u8(flags)
        .i32(clan.map(|clan| clan.id).unwrap_or_default())
        .str(clan.map(|clan| clan.name.as_str()).unwrap_or_default())
        .str(&account.chat_symbol())
        .str(&account.name_colour())
        .str(&account.icon())
        .i32(0)
}

fn approve_response(status_code: u8, friend_id: i32, notification_id: i32, name: &str) -> Vec<u8> {
    PacketWriter::new(opcodes::REQUEST_BUDDY_APPROVE_RESPONSE).u8(status_code).i32(friend_id).i32(notification_id).str(name).finish()
}

// HandleBuddyAddResponse `0x1806AE810`
fn buddy_request(state: &AppState, world: &mut World, account_id: i32, target_name: &str) -> anyhow::Result<()> {
    let mut store = state.accounts();
    let Some(requester) = store.by_id(account_id).cloned() else { return Ok(()) };
    let Some(target) = store.by_name(strip_clan_tag(target_name)).cloned().filter(|target| target.id != account_id) else {
        world.send_to(account_id, add_response(buddy_add::FAILED, 0, target_name).finish());
        return Ok(());
    };
    let target_display = store.name_with_tag(&target);
    let fail = |code: u8| add_response(code, 0, &target_display).finish();
    if target.ignored.contains(&account_id) {
        world.send_to(account_id, fail(buddy_add::IGNORED));
        return Ok(());
    }
    if requester.friends.contains(&target.id) || store.friend_request(account_id, target.id).is_some() {
        world.send_to(account_id, fail(buddy_add::DUPLICATE));
        return Ok(());
    }
    if requester.friends.len() >= FRIEND_LIMIT {
        world.send_to(account_id, fail(buddy_add::LIMIT));
        return Ok(());
    }
    let requester_display = store.name_with_tag(&requester);

    if let Some(mutual) = store.friend_request(target.id, account_id) {
        store.add_friendship(account_id, target.id)?;
        drop(store);
        info!("{} and {} are now friends", requester.name, target.name);
        world.send_to(account_id, approve_response(buddy_approve::REQUESTER, target.id, mutual.notification_id, &target_display));
        world.send_to(target.id, approve_response(buddy_approve::APPROVER, account_id, 0, &requester_display));
        refresh(state, world, &[account_id, target.id]);
        exchange_presence(world, account_id, target.id);
        return Ok(());
    }

    let notification_id = store.add_friend_request(account_id, target.id)?;
    let to_requester = write_party(add_response(buddy_add::SENT, 0, &target_display), world, &store, &target).finish();
    let to_target = write_party(add_response(buddy_add::RECEIVED, notification_id, &requester_display), world, &store, &requester).finish();
    drop(store);
    info!("{} sent {} a friend request", requester.name, target.name);
    world.send_to(account_id, to_requester);
    if world.clients.get(&target.id).is_some_and(|client| client.chat_mode != chat_mode::DND) {
        world.send_to(target.id, to_target);
    }
    Ok(())
}

// HandleBuddyApproveResponse `0x1806AE1B0`
fn buddy_approve(state: &AppState, world: &mut World, account_id: i32, requester_name: &str) -> anyhow::Result<()> {
    let mut store = state.accounts();
    let Some(approver) = store.by_id(account_id).cloned() else { return Ok(()) };
    let requester = store.by_name(strip_clan_tag(requester_name)).cloned();
    let pending = requester.as_ref().and_then(|requester| store.friend_request(requester.id, account_id));
    let (Some(requester), Some(pending)) = (requester, pending) else {
        world.send_to(account_id, approve_response(buddy_approve::FAILED, 0, 0, requester_name));
        return Ok(());
    };
    let requester_display = store.name_with_tag(&requester);
    if approver.friends.len() >= FRIEND_LIMIT || requester.friends.len() >= FRIEND_LIMIT {
        world.send_to(account_id, approve_response(buddy_approve::LIMIT, requester.id, 0, &requester_display));
        return Ok(());
    }
    store.add_friendship(account_id, requester.id)?;
    let approver_display = store.name_with_tag(&approver);
    drop(store);
    info!("{} accepted {}'s friend request", approver.name, requester.name);
    world.send_to(account_id, approve_response(buddy_approve::APPROVER, requester.id, pending.notification_id, &requester_display));
    world.send_to(requester.id, approve_response(buddy_approve::REQUESTER, account_id, 0, &approver_display));
    refresh(state, world, &[account_id, requester.id]);
    exchange_presence(world, account_id, requester.id);
    Ok(())
}

fn send_empty(world: &World, account_id: i32, opcode: u16) {
    world.send_to(account_id, PacketWriter::new(opcode).finish());
}

// HandleClanWhisper `0x1806C4160`
fn clan_whisper(world: &mut World, account_id: i32, message: &str) {
    if message.is_empty() || !world.clients.get_mut(&account_id).is_some_and(ChatClient::allow_message) {
        return;
    }
    let Some(sender) = world.clients.get(&account_id) else { return };
    let clan_id = sender.clan_id();
    if clan_id == 0 {
        send_empty(world, account_id, opcodes::CLAN_WHISPER_FAILED);
        return;
    }
    let frame = PacketWriter::new(opcodes::CLAN_WHISPER).i32(account_id).str(&truncate(message)).finish();
    for member in world.clan_members_online(clan_id) {
        if member != account_id && world.clients.get(&member).is_some_and(|client| client.chat_mode != chat_mode::DND) {
            world.send_to(member, frame.clone());
        }
    }
}

// HandleClanAddMember `0x1806BBF70`
// HandleClanCreateFailClan `0x1806BB390`
// HandleClanCreateFailInvite `0x1806BB0B0`
// HandleClanCreateFailFind `0x1806BADD0`
// HandleClanCreateFailParam `0x1806BA9F0`
// HandleClanCreateFailName `0x1806BA800`
// HandleClanCreateFailTag `0x1806BA610`
fn clan_create(state: &AppState, world: &mut World, founder: i32, name: &str, tag: &str, member_names: &[String]) {
    let Some(founder_client) = world.clients.get(&founder) else { return };
    let founder_name = founder_client.name.clone();
    if name.is_empty() || tag.is_empty() || tag.chars().count() > 4 || name.chars().count() > 35 {
        send_empty(world, founder, opcodes::CLAN_CREATE_FAIL_PARAM);
        return;
    }
    if founder_client.clan.is_some() {
        world.send_to(founder, PacketWriter::new(opcodes::CLAN_CREATE_FAIL_CLAN).str(&founder_name).finish());
        return;
    }
    let busy = |id: i32| world.clan_invites.contains_key(&id) || world.clan_creations.values().any(|creation| creation.founder == id || creation.members.contains(&id));
    if busy(founder) {
        world.send_to(founder, PacketWriter::new(opcodes::CLAN_CREATE_FAIL_INVITE).str(&founder_name).finish());
        return;
    }
    let mut members = Vec::new();
    for member_name in member_names {
        let candidate = world
            .client_by_name(member_name)
            .filter(|client| client.account_id != founder && client.clan.is_none() && client.chat_mode != chat_mode::DND && !client.invisible())
            .map(|client| client.account_id);
        match candidate {
            Some(id) if !members.contains(&id) && !busy(id) => members.push(id),
            _ => {
                world.send_to(founder, PacketWriter::new(opcodes::CLAN_CREATE_FAIL_FIND).str(member_name).finish());
                return;
            }
        }
    }
    {
        let store = state.accounts();
        if store.clan_name_taken(name) {
            send_empty(world, founder, opcodes::CLAN_CREATE_FAIL_NAME);
            return;
        }
        if store.clan_tag_taken(tag) {
            send_empty(world, founder, opcodes::CLAN_CREATE_FAIL_TAG);
            return;
        }
    }
    let invite = PacketWriter::new(opcodes::CLAN_ADD_MEMBER).str(&founder_name).str(name).finish();
    for member in &members {
        world.send_to(*member, invite.clone());
    }
    info!("{founder_name} started creating clan [{tag}] {name}");
    world.clan_creations.insert(
        founder,
        ClanCreation { founder, name: name.to_string(), tag: tag.to_string(), members, accepted: Vec::new() },
    );
}

// HandleClanAddMember `0x1806BBF70`
// HandleClanAddFailUnknown `0x1806BB670`
// ChatCommandDispatch `0x1806D1020`
fn clan_invite(world: &mut World, account_id: i32, target_name: &str) {
    let Some(target) = world.client_by_name(target_name).filter(|target| !target.invisible()) else {
        send_empty(world, account_id, opcodes::CLAN_ADD_FAIL_ONLINE);
        return;
    };
    let target_id = target.account_id;
    if target.clan.is_some() {
        send_empty(world, account_id, opcodes::CLAN_ADD_FAIL_CLAN);
        return;
    }
    if target.chat_mode == chat_mode::DND {
        auto_response(world, account_id, target, "Do Not Disturb");
        return;
    }
    let Some(inviter) = world.clients.get(&account_id) else { return };
    let Some(clan) = inviter.clan.clone() else {
        send_empty(world, account_id, opcodes::CLAN_ADD_FAIL_UNKNOWN);
        return;
    };
    if clan.tier < ClanTier::Officer.code() {
        send_empty(world, account_id, opcodes::CLAN_ADD_FAIL_PERMS);
        return;
    }
    if world.clan_invites.contains_key(&target_id) {
        send_empty(world, account_id, opcodes::CLAN_ADD_FAIL_INVITED);
        return;
    }
    let inviter_name = inviter.name.clone();
    world.clan_invites.insert(target_id, ClanInvite { origin: account_id, clan_id: clan.id });
    world.send_to(target_id, PacketWriter::new(opcodes::CLAN_ADD_MEMBER).str(&inviter_name).str(&clan.name).finish());
}

// HandleNewClanMember `0x1806AD070`
// HandleClanCreateAccept `0x1806ADEB0`
// HandleClanCreateComplete `0x1806ADCC0`
fn clan_accept(state: &AppState, world: &mut World, account_id: i32) -> anyhow::Result<()> {
    if let Some(invite) = world.clan_invites.remove(&account_id) {
        let channel = {
            let mut store = state.accounts();
            let Some(clan) = store.clan(invite.clan_id).cloned() else { return Ok(()) };
            store.join_clan(account_id, clan.id, ClanTier::Member)?;
            clan.channel_name()
        };
        refresh(state, world, &[account_id]);
        let name = world.clients.get(&account_id).map(|client| client.name.clone()).unwrap_or_default();
        info!("{name} joined clan {channel}");
        let frame = PacketWriter::new(opcodes::NEW_CLAN_MEMBER).i32(account_id).str(&name).finish();
        for member in world.clan_members_online(invite.clan_id) {
            world.send_to(member, frame.clone());
        }
        world.join_channel(account_id, &channel);
        world.broadcast_presence(account_id);
        return Ok(());
    }

    let Some(founder) = world
        .clan_creations
        .values()
        .find(|creation| creation.members.contains(&account_id))
        .map(|creation| creation.founder)
    else {
        return Ok(());
    };
    let creation = world.clan_creations.get_mut(&founder).expect("creation exists");
    if !creation.accepted.contains(&account_id) {
        creation.accepted.push(account_id);
    }
    if creation.accepted.len() < creation.members.len() {
        let name = world.clients.get(&account_id).map(|client| client.name.clone()).unwrap_or_default();
        world.send_to(founder, PacketWriter::new(opcodes::CLAN_CREATE_ACCEPT).str(&name).finish());
        return Ok(());
    }

    let creation = world.clan_creations.remove(&founder).expect("creation exists");
    let clan = {
        let mut store = state.accounts();
        if store.clan_name_taken(&creation.name) {
            drop(store);
            send_empty(world, founder, opcodes::CLAN_CREATE_FAIL_NAME);
            return Ok(());
        }
        if store.clan_tag_taken(&creation.tag) {
            drop(store);
            send_empty(world, founder, opcodes::CLAN_CREATE_FAIL_TAG);
            return Ok(());
        }
        store.create_clan(&creation.name, &creation.tag, founder, &creation.members)?
    };
    info!("clan [{}] {} created (id {})", clan.tag, clan.name, clan.id);
    let everyone: Vec<i32> = std::iter::once(founder).chain(creation.members.iter().copied()).collect();
    refresh(state, world, &everyone);

    let new_member = |id: i32| PacketWriter::new(opcodes::NEW_CLAN_MEMBER).i32(id).i32(clan.id).str(&clan.name).str(&clan.tag).finish();
    let mut complete = PacketWriter::new(opcodes::CLAN_CREATE_COMPLETE).finish();
    complete.extend_from_slice(&new_member(founder)[2..]);
    let length = (complete.len() - 2) as u16;
    complete[..2].copy_from_slice(&length.to_le_bytes());
    world.send_to(founder, complete);
    for member in &creation.members {
        world.send_to(*member, new_member(*member));
    }
    let channel = clan.channel_name();
    for id in &everyone {
        world.join_channel(*id, &channel);
        world.broadcast_presence(*id);
    }
    Ok(())
}

// HandleClanAddRejected `0x1806BBDB0`
// HandleClanCreateReject `0x1806AD9E0`
fn clan_reject(world: &mut World, account_id: i32) {
    let name = world.clients.get(&account_id).map(|client| client.name.clone()).unwrap_or_default();
    if let Some(invite) = world.clan_invites.remove(&account_id) {
        world.send_to(invite.origin, PacketWriter::new(opcodes::CLAN_ADD_REJECTED).str(&name).finish());
        return;
    }
    let founder = world.clan_creations.values().find(|creation| creation.members.contains(&account_id)).map(|creation| creation.founder);
    if let Some(founder) = founder {
        world.clan_creations.remove(&founder);
        world.send_to(founder, PacketWriter::new(opcodes::CLAN_CREATE_REJECT).str(&name).finish());
    }
}

// HandleClanRankChange `0x1806ABB80`
fn rank_change(target: i32, tier: ClanTier, by: i32) -> Vec<u8> {
    PacketWriter::new(opcodes::CLAN_RANK_CHANGE).i32(target).u8(tier.code()).i32(by).finish()
}

fn clan_rank_notify(state: &AppState, world: &mut World, account_id: i32, target: i32) {
    let Some(clan_id) = world.clients.get(&account_id).map(ChatClient::clan_id).filter(|id| *id != 0) else { return };
    let tier = {
        let store = state.accounts();
        match store.by_id(target).and_then(|account| account.clan.clone()) {
            Some(membership) if membership.clan_id == clan_id => membership.tier,
            _ => return,
        }
    };
    refresh(state, world, &[target]);
    let frame = rank_change(target, tier, account_id);
    for member in world.clan_members_online(clan_id) {
        world.send_to(member, frame.clone());
    }
    world.broadcast_presence(target);
}

// HandleNameChange `0x1806B9130`
fn clan_remove_notify(state: &AppState, world: &mut World, account_id: i32, target: i32) {
    let Some(clan) = world.clients.get(&account_id).and_then(|client| client.clan.clone()) else { return };
    let members = world.clan_members_online(clan.id);
    if !members.contains(&target) && target != account_id {
        return;
    }
    let (new_leader, still_member) = {
        let store = state.accounts();
        let still_member = store.by_id(target).and_then(|account| account.clan.as_ref()).is_some_and(|membership| membership.clan_id == clan.id);
        (store.clan_leader(clan.id).map(|leader| leader.id), still_member)
    };
    if still_member {
        return;
    }
    let frame = rank_change(target, ClanTier::None, account_id);
    for member in &members {
        world.send_to(*member, frame.clone());
    }
    world.leave_channel(target, &format!("Clan {}", clan.name));
    refresh(state, world, &[target]);
    if let Some(client) = world.clients.get(&target) {
        let rename = PacketWriter::new(opcodes::NAME_CHANGE).i32(target).str(&client.name).finish();
        for friend in &client.friends {
            world.send_to(*friend, rename.clone());
        }
    }
    world.broadcast_presence(target);
    if clan.tier == ClanTier::Leader.code() || target == account_id {
        if let Some(leader) = new_leader.filter(|leader| world.clients.get(leader).is_some_and(|client| client.clan.as_ref().is_some_and(|clan| clan.tier != 3))) {
            refresh(state, world, &[leader]);
            let frame = rank_change(leader, ClanTier::Leader, target);
            for member in world.clan_members_online(clan.id) {
                world.send_to(member, frame.clone());
            }
        }
    }
}
