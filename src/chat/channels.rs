use std::time::{Duration, Instant};

use super::opcodes;
use super::packet::{PacketReader, PacketWriter};
use super::wordle;
use super::world::{
    CHANNEL_AUTH_REQUIRED, CHANNEL_CLAN, CHANNEL_GENERAL_USE, CHANNEL_HIDDEN, CHANNEL_PERMANENT, CHANNEL_RESERVED,
    CHANNEL_SERVER, CHANNEL_UNJOINABLE, Channel, MAX_CHANNELS_PER_CLIENT, World, admin_level, strip_clan_tag,
    write_member,
};
use crate::crypto::name_id;

const MAX_USERS_PER_CHANNEL: usize = 100;
const TOPIC_MAX_CHARS: usize = 140;
const MESSAGE_MAX_CHARS: usize = 250;

// HandleMessageAll `0x1806BE640`
pub fn system_message(world: &World, account_id: i32, channel_name: &str, text: &str) {
    world.send_to(account_id, PacketWriter::new(opcodes::MESSAGE_ALL).str(channel_name).str(text).finish());
}

pub fn handle(world: &mut World, account_id: i32, opcode: u16, reader: &mut PacketReader) -> anyhow::Result<bool> {
    match opcode {
        opcodes::JOIN_CHANNEL => {
            let name = reader.str()?;
            world.join_channel_with_password(account_id, &name, None);
        }
        opcodes::JOIN_CHANNEL_PASSWORD => {
            let name = reader.str()?;
            let password = reader.str()?;
            world.join_channel_with_password(account_id, &name, Some(&password));
        }
        opcodes::LEAVE_CHANNEL => {
            let name = reader.str()?;
            world.leave_channel(account_id, &name);
        }
        opcodes::CHANNEL_MSG => {
            let message = reader.str()?;
            let channel_id = reader.i32()?;
            channel_message(world, account_id, channel_id, &message);
        }
        opcodes::CHANNEL_TOPIC => {
            let channel_id = reader.i32()?;
            let topic = reader.str()?;
            set_topic(world, account_id, channel_id, &topic);
        }
        opcodes::CHANNEL_KICK => {
            let channel_id = reader.i32()?;
            let target = reader.i32()?;
            kick(world, account_id, channel_id, target);
        }
        opcodes::CHANNEL_BAN => {
            let channel_id = reader.i32()?;
            let target = reader.str()?;
            ban(world, account_id, channel_id, &target);
        }
        opcodes::CHANNEL_UNBAN => {
            let channel_id = reader.i32()?;
            let target = reader.str()?;
            unban(world, account_id, channel_id, &target);
        }
        opcodes::CHANNEL_SILENCE_USER => {
            let channel_id = reader.i32()?;
            let target = reader.str()?;
            let duration_ms = reader.i32()?;
            silence(world, account_id, channel_id, &target, duration_ms);
        }
        opcodes::CHANNEL_PROMOTE => {
            let channel_id = reader.i32()?;
            let target = reader.i32()?;
            change_rank(world, account_id, channel_id, target, true);
        }
        opcodes::CHANNEL_DEMOTE => {
            let channel_id = reader.i32()?;
            let target = reader.i32()?;
            change_rank(world, account_id, channel_id, target, false);
        }
        opcodes::CHANNEL_SET_PASSWORD => {
            let channel_id = reader.i32()?;
            let password = reader.str()?;
            set_password(world, account_id, channel_id, &password);
        }
        opcodes::CHANNEL_SET_AUTH => {
            let channel_id = reader.i32()?;
            set_auth(world, account_id, channel_id, true);
        }
        opcodes::CHANNEL_REMOVE_AUTH => {
            let channel_id = reader.i32()?;
            set_auth(world, account_id, channel_id, false);
        }
        opcodes::CHANNEL_ADD_AUTH_USER => {
            let channel_id = reader.i32()?;
            let target = reader.str()?;
            edit_auth_list(world, account_id, channel_id, &target, true);
        }
        opcodes::CHANNEL_REMOVE_AUTH_USER => {
            let channel_id = reader.i32()?;
            let target = reader.str()?;
            edit_auth_list(world, account_id, channel_id, &target, false);
        }
        opcodes::CHANNEL_LIST_AUTH => {
            let channel_id = reader.i32()?;
            list_auth(world, account_id, channel_id);
        }
        _ => return Ok(false),
    }
    Ok(true)
}

