use std::collections::HashMap;
use std::time::Instant;

use tokio::sync::mpsc::UnboundedSender;

use super::opcodes::{self, status};
use super::packet::{MAX_FRAME, PacketWriter};

pub enum Outgoing {
    Frame(Vec<u8>),
    Close,
}

#[derive(Clone)]
pub struct Peer {
    pub connection_id: u64,
    tx: UnboundedSender<Outgoing>,
}

impl Peer {
    pub fn new(connection_id: u64, tx: UnboundedSender<Outgoing>) -> Self {
        Self { connection_id, tx }
    }

    pub fn send(&self, frame: Vec<u8>) {
        if frame.len() > MAX_FRAME {
            tracing::warn!("dropping {}-byte frame: larger than the client accepts", frame.len());
            return;
        }
        let _ = self.tx.send(Outgoing::Frame(frame));
    }

    pub fn close(&self) {
        let _ = self.tx.send(Outgoing::Close);
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClientClan {
    pub id: i32,
    pub name: String,
    pub tag: String,
    pub tier: u8,
}

pub struct ChatClient {
    pub peer: Peer,
    pub account_id: i32,
    pub name: String,
    pub display_name: String,
    pub status: u8,
    pub chat_mode: u8,
    pub chat_mode_reason: String,
    pub channels: Vec<String>,
    pub group_id: Option<i32>,
    pub reached_via: String,
    pub friends: Vec<i32>,
    pub ignored: Vec<i32>,
    pub staff: bool,
    pub clan: Option<ClientClan>,
    pub name_colour: String,
    pub icon: String,
    pub chat_symbol: String,
    pub server_address: String,
    pub match_name: String,
    pub match_id: i32,
    pub last_played_match_id: i32,
    pub last_messages: Vec<Instant>,
}

impl ChatClient {
    pub fn flags(&self) -> u8 {
        let mut flags = 0;
        match self.clan.as_ref().map(|clan| clan.tier) {
            Some(2) => flags |= 0x01,
            Some(3) => flags |= 0x02,
            _ => {}
        }
        if self.staff {
            flags |= 0x20;
        }
        flags
    }

    pub fn invisible(&self) -> bool {
        self.chat_mode == opcodes::chat_mode::INVISIBLE
    }

    pub fn visible_status(&self) -> u8 {
        if self.invisible() { status::DISCONNECTED } else { self.status }
    }

    pub fn clan_id(&self) -> i32 {
        self.clan.as_ref().map(|clan| clan.id).unwrap_or_default()
    }

    // ChatCommandDispatch `0x1806D1020`
    pub fn allow_message(&mut self) -> bool {
        let now = Instant::now();
        self.last_messages.retain(|sent| now.duration_since(*sent).as_secs_f32() < 4.0);
        if self.last_messages.len() >= 8 {
            self.peer.send(PacketWriter::new(opcodes::FLOODING).finish());
            return false;
        }
        self.last_messages.push(now);
        true
    }

    // HandleInstantMessage `0x1806C7A40`
    pub fn write_info(&self, packet: PacketWriter) -> PacketWriter {
        packet
            .str(&self.name)
            .i32(self.account_id)
            .u8(self.visible_status())
            .u8(self.flags())
            .str(&self.name_colour)
            .str(&self.icon)
            .i32(0)
    }

    // HandleUpdateStatus `0x1806C4680`
    pub fn update_status(&self, shown_status: u8) -> Vec<u8> {
        let clan_name = self.clan.as_ref().map(|clan| clan.name.as_str()).unwrap_or_default();
        let mut packet = PacketWriter::new(opcodes::UPDATE_STATUS)
            .i32(self.account_id)
            .u8(shown_status)
            .u8(self.flags())
            .i32(self.clan_id())
            .str(clan_name)
            .str(&self.chat_symbol)
            .str(&self.name_colour)
            .str(&self.icon);
        if shown_status == status::JOINING_GAME || shown_status == status::IN_GAME {
            packet = packet.str(&self.server_address);
            if shown_status == status::IN_GAME {
                packet = packet.str(&self.match_name).i32(self.match_id).bool(false);
            }
        }
        packet.i32(0).finish()
    }

    fn write_initial_entry(&self, packet: PacketWriter) -> PacketWriter {
        let shown_status = self.visible_status();
        let mut packet = packet.i32(self.account_id).u8(shown_status).u8(self.flags()).str(&self.name_colour).str(&self.icon);
        if shown_status == status::JOINING_GAME || shown_status == status::IN_GAME {
            packet = packet.str(&self.server_address);
            if shown_status == status::IN_GAME {
                packet = packet.str(&self.match_name).i32(self.match_id);
            }
        }
        packet.i32(0)
    }
}

pub struct ClanInvite {
    pub origin: i32,
    pub clan_id: i32,
}

pub struct ClanCreation {
    pub founder: i32,
    pub name: String,
    pub tag: String,
    pub members: Vec<i32>,
    pub accepted: Vec<i32>,
}

pub struct Channel {
    pub id: i32,
    pub name: String,
    pub flags: u8,
    pub topic: String,
    pub members: Vec<i32>,
    pub password: String,
    pub admins: HashMap<i32, u8>,
    pub banned: Vec<i32>,
    pub silenced: HashMap<i32, Instant>,
    pub auth_enabled: bool,
    pub auth_list: Vec<i32>,
}

impl Channel {
    pub fn admin_level(&self, account_id: i32) -> u8 {
        self.admins.get(&account_id).copied().unwrap_or_default()
    }

    pub fn is_silenced(&self, account_id: i32) -> bool {
        self.silenced.get(&account_id).is_some_and(|until| *until > Instant::now())
    }
}

pub const CHANNEL_PERMANENT: u8 = 0x01;
pub const CHANNEL_SERVER: u8 = 0x02;
pub const CHANNEL_HIDDEN: u8 = 0x04;
pub const CHANNEL_RESERVED: u8 = 0x08;
pub const CHANNEL_GENERAL_USE: u8 = 0x10;
pub const CHANNEL_UNJOINABLE: u8 = 0x20;
pub const CHANNEL_AUTH_REQUIRED: u8 = 0x40;
pub const CHANNEL_CLAN: u8 = 0x80;
pub const MAX_CHANNELS_PER_CLIENT: usize = 8;

pub mod admin_level {
    pub const NONE: u8 = 0;
    pub const OFFICER: u8 = 1;
    pub const LEADER: u8 = 2;
    pub const STAFF: u8 = 4;
}

#[derive(Clone, Default)]
pub struct GameInfo {
    pub arranged_match_type: u8,
    pub flags: u16,
    pub map_name: String,
    pub game_name: String,
    pub mode_name: String,
    pub team_size: u8,
    pub time_ms: i32,
    pub phase: i32,
    pub team_and_players: Vec<String>,
}

pub struct MatchServer {
    pub id: i32,
    pub host_account_id: i32,
    pub cookie: String,
    pub address: String,
    pub port: u16,
    pub name: String,
    pub location: String,
    pub status: u8,
    pub last_status: Option<Instant>,
    pub chat: Option<Peer>,
    pub assigned_matchup: Option<i32>,
    pub last_hosted_match_id: i32,
    pub game: GameInfo,
}

impl MatchServer {
    pub fn available(&self) -> bool {
        self.status == opcodes::server_status::IDLE
            && self.chat.is_some()
            && self.assigned_matchup.is_none()
            && self.last_status.is_some_and(|seen| seen.elapsed().as_secs() < 150)
    }
}

pub struct Manager {
    pub cookie: String,
    pub chat: Option<Peer>,
}

pub struct GroupMember {
    pub account_id: i32,
    pub name: String,
    pub loading_percent: u8,
    pub ready: bool,
    pub in_game: bool,
}

pub struct Group {
    pub id: i32,
    pub members: Vec<GroupMember>,
    pub group_type: u8,
    pub game_type: u8,
    pub map: String,
    pub modes: String,
    pub regions: String,
    pub ranked: bool,
    pub match_fidelity: u8,
    pub bot_difficulty: u8,
    pub randomize_bots: bool,
    pub ally_bots: [String; 5],
    pub enemy_bots: [String; 5],
    pub queued_at: Option<Instant>,
    pub told_no_server: bool,
    pub matchup: Option<i32>,
    pub force_matchup: bool,
}

impl Group {
    pub fn leader(&self) -> i32 {
        self.members.first().map(|member| member.account_id).unwrap_or_default()
    }
}

pub struct PendingMatch {
    pub server_id: i32,
    pub players: Vec<i32>,
    pub groups: Vec<i32>,
    pub match_type: u8,
    pub created: Instant,
    pub announced: bool,
    pub match_found: Vec<u8>,
}

#[derive(Default)]
pub struct World {
    pub clients: HashMap<i32, ChatClient>,
    pub channels: HashMap<String, Channel>,
    pub servers: HashMap<i32, MatchServer>,
    pub managers: HashMap<i32, Manager>,
    pub groups: HashMap<i32, Group>,
    pub pending_matches: HashMap<i32, PendingMatch>,
    pub general_channel: String,
    pub team_size: u8,
    pub clan_invites: HashMap<i32, ClanInvite>,
    pub clan_creations: HashMap<i32, ClanCreation>,
    pub tmm_bans: HashMap<i32, Instant>,
    next_connection_id: u64,
    next_group_id: i32,
    next_matchup_id: i32,
}

impl World {
    pub fn next_connection_id(&mut self) -> u64 {
        self.next_connection_id += 1;
        self.next_connection_id
    }

    pub fn next_group_id(&mut self) -> i32 {
        self.next_group_id += 1;
        self.next_group_id
    }

    pub fn next_matchup_id(&mut self) -> i32 {
        self.next_matchup_id += 1;
        self.next_matchup_id
    }

    pub fn send_to(&self, account_id: i32, frame: Vec<u8>) {
        if let Some(client) = self.clients.get(&account_id) {
            client.peer.send(frame);
        }
    }

    pub fn are_friends(&self, account_id: i32, other: i32) -> bool {
        self.clients.get(&account_id).is_some_and(|client| client.friends.contains(&other))
    }

    pub fn client_by_name(&self, name: &str) -> Option<&ChatClient> {
        let name = strip_clan_tag(name);
        self.clients.values().find(|client| client.name.eq_ignore_ascii_case(name))
    }

    pub fn client_id_by_name(&self, name: &str) -> Option<i32> {
        self.client_by_name(name).map(|client| client.account_id)
    }

    // IsBuddy `0x1806E66C0`
    // IsClanMember `0x1806E6890`
    pub fn presence_peers(&self, account_id: i32) -> Vec<i32> {
        let Some(me) = self.clients.get(&account_id) else { return Vec::new() };
        let clan_id = me.clan_id();
        self.clients
            .values()
            .filter(|other| other.account_id != account_id)
            .filter(|other| {
                me.friends.contains(&other.account_id)
                    || other.friends.contains(&account_id)
                    || (clan_id != 0 && other.clan_id() == clan_id)
            })
            .map(|other| other.account_id)
            .collect()
    }

    pub fn broadcast_presence(&self, account_id: i32) {
        let Some(client) = self.clients.get(&account_id) else { return };
        let frame = client.update_status(client.visible_status());
        for peer in self.presence_peers(account_id) {
            self.send_to(peer, frame.clone());
        }
    }

    pub fn broadcast_offline(&self, account_id: i32) {
        let Some(client) = self.clients.get(&account_id) else { return };
        let frame = client.update_status(status::DISCONNECTED);
        for peer in self.presence_peers(account_id) {
            self.send_to(peer, frame.clone());
        }
    }

    // HandleInitialStatus `0x1806C6EC0`
    pub fn initial_status(&self, account_id: i32) -> Vec<u8> {
        let peers: Vec<&ChatClient> = self
            .presence_peers(account_id)
            .iter()
            .filter_map(|peer| self.clients.get(peer))
            .filter(|peer| !peer.invisible())
            .collect();
        let mut packet = PacketWriter::new(opcodes::INITIAL_STATUS).i32(peers.len() as i32);
        for peer in peers {
            packet = peer.write_initial_entry(packet);
        }
        packet.finish()
    }

    pub fn rename_client(&mut self, account_id: i32, name: &str, display_name: &str) {
        let Some(client) = self.clients.get_mut(&account_id) else { return };
        client.name = name.to_string();
        client.display_name = display_name.to_string();
        self.broadcast_name_change(account_id, &[]);
    }

    // HandleNameChange `0x1806B9130`
    pub fn broadcast_name_change(&self, account_id: i32, former_clan_members: &[i32]) {
        let Some(client) = self.clients.get(&account_id).filter(|client| !client.invisible()) else { return };
        let mut recipients: Vec<i32> = client.friends.clone();
        recipients.extend(self.clan_members_online(client.clan_id()));
        recipients.extend_from_slice(former_clan_members);
        for key in &client.channels {
            if let Some(channel) = self.channels.get(key) {
                recipients.extend(channel.members.iter().copied());
            }
        }
        recipients.sort_unstable();
        recipients.dedup();
        let frame = PacketWriter::new(opcodes::NAME_CHANGE).i32(account_id).str(&client.display_name).finish();
        for recipient in recipients {
            self.send_to(recipient, frame.clone());
        }
    }

    pub fn clan_members_online(&self, clan_id: i32) -> Vec<i32> {
        if clan_id == 0 {
            return Vec::new();
        }
        self.clients.values().filter(|client| client.clan_id() == clan_id).map(|client| client.account_id).collect()
    }
}

// StripClanTag `0x180C68570`
pub fn strip_clan_tag(name: &str) -> &str {
    let name = name.trim();
    match name.strip_prefix('[').and_then(|rest| rest.split_once(']')) {
        Some((_, bare)) => bare,
        None => name,
    }
}

// HandleChangedChannel `0x1806CA950`
pub fn write_member(packet: PacketWriter, member: &ChatClient, admin_level: u8) -> PacketWriter {
    packet
        .str(&member.display_name)
        .i32(member.account_id)
        .u8(if member.status == status::DISCONNECTED { status::CONNECTED } else { member.status })
        .u8(admin_level)
        .str(&member.chat_symbol)
        .str(&member.name_colour)
        .str(&member.icon)
        .i32(0)
}
