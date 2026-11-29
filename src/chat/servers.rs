use std::time::Instant;

use tracing::{debug, info, warn};

use super::opcodes::{self, server_status};
use super::packet::{PacketReader, PacketWriter};
use super::world::GameInfo;
use super::{Connection, matchmaking, social, wordle};
use crate::crypto::name_id;
use crate::state::AppState;
use crate::store::AccountType;

pub fn handle_match_server(state: &AppState, connection: &mut Connection, opcode: u16, body: &[u8]) -> anyhow::Result<()> {
    let mut reader = PacketReader::new(body);
    if opcode == opcodes::GS_CONNECT {
        return match_server_login(state, connection, &mut reader);
    }
    let Some(server_id) = connection.identity else {
        debug!("ignoring match server opcode 0x{opcode:04X} before handshake");
        return Ok(());
    };

    match opcode {
        opcodes::GS_STATUS => {
            let _server_id = reader.i32()?;
            let _address = reader.str()?;
            let _port = reader.u16()?;
            let _location = reader.str()?;
            let _name = reader.str()?;
            let _slave_id = reader.i32()?;
            let match_id = reader.i32()?;
            let status = reader.u8()?;
            let game = read_game_info(&mut reader);
            let mut world = state.world();
            if let Some(server) = world.servers.get_mut(&server_id) {
                if server.status != status {
                    debug!("match server {server_id}: status {} -> {status}", server.status);
                }
                server.status = status;
                server.last_hosted_match_id = match_id;
                server.last_status = Some(Instant::now());
                if let Some(game) = game {
                    server.game = game;
                }
            }
            if status == server_status::KILLED {
                drop(world);
                unregister_match_server(state, server_id);
                connection.peer.close();
            }
        }
        opcodes::GS_ANNOUNCE_MATCH => {
            let matchup_id = reader.i32()?;
            let _challenge = reader.i32()?;
            let _group_count = reader.i32()?;
            let match_id = reader.i32()?;
            let mut world = state.world();
            if let Some(server) = world.servers.get_mut(&server_id) {
                server.last_hosted_match_id = match_id;
            }
            matchmaking::match_announced(&mut world, matchup_id, match_id);
        }
        opcodes::GS_ABANDON_MATCH => {
            let failed = reader.bool().unwrap_or(false);
            info!("match server {server_id}: match over (failed: {failed})");
            free_server(state, server_id);
        }
        opcodes::GS_MATCH_ABORTED => {
            let matchup_id = reader.i32()?;
            let reason = reader.u8().unwrap_or(0);
            info!("match server {server_id}: matchup {matchup_id} aborted (reason {reason})");
            free_server(state, server_id);
        }
        opcodes::GS_MATCH_STARTED => {
            let matchup_id = reader.i32()?;
            info!("match server {server_id}: matchup {matchup_id} started");
        }
        opcodes::GS_MATCH_ENDED => {
            let match_id = reader.i32()?;
            let reason = reader.u8().unwrap_or(0);
            let winner = reader.u8().unwrap_or(0);
            let count = reader.u8().unwrap_or(0);
            let players: Vec<i32> = (0..count).map_while(|_| reader.i32().ok()).collect();
            info!("match server {server_id}: match {match_id} ended (reason {reason}, winning team {winner}, players {players:?})");
            matchmaking::match_finished(&mut state.world(), server_id);
        }
        opcodes::GS_MATCH_ONGOING => {
            let _server_id = reader.i32()?;
            let match_id = reader.i32()?;
            let phase = reader.i32()?;
            let time_ms = reader.i32()?;
            if let Some(server) = state.world().servers.get_mut(&server_id) {
                server.game.phase = phase;
                server.game.time_ms = time_ms;
            }
            debug!("match server {server_id}: match {match_id} phase {phase} at {time_ms} ms");
        }
        opcodes::GS_MATCH_ID_RESULT => {
            let result = reader.u8()?;
            let time_ms = reader.i32().unwrap_or(0);
            if result == 0 {
                debug!("match server {server_id}: match ID request answered in {time_ms} ms");
            } else {
                warn!("match server {server_id}: match ID request failed (result {result}, {time_ms} ms)");
            }
        }
        opcodes::GS_CLIENT_AUTH_RESULT => {
            let result = reader.u8()?;
            if result != 0 {
                warn!("match server {server_id}: a client failed authentication (result {result})");
            }
        }
        opcodes::GS_STAT_SUBMISSION_RESULT => {
            let result = reader.u8()?;
            let match_id = reader.i32().unwrap_or(0);
            if result == 0 {
                info!("match server {server_id}: stats for match {match_id} submitted");
            } else {
                warn!("match server {server_id}: stats for match {match_id} failed (result {result})");
            }
        }
        opcodes::GS_NOT_IDLE => {
            let _match_type = reader.u8()?;
            let matchup_id = reader.i32()?;
            let _challenge = reader.i32()?;
            let group_count = reader.i32()?.clamp(0, 64);
            let groups: Vec<i32> = (0..group_count).map_while(|_| reader.i32().ok()).collect();
            warn!("match server {server_id} was not idle for matchup {matchup_id} (groups {groups:?})");
            matchmaking::match_start_failed(&mut state.world(), server_id);
        }
        opcodes::GS_REPORT_MISSING_PLAYERS => {
            let reason = reader.u8()?;
            let missing_count = reader.u8()?;
            let missing: Vec<i32> = (0..missing_count).map_while(|_| reader.i32().ok()).collect();
            let present_count = reader.u8().unwrap_or(0);
            let present: Vec<i32> = (0..present_count).map_while(|_| reader.i32().ok()).collect();
            info!("match server {server_id}: players {missing:?} never connected (reason {reason}), {present:?} did");
            let mut world = state.world();
            for account_id in matchmaking::report_missing(&mut world, &missing, &present) {
                wordle::join(state, &mut world, account_id);
            }
        }
        opcodes::GS_SAVE_DISCONNECT_REASON => debug!("match server {server_id}: disconnect reason counts ({} bytes)", body.len()),
        opcodes::PLAYER_SPECTATE_REQUEST => social::spectate_response(&state.world(), &mut reader)?,
        opcodes::GS_DISCONNECT => {
            info!("match server {server_id} closed its chat session");
            free_server(state, server_id);
            match_server_disconnected(state, connection);
            connection.peer.close();
        }
        _ => debug!("match server {server_id}: ignored opcode 0x{opcode:04X} ({} bytes)", body.len()),
    }
    Ok(())
}