impl World {
    fn channel_key(&self, id: i32) -> Option<String> {
        self.channels.iter().find(|(_, channel)| channel.id == id).map(|(key, _)| key.clone())
    }

    fn joined_channel(&self, account_id: i32, id: i32) -> Option<String> {
        self.channel_key(id).filter(|key| self.channels[key].members.contains(&account_id))
    }

    pub fn member_level(&self, channel: &Channel, account_id: i32) -> u8 {
        let Some(client) = self.clients.get(&account_id) else { return admin_level::NONE };
        if client.staff {
            return admin_level::STAFF;
        }
        if channel.flags & CHANNEL_CLAN != 0 {
            return match client.clan.as_ref() {
                Some(clan) if channel.name.eq_ignore_ascii_case(&format!("Clan {}", clan.name)) => match clan.tier {
                    3 => admin_level::LEADER,
                    2 => admin_level::OFFICER,
                    _ => admin_level::NONE,
                },
                _ => admin_level::NONE,
            };
        }
        channel.admin_level(account_id)
    }

    fn channel_state(&self, channel: &Channel) -> Vec<u8> {
        let levels: Vec<(i32, u8)> = channel
            .members
            .iter()
            .map(|member| (*member, self.member_level(channel, *member)))
            .collect();
        let admins: Vec<&(i32, u8)> = levels.iter().filter(|(_, level)| *level > admin_level::NONE).collect();
        let bot = usize::from(wordle::is_channel(&channel.name));
        let mut packet = PacketWriter::new(opcodes::CHANGED_CHANNEL)
            .str(&channel.name)
            .i32(channel.id)
            .u8(channel.flags)
            .str(&channel.topic)
            .i32((admins.len() + bot) as i32);
        for (id, level) in admins {
            packet = packet.i32(*id).u8(*level);
        }
        if bot > 0 {
            packet = packet.i32(wordle::BOT_ID).u8(wordle::BOT_ADMIN_LEVEL);
        }
        let members: Vec<_> = levels.iter().filter_map(|(id, level)| self.clients.get(id).map(|client| (client, *level))).collect();
        packet = packet.i32((members.len() + bot) as i32);
        for (client, level) in members {
            packet = write_member(packet, client, level);
        }
        if bot > 0 {
            packet = wordle::write_bot(packet);
        }
        packet.finish()
    }

    fn broadcast_channel(&self, key: &str, frame: &[u8], exclude: Option<i32>) {
        if let Some(channel) = self.channels.get(key) {
            for member in channel.members.iter().filter(|member| Some(**member) != exclude) {
                self.send_to(*member, frame.to_vec());
            }
        }
    }

    pub fn join_channel(&mut self, account_id: i32, requested_name: &str) {
        self.join_channel_with_password(account_id, requested_name, None);
    }

    // HandleChangedChannel `0x1806CA950`
    // HandleJoinedChannel `0x1806C9FA0`
    // HandleJoinChannelPassword `0x1806BC520`
    // HandleChannelIsBanned `0x1806BFA90`
    pub fn join_channel_with_password(&mut self, account_id: i32, requested_name: &str, password: Option<&str>) {
        let name = requested_name.trim();
        if name.is_empty() || name.chars().count() > 35 {
            return;
        }
        let key = name.to_lowercase();
        let Some(client) = self.clients.get(&account_id) else { return };
        if client.channels.contains(&key) {
            system_message(self, account_id, name, "You Are Already A Member Of This Channel");
            return;
        }
        if !client.staff && client.channels.len() >= MAX_CHANNELS_PER_CLIENT {
            client.peer.send(PacketWriter::new(opcodes::MAX_CHANNELS).finish());
            return;
        }
        let own_clan_channel = client.clan.as_ref().map(|clan| format!("Clan {}", clan.name).to_lowercase());
        let is_clan_name = key.starts_with("clan ");
        if is_clan_name && own_clan_channel.as_deref() != Some(key.as_str()) && !client.staff {
            system_message(self, account_id, name, "Only Clan Members Can Join This Channel");
            return;
        }

        let general = key == self.general_channel;
        if !self.channels.contains_key(&key) {
            let flags = if general {
                CHANNEL_PERMANENT | CHANNEL_RESERVED | CHANNEL_GENERAL_USE
            } else if is_clan_name {
                CHANNEL_RESERVED | CHANNEL_CLAN
            } else {
                CHANNEL_PERMANENT
            };
            let topic = if general {
                "Welcome To Heroes Of Newerth !".to_string()
            } else if wordle::is_channel(name) {
                wordle::TOPIC.to_string()
            } else {
                format!("Welcome To The {name} Channel !")
            };
            let mut channel = Channel {
                id: name_id(name),
                name: name.to_string(),
                flags,
                topic,
                members: Vec::new(),
                password: String::new(),
                admins: Default::default(),
                banned: Vec::new(),
                silenced: Default::default(),
                auth_enabled: false,
                auth_list: Vec::new(),
            };
            if !general && !is_clan_name && !wordle::is_channel(name) {
                channel.admins.insert(account_id, admin_level::LEADER);
            }
            self.channels.insert(key.clone(), channel);
        }

        let channel = &self.channels[&key];
        let level = self.member_level(channel, account_id);
        let display = channel.name.clone();
        if channel.banned.contains(&account_id) && level < admin_level::STAFF {
            self.send_to(account_id, PacketWriter::new(opcodes::CHANNEL_IS_BANNED).str(&display).finish());
            return;
        }
        if channel.flags & CHANNEL_UNJOINABLE != 0 {
            system_message(self, account_id, &display, "This Channel Cannot Be Joined");
            return;
        }
        if channel.flags & CHANNEL_CLAN == 0 && channel.members.len() >= MAX_USERS_PER_CHANNEL && level == admin_level::NONE {
            system_message(self, account_id, &display, "This Channel Is Full");
            return;
        }
        if channel.flags & CHANNEL_AUTH_REQUIRED != 0 && level == admin_level::NONE && !channel.auth_list.contains(&account_id) {
            system_message(self, account_id, &display, "You Are Not Authorised To Join This Channel");
            return;
        }
        if !channel.password.is_empty() && level == admin_level::NONE {
            match password {
                None | Some("") => {
                    self.send_to(account_id, PacketWriter::new(opcodes::JOIN_CHANNEL_PASSWORD).str(&display).finish());
                    return;
                }
                Some(given) if given != channel.password => {
                    system_message(self, account_id, &display, "Incorrect Channel Password");
                    return;
                }
                _ => {}
            }
        }

        let channel = self.channels.get_mut(&key).expect("channel exists");
        channel.members.push(account_id);
        let channel = &self.channels[&key];
        let state = self.channel_state(channel);
        let joined = match self.clients.get(&account_id) {
            Some(joiner) => write_member(PacketWriter::new(opcodes::JOINED_CHANNEL).i32(channel.id), joiner, level).finish(),
            None => return,
        };
        let silenced = channel.is_silenced(account_id);
        self.send_to(account_id, state);
        self.broadcast_channel(&key, &joined, Some(account_id));
        if silenced {
            self.send_to(account_id, PacketWriter::new(opcodes::CHANNEL_SILENCED).i32(self.channels[&key].id).finish());
        }
        if let Some(client) = self.clients.get_mut(&account_id) {
            client.channels.push(key);
        }
    }

    // HandleLeftChannel `0x1806C95E0`
    pub fn leave_channel(&mut self, account_id: i32, name: &str) {
        let key = name.trim().to_lowercase();
        let Some(channel) = self.channels.get_mut(&key) else { return };
        let Some(position) = channel.members.iter().position(|member| *member == account_id) else { return };
        let left = PacketWriter::new(opcodes::LEFT_CHANNEL).i32(account_id).i32(channel.id).finish();
        let recipients = channel.members.clone();
        channel.members.remove(position);
        if channel.members.is_empty() && channel.flags & CHANNEL_PERMANENT == 0 {
            self.channels.remove(&key);
        }
        for member_id in recipients {
            self.send_to(member_id, left.clone());
        }
        if let Some(client) = self.clients.get_mut(&account_id) {
            client.channels.retain(|channel_key| *channel_key != key);
        }
    }

    pub fn leave_all_channels(&mut self, account_id: i32) {
        let joined: Vec<String> = self.clients.get(&account_id).map(|client| client.channels.clone()).unwrap_or_default();
        for key in joined {
            self.leave_channel(account_id, &key);
        }
    }