fn read_game_info(reader: &mut PacketReader) -> Option<GameInfo> {
    let mut game = GameInfo::default();
    game.arranged_match_type = reader.u8().ok()?;
    game.flags = reader.u16().ok()?;
    game.map_name = reader.str().ok()?;
    game.game_name = reader.str().ok()?;
    game.mode_name = reader.str().ok()?;
    game.team_size = reader.u8().ok()?;
    let _min_rating = reader.u16().ok()?;
    let _max_rating = reader.u16().ok()?;
    game.time_ms = reader.i32().ok()?;
    game.phase = reader.i32().ok()?;
    for _ in 0..12 {
        game.team_and_players.push(reader.str().ok()?);
    }
    Some(game)
}

fn match_server_login(state: &AppState, connection: &mut Connection, reader: &mut PacketReader) -> anyhow::Result<()> {
    let server_id = reader.i32()?;
    let cookie = reader.str()?;
    let protocol_version = reader.i32()?;

    let reject = |reason: &str| {
        warn!("match server {server_id} from {} refused: {reason}", connection.address);
        connection.send(PacketWriter::new(opcodes::GS_REJECT).str(reason).finish());
        connection.peer.close();
    };
    if protocol_version != opcodes::PROTOCOL_VERSION {
        reject("Unsupported Chat Protocol Version");
        return Ok(());
    }

    let registered_host = state
        .world()
        .servers
        .get(&server_id)
        .filter(|server| server.cookie == cookie)
        .map(|server| server.host_account_id);
    let Some(host_account_id) = registered_host else {
        reject("Unknown Server Session");
        return Ok(());
    };
    let host_ok = state.account_by_id(host_account_id).is_some_and(|account| account.account_type == AccountType::ServerHost);
    if !host_ok {
        reject("Host Account Is Not A Server Host");
        return Ok(());
    }

    let mut world = state.world();
    let Some(server) = world.servers.get_mut(&server_id) else { return Ok(()) };
    if let Some(previous) = server.chat.replace(connection.peer.clone()) {
        previous.close();
    }
    connection.identity = Some(server_id);
    info!("match server {server_id} ({}) connected to chat from {}", server.name, connection.address);

    connection.send(PacketWriter::new(opcodes::GS_ACCEPT).finish());
    connection.send(
        PacketWriter::new(opcodes::GS_OPTIONS)
            .bool(true)
            .i32(3)
            .i32(15_000)
            .i32(500)
            .i32(3)
            .i32(30_000)
            .i32(10_000)
            .bool(true)
            .bool(false)
            .bool(false)
            .bool(false)
            .i32(10)
            .i32(1000)
            .i32(65_536)
            .bool(true)
            .i32(60_000)
            .bool(true)
            .u8(0)
            .u8(0)
            .bool(false)
            .bool(true)
            .finish(),
    );
    Ok(())
}

fn free_server(state: &AppState, server_id: i32) {
    let mut world = state.world();
    matchmaking::match_finished(&mut world, server_id);
    if let Some(server) = world.servers.get_mut(&server_id) {
        server.assigned_matchup = None;
    }
}

fn unregister_match_server(state: &AppState, server_id: i32) {
    let mut world = state.world();
    matchmaking::match_finished(&mut world, server_id);
    world.servers.remove(&server_id);
}

pub fn match_server_disconnected(state: &AppState, connection: &Connection) {
    let Some(server_id) = connection.identity else { return };
    let mut world = state.world();
    if let Some(server) = world.servers.get_mut(&server_id) {
        if server.chat.as_ref().is_some_and(|peer| peer.connection_id == connection.peer.connection_id) {
            server.chat = None;
            server.status = server_status::UNKNOWN;
            info!("match server {server_id} lost its chat connection");
        }
    }
}