    pub fn join_match_channel(&mut self, account_id: i32, match_id: i32) {
        let name = format!("Match {match_id}");
        let key = name.to_lowercase();
        self.channels.entry(key).or_insert_with(|| Channel {
            id: name_id(&name),
            name: name.clone(),
            flags: CHANNEL_SERVER | CHANNEL_HIDDEN,
            topic: String::new(),
            members: Vec::new(),
            password: String::new(),
            admins: Default::default(),
            banned: Vec::new(),
            silenced: Default::default(),
            auth_enabled: false,
            auth_list: Vec::new(),
        });
        self.join_channel(account_id, &name);
    }

    // CChatManager::LeaveMatchChannels `0x1806A49D0`
    pub fn leave_match_channels(&mut self, account_id: i32) {
        let joined: Vec<String> = self
            .clients
            .get(&account_id)
            .map(|client| client.channels.iter().filter(|key| key.starts_with("match ")).cloned().collect())
            .unwrap_or_default();
        for key in joined {
            self.leave_channel(account_id, &key);
        }
    }
}

// CChatManager::SubmitChatMessage `0x1806E9D20`
// HandleChannelMessage `0x1806C9C70`
fn channel_message(world: &mut World, account_id: i32, channel_id: i32, message: &str) {
    if message.trim().is_empty() {
        return;
    }
    let Some(key) = world.joined_channel(account_id, channel_id) else { return };
    let staff = world.clients.get(&account_id).is_some_and(|client| client.staff);
    if !world.clients.get_mut(&account_id).is_some_and(|client| client.allow_message()) {
        return;
    }
    if !staff && world.channels[&key].is_silenced(account_id) {
        world.send_to(account_id, PacketWriter::new(opcodes::CHANNEL_SILENCED).i32(channel_id).finish());
        return;
    }
    let message: String = if staff { message.to_string() } else { message.chars().take(MESSAGE_MAX_CHARS).collect() };
    let frame = PacketWriter::new(opcodes::CHANNEL_MSG).i32(account_id).i32(channel_id).str(&message).finish();
    world.broadcast_channel(&key, &frame, Some(account_id));
}

// HandleChannelTopic `0x1806C1080`
fn set_topic(world: &mut World, account_id: i32, channel_id: i32, topic: &str) {
    let Some(key) = world.joined_channel(account_id, channel_id) else { return };
    if world.member_level(&world.channels[&key], account_id) < admin_level::OFFICER {
        return;
    }
    let topic: String = topic.chars().take(TOPIC_MAX_CHARS).collect();
    let channel = world.channels.get_mut(&key).expect("channel exists");
    if channel.topic == topic {
        return;
    }
    channel.topic = topic.clone();
    let frame = PacketWriter::new(opcodes::CHANNEL_TOPIC).i32(channel_id).str(&topic).finish();
    world.broadcast_channel(&key, &frame, None);
}

fn outranks(world: &World, key: &str, requester: i32, target: i32) -> bool {
    let channel = &world.channels[key];
    world.member_level(channel, requester) > world.member_level(channel, target)
}

// HandleChannelKick `0x1806C0C40`
fn kick(world: &mut World, account_id: i32, channel_id: i32, target: i32) {
    let Some(key) = world.joined_channel(account_id, channel_id) else { return };
    if !world.channels[&key].members.contains(&target) {
        return;
    }
    if !outranks(world, &key, account_id, target) {
        let name = world.channels[&key].name.clone();
        system_message(world, account_id, &name, "You Do Not Have Permission To Kick That Member");
        return;
    }
    let frame = PacketWriter::new(opcodes::CHANNEL_KICK).i32(channel_id).i32(account_id).i32(target).finish();
    world.broadcast_channel(&key, &frame, None);
    world.leave_channel(target, &key);
}

// HandleChannelBan `0x1806C04C0`
fn ban(world: &mut World, account_id: i32, channel_id: i32, target_name: &str) {
    let Some(key) = world.joined_channel(account_id, channel_id) else { return };
    let Some(target) = world.client_id_by_name(target_name) else { return };
    if !outranks(world, &key, account_id, target) {
        return;
    }
    let channel = world.channels.get_mut(&key).expect("channel exists");
    if channel.banned.contains(&target) {
        return;
    }
    channel.banned.push(target);
    let in_channel = channel.members.contains(&target);
    let target_display = world.clients.get(&target).map(|client| client.name.clone()).unwrap_or_default();
    if in_channel {
        world.leave_channel(target, &key);
    }
    let frame = PacketWriter::new(opcodes::CHANNEL_BAN).i32(channel_id).i32(account_id).str(&target_display).finish();
    world.broadcast_channel(&key, &frame, None);
    if world.clients.get(&target).is_some_and(|client| client.chat_mode != opcodes::chat_mode::DND) {
        world.send_to(target, frame);
    }
}

// HandleChannelUnban `0x1806BFD40`
fn unban(world: &mut World, account_id: i32, channel_id: i32, target_name: &str) {
    let Some(key) = world.joined_channel(account_id, channel_id) else { return };
    if world.member_level(&world.channels[&key], account_id) < admin_level::OFFICER {
        return;
    }
    let Some(target) = world.client_id_by_name(target_name) else { return };
    let channel = world.channels.get_mut(&key).expect("channel exists");
    let before = channel.banned.len();
    channel.banned.retain(|id| *id != target);
    if channel.banned.len() == before {
        return;
    }
    let target_display = world.clients.get(&target).map(|client| client.name.clone()).unwrap_or_default();
    let frame = PacketWriter::new(opcodes::CHANNEL_UNBAN).i32(channel_id).i32(account_id).str(&target_display).finish();
    world.broadcast_channel(&key, &frame, None);
    if world.clients.get(&target).is_some_and(|client| client.chat_mode != opcodes::chat_mode::DND) {
        world.send_to(target, frame);
    }
}

// HandleChannelSilencePlaced `0x1806BE8A0`
fn silence(world: &mut World, account_id: i32, channel_id: i32, target_name: &str, duration_ms: i32) {
    let Some(key) = world.joined_channel(account_id, channel_id) else { return };
    let Some(target) = world.client_id_by_name(target_name) else { return };
    let channel_name = world.channels[&key].name.clone();
    if !outranks(world, &key, account_id, target) {
        system_message(world, account_id, &channel_name, "You Do Not Have Permission To Silence That Member");
        return;
    }
    let duration = Duration::from_millis(duration_ms.max(0) as u64);
    let channel = world.channels.get_mut(&key).expect("channel exists");
    channel.silenced.insert(target, Instant::now() + duration);
    if !channel.members.contains(&target) {
        system_message(world, account_id, &channel_name, "That Player Will Be Silenced Upon Joining This Channel");
        return;
    }
    let requester = world.clients.get(&account_id).map(|client| client.display_name.clone()).unwrap_or_default();
    let target_display = world.clients.get(&target).map(|client| client.display_name.clone()).unwrap_or_default();
    let frame = PacketWriter::new(opcodes::CHANNEL_SILENCE_PLACED)
        .str(&channel_name)
        .str(&requester)
        .str(&target_display)
        .i32(duration_ms)
        .finish();
    world.broadcast_channel(&key, &frame, None);
}

// HandleChannelSilenceLifted `0x1806BF770`
pub fn expire_silences(world: &mut World) {
    let now = Instant::now();
    let mut lifted = Vec::new();
    for channel in world.channels.values_mut() {
        let expired: Vec<i32> = channel.silenced.iter().filter(|(_, until)| **until <= now).map(|(id, _)| *id).collect();
        for account_id in expired {
            channel.silenced.remove(&account_id);
            if channel.members.contains(&account_id) {
                lifted.push((account_id, channel.name.clone()));
            }
        }
    }
    for (account_id, channel_name) in lifted {
        if world.clients.get(&account_id).is_some_and(|client| client.chat_mode != opcodes::chat_mode::DND) {
            world.send_to(account_id, PacketWriter::new(opcodes::CHANNEL_SILENCE_LIFTED).str(&channel_name).finish());
        }
    }
}

// HandleChannelPromote `0x1806BF310`
// HandleChannelDemote `0x1806BEED0`
fn change_rank(world: &mut World, account_id: i32, channel_id: i32, target: i32, promote: bool) {
    let Some(key) = world.joined_channel(account_id, channel_id) else { return };
    if !world.channels[&key].members.contains(&target) || !outranks(world, &key, account_id, target) {
        return;
    }
    let requester_level = world.member_level(&world.channels[&key], account_id);
    let channel = world.channels.get_mut(&key).expect("channel exists");
    let current = channel.admin_level(target);
    let next = if promote { (current + 1).min(requester_level.saturating_sub(1)).min(admin_level::LEADER) } else { current.saturating_sub(1) };
    if next == current && channel.flags & CHANNEL_CLAN == 0 {
        return;
    }
    if next == admin_level::NONE {
        channel.admins.remove(&target);
    } else {
        channel.admins.insert(target, next);
    }
    let opcode = if promote { opcodes::CHANNEL_PROMOTE } else { opcodes::CHANNEL_DEMOTE };
    let frame = PacketWriter::new(opcode).i32(channel_id).i32(target).i32(account_id).finish();
    world.broadcast_channel(&key, &frame, None);
}