pub fn handle_manager(state: &AppState, connection: &mut Connection, opcode: u16, body: &[u8]) -> anyhow::Result<()> {
    let mut reader = PacketReader::new(body);
    match opcode {
        opcodes::SM_CONNECT => {
            let manager_id = reader.i32()?;
            let cookie = reader.str()?;
            let protocol_version = reader.i32()?;
            let mut world = state.world();
            let accepted = protocol_version == opcodes::PROTOCOL_VERSION
                && world.managers.get(&manager_id).is_some_and(|manager| manager.cookie == cookie);
            if !accepted {
                warn!("server manager {manager_id} from {} refused", connection.address);
                connection.send(PacketWriter::new(opcodes::SM_REJECT).str("Unknown Manager Session").finish());
                connection.peer.close();
                return Ok(());
            }
            if let Some(manager) = world.managers.get_mut(&manager_id) {
                if let Some(previous) = manager.chat.replace(connection.peer.clone()) {
                    previous.close();
                }
            }
            connection.identity = Some(manager_id);
            info!("server manager {manager_id} connected to chat from {}", connection.address);
            connection.send(PacketWriter::new(opcodes::SM_ACCEPT).finish());
            connection.send(
                PacketWriter::new(opcodes::SM_OPTIONS)
                    .u8(1)
                    .u8(1)
                    .u8(0)
                    .u8(1)
                    .u8(1)
                    .i32(1)
                    .finish(),
            );
        }
        opcodes::SM_STATUS => {
            let manager_id = reader.i32()?;
            let _login = reader.str()?;
            let location = reader.str()?;
            let name = reader.str()?;
            let version = reader.str()?;
            let address = reader.str()?;
            let port = reader.u16()?;
            let shutting_down = reader.u8().unwrap_or(0) != 0;
            debug!("server manager {manager_id} {name} {address}:{port} {location} version {version}");
            if shutting_down {
                state.world().managers.remove(&manager_id);
                info!("server manager {manager_id} is shutting down");
                connection.peer.close();
            }
        }
        opcodes::SM_DISCONNECT => {
            if let Some(manager_id) = connection.identity {
                state.world().managers.remove(&manager_id);
                info!("server manager {manager_id} shutting down");
            }
            connection.peer.close();
        }
        opcodes::SM_UPLOAD_UPDATE if connection.identity.is_some() => {
            let match_id = reader.i32()?;
            let account_id = reader.i32()?;
            let status = reader.u8()?;
            let link = if has_upload_link(status) { reader.str().unwrap_or_default() } else { String::new() };
            debug!("server manager: upload of match {match_id} for account {account_id} is now {status}");
            state.world().send_to(account_id, upload_status(match_id, status, &link));
        }
        _ => debug!("server manager: ignored opcode 0x{opcode:04X}"),
    }
    Ok(())
}

fn has_upload_link(status: u8) -> bool {
    status == opcodes::upload_status::ALREADY_UPLOADED || status == opcodes::upload_status::UPLOAD_COMPLETE
}

// HandleUploadStatus `0x1806952C0`
fn upload_status(match_id: i32, status: u8, link: &str) -> Vec<u8> {
    let packet = PacketWriter::new(opcodes::UPLOAD_STATUS).i32(match_id).u8(status);
    if has_upload_link(status) { packet.str(link).finish() } else { packet.finish() }
}

// RequestSMUpload `0x180714E20`
pub fn request_upload(state: &AppState, account_id: i32, match_id: i32, extension: &str) {
    let extension: String = extension.chars().filter(char::is_ascii_alphanumeric).take(16).collect();
    let host = state.match_stats().match_record(match_id).map(|record| record.host.clone());
    let world = state.world();
    let manager = host.as_deref().map(name_id).and_then(|manager_id| world.managers.get(&manager_id)).and_then(|manager| manager.chat.clone());
    let Some(manager) = manager.filter(|_| !extension.is_empty()) else {
        debug!("no connected server manager hosted match {match_id}, so its {extension} cannot be uploaded");
        world.send_to(account_id, upload_status(match_id, opcodes::upload_status::DOES_NOT_EXIST, ""));
        return;
    };
    info!("asking the server manager to upload {extension} of match {match_id} for account {account_id}");
    manager.send(
        PacketWriter::new(opcodes::SM_UPLOAD_REQUEST)
            .i32(account_id)
            .i32(match_id)
            .str(&extension)
            .str("")
            .str("")
            .bool(false)
            .bool(true)
            .str("")
            .finish(),
    );
}

pub fn manager_disconnected(state: &AppState, connection: &Connection) {
    let Some(manager_id) = connection.identity else { return };
    if let Some(manager) = state.world().managers.get_mut(&manager_id) {
        if manager.chat.as_ref().is_some_and(|peer| peer.connection_id == connection.peer.connection_id) {
            manager.chat = None;
        }
    }
}