// HandleChannelSetPassword `0x1806BC6E0`
fn set_password(world: &mut World, account_id: i32, channel_id: i32, password: &str) {
    let Some(key) = world.joined_channel(account_id, channel_id) else { return };
    let channel_name = world.channels[&key].name.clone();
    if world.member_level(&world.channels[&key], account_id) < admin_level::LEADER {
        system_message(world, account_id, &channel_name, "You Do Not Have Permission To Set This Channel's Password");
        return;
    }
    world.channels.get_mut(&key).expect("channel exists").password = password.to_string();
    let setter = world.clients.get(&account_id).map(|client| client.display_name.clone()).unwrap_or_default();
    let frame = PacketWriter::new(opcodes::CHANNEL_SET_PASSWORD).i32(channel_id).str(&setter).finish();
    world.broadcast_channel(&key, &frame, None);
}

// ChatCommandDispatch `0x1806D1020`
fn set_auth(world: &mut World, account_id: i32, channel_id: i32, enabled: bool) {
    let Some(key) = world.joined_channel(account_id, channel_id) else { return };
    if world.member_level(&world.channels[&key], account_id) < admin_level::LEADER {
        return;
    }
    let channel = world.channels.get_mut(&key).expect("channel exists");
    channel.auth_enabled = enabled;
    if enabled {
        channel.flags |= CHANNEL_AUTH_REQUIRED;
    } else {
        channel.flags &= !CHANNEL_AUTH_REQUIRED;
    }
    let opcode = if enabled { opcodes::CHANNEL_SET_AUTH } else { opcodes::CHANNEL_REMOVE_AUTH };
    world.broadcast_channel(&key, &PacketWriter::new(opcode).i32(channel_id).finish(), None);
}

// HandleChannelAddAuthUser `0x1806BD170`
// HandleChannelRemoveAuthUser `0x1806BCDB0`
// HandleChannelAddAuthFail `0x1806BCF90`
// HandleChannelRemoveAuthFail `0x1806BCBD0`
fn edit_auth_list(world: &mut World, account_id: i32, channel_id: i32, target_name: &str, add: bool) {
    let Some(key) = world.joined_channel(account_id, channel_id) else { return };
    if world.member_level(&world.channels[&key], account_id) < admin_level::LEADER {
        return;
    }
    let target = world.client_id_by_name(strip_clan_tag(target_name));
    let channel = world.channels.get_mut(&key).expect("channel exists");
    let changed = match target {
        Some(target) if add && !channel.auth_list.contains(&target) => {
            channel.auth_list.push(target);
            true
        }
        Some(target) if !add && channel.auth_list.contains(&target) => {
            channel.auth_list.retain(|id| *id != target);
            true
        }
        _ => false,
    };
    let opcode = match (add, changed) {
        (true, true) => opcodes::CHANNEL_ADD_AUTH_USER,
        (true, false) => opcodes::CHANNEL_ADD_AUTH_FAIL,
        (false, true) => opcodes::CHANNEL_REMOVE_AUTH_USER,
        (false, false) => opcodes::CHANNEL_REMOVE_AUTH_FAIL,
    };
    world.send_to(account_id, PacketWriter::new(opcode).i32(channel_id).str(target_name).finish());
}

// HandleChannelListAuth `0x1806BC8C0`
fn list_auth(world: &World, account_id: i32, channel_id: i32) {
    let Some(key) = world.joined_channel(account_id, channel_id) else { return };
    let channel = &world.channels[&key];
    if world.member_level(channel, account_id) < admin_level::LEADER {
        return;
    }
    let names: Vec<String> = channel
        .auth_list
        .iter()
        .filter_map(|id| world.clients.get(id).map(|client| client.name.clone()))
        .collect();
    let mut packet = PacketWriter::new(opcodes::CHANNEL_LIST_AUTH).i32(channel_id).i32(names.len() as i32);
    for name in &names {
        packet = packet.str(name);
    }
    world.send_to(account_id, packet.finish());
}
