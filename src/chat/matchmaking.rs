use std::sync::Arc;
use std::time::{Duration, Instant};

use tracing::{debug, info, warn};

use super::opcodes::{self, group_update};
use super::packet::{PacketReader, PacketWriter};
use super::world::{Group, GroupMember, PendingMatch, World};
use crate::state::AppState;

const GROUP_TYPE_COOP: u8 = 3;
const BOT_TEAM_SIZE: u8 = 5;
const QUEUE_ESTIMATE_SECONDS: i32 = 30;
const FAILED_GROUP_FULL: u8 = 5;
const FAILED_ALREADY_QUEUED: u8 = 7;
const FAILED_BANNED: u8 = 9;
const PENDING_MATCH_TIMEOUT: Duration = Duration::from_secs(25);
const MISSING_PLAYER_BAN: Duration = Duration::from_secs(1);

pub fn handle(state: &AppState, account_id: i32, opcode: u16, reader: &mut PacketReader) -> anyhow::Result<bool> {
    let mut world = state.world();
    match opcode {
        // CChatManager::CreateTMMGroup `0x1806E6C30`
        opcodes::TMM_GROUP_CREATE => create_group(&mut world, account_id, reader)?,
        // CChatManager::JoinTMMGroup `0x1806E7BC0`
        opcodes::TMM_GROUP_JOIN => {
            let _client_version = reader.str()?;
            let inviter = reader.str()?;
            join_group(&mut world, account_id, &inviter);
        }
        // CChatManager::LeaveTMMGroup `0x1806E7E20`
        opcodes::TMM_GROUP_LEAVE => leave_group(&mut world, account_id),
        // CChatManager::InviteToTMMGroup `0x1806E8830`
        opcodes::TMM_GROUP_INVITE => {
            let target = reader.str()?;
            invite(&world, account_id, &target);
        }
        // CChatManager::RejectTMMInvite `0x1806E8B10`
        opcodes::TMM_GROUP_REJECT_INVITE => {
            let inviter = reader.str()?;
            reject_invite(&world, account_id, &inviter);
        }
        // CChatManager::KickFromTMMGroup `0x1806E8C10`
        opcodes::TMM_GROUP_KICK => {
            let slot = reader.u8()?;
            kick(&mut world, account_id, slot);
        }
        // CChatManager::JoinTMMQueue `0x1806E8940`
        opcodes::TMM_GROUP_JOIN_QUEUE => {
            if let Some(group_id) = led_group(&world, account_id) {
                join_queue(&mut world, group_id);
            }
        }
        // CChatManager::LeaveTMMQueue `0x1806E8A30`
        opcodes::TMM_GROUP_LEAVE_QUEUE => match member_group(&world, account_id) {
            Some(group_id) => leave_queue(&mut world, group_id, account_id),
            None => world.send_to(account_id, PacketWriter::new(opcodes::TMM_GROUP_LEAVE_QUEUE).finish()),
        },
        // CChatManager::SendTMMPlayerLoadingUpdate `0x1806E9A10`
        opcodes::TMM_GROUP_PLAYER_LOADING_STATUS => {
            let percent = reader.u8()?.min(100);
            set_loading(&mut world, account_id, percent);
        }
        // CChatManager::SendTMMPlayerReadyStatus `0x1806E9B30`
        opcodes::TMM_GROUP_PLAYER_READY_STATUS => {
            let ready = reader.u8()? != 0;
            let game_type = reader.u8()?;
            for member in set_ready(&mut world, account_id, ready, game_type) {
                super::wordle::join(state, &mut world, member);
            }
        }
        // CChatManager::SendTMMGroupOptionsUpdate `0x1806E8D20`
        opcodes::TMM_GAME_OPTION_UPDATE => update_options(&mut world, account_id, reader)?,
        // CChatManager::SendTMMChangeGroupType `0x18070FB80`
        opcodes::TMM_CHANGE_GROUP_TYPE => {
            let group_type = reader.u8()?;
            if let Some(group_id) = led_group(&world, account_id) {
                if let Some(group) = world.groups.get_mut(&group_id) {
                    group.group_type = group_type;
                }
                broadcast_update(&world, group_id, group_update::PARTIAL_GROUP_UPDATE, account_id);
            }
        }
        // CChatManager::SendTMMSwapGroupType `0x18069ED90`
        opcodes::TMM_SWAP_GROUP_TYPE => {
            if let Some(group_id) = led_group(&world, account_id) {
                if let Some(group) = world.groups.get_mut(&group_id) {
                    group.group_type = if group.group_type == GROUP_TYPE_COOP { 2 } else { GROUP_TYPE_COOP };
                }
                broadcast_update(&world, group_id, group_update::PARTIAL_GROUP_UPDATE, account_id);
            }
        }
        // CChatManager::SendTMMGroupTeamBotUpdate `0x1807112E0`
        // CChatManager::SendTMMGroupEnemyBotUpdate `0x180711400`
        opcodes::TMM_BOT_GROUP_UPDATE => {
            let team = reader.u8()?;
            let slot = reader.u8()?;
            let bot = reader.str()?;
            set_bot(&mut world, account_id, team, slot, &bot);
        }
        // CChatManager::AcceptPendingMatch `0x18069ECB0`
        opcodes::TMM_ACCEPT_PENDING_MATCH => {}
        // SendForceGroupMatchup `0x180692750`
        opcodes::CL_FORCE_GROUP_MATCHUP => {
            let force = reader.str()?;
            let _extra_rating_range = reader.str().unwrap_or_default();
            force_matchup(&mut world, account_id, &force);
        }
        _ => return Ok(false),
    }
    Ok(true)
}

fn force_matchup(world: &mut World, account_id: i32, force: &str) {
    if !world.clients.get(&account_id).is_some_and(|client| client.staff) {
        return;
    }
    let reply = |world: &World, text: &str| {
        world.send_to(account_id, PacketWriter::new(opcodes::WHISPER).str("Matchmaking").str(text).finish());
    };
    let Some(group_id) = member_group(world, account_id) else {
        return reply(world, "You are not in a matchmaking group.");
    };
    let Some(group) = world.groups.get_mut(&group_id).filter(|group| group.queued_at.is_some()) else {
        return reply(world, "You are not in a matchmaking queue.");
    };
    let forced = matches!(force.trim().to_ascii_lowercase().as_str(), "true" | "1" | "on");
    group.force_matchup = forced;
    info!("account {account_id} set force matchup {forced} on matchmaking group {group_id}");
    reply(world, if forced { "Your group will be matched even when the teams are not full." } else { "Your group needs full teams again." });
}

fn member_group(world: &World, account_id: i32) -> Option<i32> {
    world.clients.get(&account_id).and_then(|client| client.group_id)
}

fn led_group(world: &World, account_id: i32) -> Option<i32> {
    member_group(world, account_id)
        .filter(|group_id| world.groups.get(group_id).is_some_and(|group| group.leader() == account_id))
}

fn send_to_group(world: &World, group_id: i32, frame: &[u8]) {
    if let Some(group) = world.groups.get(&group_id) {
        for member in &group.members {
            world.send_to(member.account_id, frame.to_vec());
        }
    }
}

fn new_member(account_id: i32, name: String, ready: bool) -> GroupMember {
    GroupMember { account_id, name, loading_percent: 0, ready, in_game: false }
}

fn create_group(world: &mut World, account_id: i32, reader: &mut PacketReader) -> anyhow::Result<()> {
    let _client_version = reader.str()?;
    let group_type = reader.u8()?;
    let game_type = reader.u8()?;
    let map = reader.str()?;
    let modes = reader.str()?;
    let regions = reader.str()?;
    let ranked = reader.bool()?;
    let match_fidelity = reader.u8()?;
    let bot_difficulty = reader.u8()?;
    let randomize_bots = reader.bool()?;

    if refuse_if_banned(world, account_id) {
        return Ok(());
    }
    leave_group(world, account_id);
    let Some(name) = world.clients.get(&account_id).map(|client| client.name.clone()) else { return Ok(()) };
    let group_id = world.next_group_id();
    world.groups.insert(
        group_id,
        Group {
            id: group_id,
            members: vec![new_member(account_id, name, false)],
            group_type,
            game_type,
            map,
            modes,
            regions,
            ranked,
            match_fidelity,
            bot_difficulty,
            randomize_bots,
            ally_bots: Default::default(),
            enemy_bots: Default::default(),
            queued_at: None,
            told_no_server: false,
            matchup: None,
            force_matchup: false,
        },
    );
    if let Some(client) = world.clients.get_mut(&account_id) {
        client.group_id = Some(group_id);
    }
    info!("account {account_id} created matchmaking group {group_id} (type {group_type}, game type {game_type})");
    broadcast_update(world, group_id, group_update::CREATE_GROUP, account_id);
    Ok(())
}

// TMMInvite `0x1806B1C00`
fn invite(world: &World, account_id: i32, target_name: &str) {
    let Some(group_id) = member_group(world, account_id) else { return };
    let (Some(group), Some(inviter)) = (world.groups.get(&group_id), world.clients.get(&account_id)) else { return };
    let Some(target) = world.client_by_name(target_name.trim()) else {
        debug!("invite from {} to offline player {target_name:?}", inviter.name);
        return;
    };
    target.peer.send(
        PacketWriter::new(opcodes::TMM_GROUP_INVITE)
            .str(&inviter.name)
            .i32(inviter.account_id)
            .u8(opcodes::status::CONNECTED)
            .u8(0)
            .str("white")
            .str("Default Icon")
            .i32(0)
            .str(&group.map)
            .u8(group.game_type)
            .str(&group.modes)
            .str(&group.regions)
            .finish(),
    );
    // TMMInviteBroadcast `0x1806B18B0`
    let broadcast = PacketWriter::new(opcodes::TMM_GROUP_INVITE_BROADCAST).str(&target.name).str(&inviter.name).finish();
    send_to_group(world, group_id, &broadcast);
    info!("{} invited {} to group {group_id}", inviter.name, target.name);
}

fn join_group(world: &mut World, account_id: i32, inviter_name: &str) {
    if refuse_if_banned(world, account_id) {
        return;
    }
    let Some(group_id) = world.client_by_name(inviter_name).and_then(|inviter| inviter.group_id) else { return };
    let Some(group) = world.groups.get(&group_id) else { return };
    let failure = if group.members.len() >= usize::from(world.team_size) {
        Some(FAILED_GROUP_FULL)
    } else if group.queued_at.is_some() || group.matchup.is_some() {
        Some(FAILED_ALREADY_QUEUED)
    } else {
        None
    };
    if let Some(reason) = failure {
        // TMMFailedToJoin `0x1806AF5F0`
        world.send_to(account_id, PacketWriter::new(opcodes::TMM_FAILED_TO_JOIN).u8(reason).i32(0).finish());
        return;
    }
    leave_group(world, account_id);
    let Some(name) = world.clients.get(&account_id).map(|client| client.name.clone()) else { return };
    let Some(group) = world.groups.get_mut(&group_id) else { return };
    group.members.push(new_member(account_id, name.clone(), true));
    if let Some(client) = world.clients.get_mut(&account_id) {
        client.group_id = Some(group_id);
    }
    info!("{name} joined matchmaking group {group_id}");
    broadcast_update(world, group_id, group_update::PLAYER_JOINED_GROUP, account_id);
}

fn reject_invite(world: &World, account_id: i32, inviter_name: &str) {
    let Some(group_id) = world.client_by_name(inviter_name).and_then(|inviter| inviter.group_id) else { return };
    let Some(rejecter) = world.clients.get(&account_id) else { return };
    let frame = PacketWriter::new(opcodes::TMM_GROUP_REJECT_INVITE).str(&rejecter.name).str(inviter_name).finish();
    send_to_group(world, group_id, &frame);
    broadcast_update(world, group_id, group_update::PARTIAL_GROUP_UPDATE, account_id);
}

fn kick(world: &mut World, account_id: i32, slot: u8) {
    let Some(group_id) = led_group(world, account_id) else { return };
    let target = world
        .groups
        .get(&group_id)
        .and_then(|group| group.members.get(usize::from(slot).wrapping_sub(1)))
        .map(|member| member.account_id)
        .filter(|target| *target != account_id);
    if let Some(target) = target {
        remove_member(world, target, true);
    }
}

pub fn leave_group(world: &mut World, account_id: i32) {
    remove_member(world, account_id, false);
}

fn remove_member(world: &mut World, account_id: i32, kicked: bool) {
    let Some(group_id) = member_group(world, account_id) else { return };
    if let Some(matchup_id) = pending_unannounced(world, group_id) {
        disband_pending(world, matchup_id, "A player left the group");
    }
    let Some(group) = world.groups.get(&group_id) else {
        if let Some(client) = world.clients.get_mut(&account_id) {
            client.group_id = None;
        }
        return;
    };
    let successor = group.members.iter().map(|member| member.account_id).find(|member| *member != account_id);
    let leader_field = if group.leader() == account_id { successor.unwrap_or(account_id) } else { group.leader() };
    let update_type = if kicked { group_update::PLAYER_KICKED_FROM_GROUP } else { group_update::PLAYER_LEFT_GROUP };
    let notice = write_update(world, group, update_type, account_id, leader_field, None);
    for member in &group.members {
        world.send_to(member.account_id, notice.clone());
    }

    if let Some(client) = world.clients.get_mut(&account_id) {
        client.group_id = None;
    }
    let Some(group) = world.groups.get_mut(&group_id) else { return };
    group.members.retain(|member| member.account_id != account_id);
    if group.members.is_empty() {
        world.groups.remove(&group_id);
        info!("matchmaking group {group_id} disbanded");
        return;
    }
    let was_queued = group.queued_at.take().is_some();
    for (index, member) in group.members.iter_mut().enumerate() {
        member.ready = index != 0;
    }
    if was_queued {
        send_to_group(world, group_id, &PacketWriter::new(opcodes::TMM_GROUP_LEAVE_QUEUE).finish());
    }
    broadcast_update(world, group_id, group_update::FULL_GROUP_UPDATE, account_id);
}

fn set_ready(world: &mut World, account_id: i32, ready: bool, game_type: u8) -> Vec<i32> {
    let Some(group_id) = led_group(world, account_id) else { return Vec::new() };
    let Some(group) = world.groups.get_mut(&group_id) else { return Vec::new() };
    group.game_type = game_type;
    if !ready {
        if group.queued_at.is_none() {
            if let Some(leader) = group.members.first_mut() {
                leader.ready = false;
            }
            broadcast_update(world, group_id, group_update::PARTIAL_GROUP_UPDATE, account_id);
        }
        return Vec::new();
    }
    let leader_was_ready = group.members.first().is_some_and(|leader| leader.ready);
    group.members.iter_mut().for_each(|member| member.ready = true);
    let members: Vec<i32> = group.members.iter().map(|member| member.account_id).collect();
    if !leader_was_ready {
        broadcast_update(world, group_id, group_update::PARTIAL_GROUP_UPDATE, account_id);
    }
    send_to_group(world, group_id, &PacketWriter::new(opcodes::TMM_START_LOADING).finish());
    members
}

fn set_loading(world: &mut World, account_id: i32, percent: u8) {
    let Some(group_id) = member_group(world, account_id) else { return };
    let Some(group) = world.groups.get_mut(&group_id) else { return };
    if let Some(member) = group.members.iter_mut().find(|member| member.account_id == account_id) {
        member.loading_percent = percent;
    }
    if group.members.iter().all(|member| member.ready && member.loading_percent >= 100) {
        join_queue(world, group_id);
    }
    broadcast_update(world, group_id, group_update::PARTIAL_GROUP_UPDATE, account_id);
}

fn join_queue(world: &mut World, group_id: i32) {
    let Some(group) = world.groups.get_mut(&group_id) else { return };
    if group.queued_at.is_some() || group.matchup.is_some() {
        return;
    }
    if !group.members.iter().all(|member| member.ready && member.loading_percent >= 100) {
        return;
    }
    group.queued_at = Some(Instant::now());
    group.told_no_server = false;
    info!("matchmaking group {group_id} joined the queue");
    send_to_group(world, group_id, &PacketWriter::new(opcodes::TMM_GROUP_JOIN_QUEUE).finish());
    send_queue_estimate(world, group_id);
}

fn send_queue_estimate(world: &World, group_id: i32) {
    let frame = PacketWriter::new(opcodes::TMM_GROUP_QUEUE_UPDATE)
        .u8(group_update::GROUP_QUEUE_UPDATE)
        .i32(QUEUE_ESTIMATE_SECONDS)
        .finish();
    send_to_group(world, group_id, &frame);
}

fn leave_queue(world: &mut World, group_id: i32, account_id: i32) {
    if let Some(matchup_id) = pending_unannounced(world, group_id) {
        disband_pending(world, matchup_id, "A group left the queue");
    }
    let Some(group) = world.groups.get_mut(&group_id) else { return };
    if group.queued_at.is_none() || group.matchup.is_some() {
        return;
    }
    group.queued_at = None;
    group.force_matchup = false;
    for (index, member) in group.members.iter_mut().enumerate() {
        member.ready = index != 0;
        member.loading_percent = 0;
    }
    send_to_group(world, group_id, &PacketWriter::new(opcodes::TMM_GROUP_LEAVE_QUEUE).finish());
    broadcast_update(world, group_id, group_update::FULL_GROUP_UPDATE, account_id);
}

fn update_options(world: &mut World, account_id: i32, reader: &mut PacketReader) -> anyhow::Result<()> {
    let game_type = reader.u8()?;
    let map = reader.str()?;
    let modes = reader.str()?;
    let regions = reader.str()?;
    let ranked = reader.bool()?;
    let match_fidelity = reader.u8()?;
    let bot_difficulty = reader.u8()?;
    let randomize_bots = reader.bool()?;
    let Some(group_id) = led_group(world, account_id) else { return Ok(()) };
    let Some(group) = world.groups.get_mut(&group_id) else { return Ok(()) };
    if game_type == 99 {
        group.match_fidelity = match_fidelity;
    } else if group.queued_at.is_none() {
        group.game_type = game_type;
        group.map = map;
        group.modes = modes;
        group.regions = regions;
        group.ranked = ranked;
        group.match_fidelity = match_fidelity;
        group.bot_difficulty = bot_difficulty;
        group.randomize_bots = randomize_bots;
    }
    broadcast_update(world, group_id, group_update::PARTIAL_GROUP_UPDATE, account_id);
    Ok(())
}

// TMMBotGroupUpdate `0x1806D0340`
fn set_bot(world: &mut World, account_id: i32, team: u8, slot: u8, bot: &str) {
    let Some(group_id) = led_group(world, account_id) else { return };
    let Some(group) = world.groups.get_mut(&group_id) else { return };
    if slot > 4 {
        return;
    }
    match team {
        1 => group.ally_bots[usize::from(slot)] = bot.to_string(),
        2 => group.enemy_bots[usize::from(slot)] = bot.to_string(),
        _ => return,
    }
    let echo = PacketWriter::new(opcodes::TMM_BOT_GROUP_UPDATE).u8(team).u8(slot).str(bot).finish();
    send_to_group(world, group_id, &echo);
}

pub async fn broker(state: Arc<AppState>) {
    let mut ticker = tokio::time::interval(Duration::from_secs(5));
    loop {
        ticker.tick().await;
        let mut world = state.world();
        run_cycle(&mut world);
        super::channels::expire_silences(&mut world);
    }
}

fn queued_groups(world: &World, coop: bool) -> Vec<i32> {
    let mut groups: Vec<(i32, Instant)> = world
        .groups
        .values()
        .filter(|group| group.matchup.is_none() && (group.group_type == GROUP_TYPE_COOP) == coop)
        .filter_map(|group| group.queued_at.map(|at| (group.id, at)))
        .collect();
    groups.sort_by_key(|(_, queued_at)| *queued_at);
    groups.into_iter().map(|(group_id, _)| group_id).collect()
}

fn run_cycle(world: &mut World) {
    expire_pending(world);
    for group_id in queued_groups(world, true) {
        start_bot_match(world, group_id);
    }
    match_pvp(world);
    for group_id in queued_groups(world, false) {
        send_queue_estimate(world, group_id);
    }
}

fn idle_server(world: &World, regions: &[String]) -> Option<i32> {
    world
        .servers
        .values()
        .filter(|server| server.available())
        .min_by_key(|server| !regions.iter().any(|region| region.eq_ignore_ascii_case(&server.location)))
        .map(|server| server.id)
}

fn split(list: &str) -> Vec<String> {
    list.split('|').filter(|item| !item.is_empty()).map(str::to_string).collect()
}

fn tell_no_server(world: &mut World, group_ids: &[i32]) {
    for group_id in group_ids {
        let Some(group) = world.groups.get_mut(group_id) else { continue };
        if group.told_no_server {
            continue;
        }
        group.told_no_server = true;
        let frame =
            PacketWriter::new(opcodes::TMM_GROUP_QUEUE_UPDATE).u8(group_update::GROUP_NO_SERVERS_FOUND).finish();
        send_to_group(world, *group_id, &frame);
    }
}

fn start_bot_match(world: &mut World, group_id: i32) {
    let Some(group) = world.groups.get(&group_id) else { return };
    let regions = split(&group.regions);
    let Some(server_id) = idle_server(world, &regions) else {
        let account_id = group.leader();
        let difficulty = group.bot_difficulty.clamp(1, 3);
        let solo = group.members.len() == 1;
        let connected = world.clients.get(&account_id).is_some_and(|client| client.status == opcodes::status::CONNECTED);
        if solo && connected {
            info!("no match server free: account {account_id} plays the bot match locally");
            leave_queue(world, group_id, account_id);
            leave_group(world, account_id);
            let command = format!("set g_botDifficulty {difficulty}|StartGame practice LocalBotsGame mode:botmatch map:caldavar casual:true");
            // HandleChatOptions `0x180694E90`
            world.send_to(
                account_id,
                PacketWriter::new(opcodes::OPTIONS)
                    .bool(false)
                    .bool(true)
                    .bool(false)
                    .bool(false)
                    .bool(false)
                    .bool(true)
                    .str(&command)
                    .finish(),
            );
        } else {
            tell_no_server(world, &[group_id]);
        }
        return;
    };

    let humans = group.members.len().min(usize::from(BOT_TEAM_SIZE));
    let free = usize::from(BOT_TEAM_SIZE) - humans;
    let allies: Vec<&str> =
        group.ally_bots.iter().skip(1).filter(|bot| !bot.is_empty()).take(free).map(String::as_str).collect();
    let enemies: Vec<&str> = if group.randomize_bots || group.enemy_bots.iter().any(String::is_empty) {
        Vec::new()
    } else {
        group.enemy_bots.iter().map(String::as_str).collect()
    };
    let mut settings = format!(
        "mode:botmatch casual:true map:caldavar teamsize:{BOT_TEAM_SIZE} allheroes:true noleaver:false spectators:{humans}"
    );
    if (1..=3).contains(&group.bot_difficulty) {
        settings.push_str(&format!(" botdifficulty:{}", group.bot_difficulty));
    }
    if !allies.is_empty() {
        settings.push_str(&format!(" bots1:{}", allies.join("|")));
    }
    if !enemies.is_empty() {
        settings.push_str(&format!(" bots2:{}", enemies.join("|")));
    }
    settings.push_str(&format!(" randombots:{}|{}", free - allies.len(), usize::from(BOT_TEAM_SIZE) - enemies.len()));

    spawn(world, server_id, opcodes::MATCH_TYPE_BOT_MATCH, &settings, &[group_id], &[], "caldavar", "botmatch", 2, BOT_TEAM_SIZE);
}

fn intersect(left: &[String], right: &[String], wildcard: Option<&str>) -> Vec<String> {
    if let Some(any) = wildcard {
        if left.iter().any(|item| item.eq_ignore_ascii_case(any)) {
            return right.to_vec();
        }
        if right.iter().any(|item| item.eq_ignore_ascii_case(any)) {
            return left.to_vec();
        }
    }
    left.iter().filter(|item| right.iter().any(|other| other.eq_ignore_ascii_case(item))).cloned().collect()
}

#[derive(Default)]
struct Team {
    groups: Vec<i32>,
    players: usize,
}

fn balanced_teams(world: &World, group_ids: &[i32], team_size: usize) -> [Team; 2] {
    let mut teams = [Team::default(), Team::default()];
    for group_id in group_ids {
        let size = world.groups.get(group_id).map(|group| group.members.len()).unwrap_or_default();
        let smaller = usize::from(teams[1].players < teams[0].players);
        let index = if teams[smaller].players + size <= team_size { smaller } else { 1 - smaller };
        if teams[index].players + size <= team_size {
            teams[index].groups.push(*group_id);
            teams[index].players += size;
        }
    }
    teams
}

fn match_pvp(world: &mut World) {
    let team_size = usize::from(world.team_size);
    let candidates = queued_groups(world, false);
    let mut used: Vec<i32> = Vec::new();

    for anchor in &candidates {
        if used.contains(anchor) {
            continue;
        }
        let Some(first) = world.groups.get(anchor) else { continue };
        let forced = first.force_matchup;
        let bucket = (first.game_type, first.map.to_lowercase(), first.ranked);
        let mut modes = split(&first.modes);
        let mut regions = split(&first.regions);
        let mut teams = [Team::default(), Team::default()];
        let mut taken: Vec<i32> = Vec::new();

        for team in &mut teams {
            for group_id in &candidates {
                if used.contains(group_id) || taken.contains(group_id) {
                    continue;
                }
                let Some(group) = world.groups.get(group_id) else { continue };
                if (group.game_type, group.map.to_lowercase(), group.ranked) != bucket {
                    continue;
                }
                if team.players + group.members.len() > team_size {
                    continue;
                }
                let common_modes = intersect(&modes, &split(&group.modes), None);
                let common_regions = intersect(&regions, &split(&group.regions), Some("NEWERTH"));
                if common_modes.is_empty() || common_regions.is_empty() {
                    continue;
                }
                modes = common_modes;
                regions = common_regions;
                team.groups.push(*group_id);
                team.players += group.members.len();
                taken.push(*group_id);
                if team.players == team_size {
                    break;
                }
            }
        }
        if teams.iter().any(|team| team.players != team_size) {
            if !forced {
                continue;
            }
            teams = balanced_teams(world, &taken, team_size);
            if teams.iter().any(|team| team.players == 0) {
                continue;
            }
        }

        let all_groups: Vec<i32> = teams.iter().flat_map(|team| team.groups.clone()).collect();
        let Some(server_id) = idle_server(world, &regions) else {
            tell_no_server(world, &all_groups);
            continue;
        };
        let mode = modes.first().cloned().unwrap_or_else(|| "ap".into());
        let (game_type, map, ranked) = bucket;
        let match_type = arranged_match_type(2, game_type, ranked);
        let settings = format!(
            "mode:{mode} map:{map} teamsize:{team_size} allheroes:true noleaver:true spectators:{}",
            team_size * 2
        );
        used.extend(all_groups.iter().copied());
        let [legion, hellbourne] = teams;
        spawn(world, server_id, match_type, &settings, &legion.groups, &hellbourne.groups, &map, &mode, game_type, team_size as u8);
    }
}

#[allow(clippy::too_many_arguments)]
fn spawn(
    world: &mut World,
    server_id: i32,
    match_type: u8,
    settings: &str,
    legion: &[i32],
    hellbourne: &[i32],
    map: &str,
    mode: &str,
    game_type: u8,
    team_size: u8,
) {
    let matchup_id = world.next_matchup_id();
    let all_groups: Vec<i32> = legion.iter().chain(hellbourne).copied().collect();
    let mut players: Vec<i32> = Vec::new();
    let mut entries: Vec<(i32, u8, u8, u8)> = Vec::new();
    for (team, groups) in [(1u8, legion), (2u8, hellbourne)] {
        let mut slot = 0u8;
        for group_id in groups {
            let group_index = all_groups.iter().position(|id| id == group_id).unwrap_or_default() as u8;
            let Some(group) = world.groups.get(group_id) else { continue };
            for member in &group.members {
                entries.push((member.account_id, team, slot, group_index));
                players.push(member.account_id);
                slot += 1;
            }
        }
    }

    let mut create = PacketWriter::new(opcodes::GS_CREATE_MATCH)
        .u8(match_type)
        .i32(matchup_id)
        .i32(0)
        .i32(rand::random::<i32>() & i32::MAX)
        .str("TMM Match #")
        .str(settings)
        .u8(0)
        .u8(0)
        .u8(entries.len() as u8);
    for (account_id, team, slot, group_index) in &entries {
        create = create.i32(*account_id).u8(*team).u8(*slot).u8(0).f32(0.0).f32(0.0).u8(0).u8(*group_index).u8(0);
    }
    create = create.i32(all_groups.len() as i32);
    for group_id in &all_groups {
        create = create.i32(*group_id);
    }

    let Some(server) = world.servers.get_mut(&server_id) else { return };
    let Some(server_chat) = server.chat.clone() else { return };
    server.assigned_matchup = Some(matchup_id);
    let location = server.location.clone();
    server_chat.send(create.finish());
    info!("matchup {matchup_id} ({settings}) for players {players:?} sent to match server {server_id}");

    // TMMMatchFound `0x1806B0590`
    let match_found = PacketWriter::new(opcodes::TMM_MATCH_FOUND_UPDATE)
        .str(map)
        .u8(team_size)
        .u8(game_type)
        .str(mode)
        .str(&location)
        .str(&format!("Match #{matchup_id}"))
        .finish();
    world.pending_matches.insert(
        matchup_id,
        PendingMatch {
            server_id,
            players: players.clone(),
            groups: all_groups.clone(),
            match_type,
            created: Instant::now(),
            announced: false,
            match_found,
        },
    );
    for group_id in all_groups {
        if let Some(group) = world.groups.get_mut(&group_id) {
            group.matchup = Some(matchup_id);
        }
    }
}

fn disband_pending(world: &mut World, matchup_id: i32, reason: &str) {
    let Some(pending) = world.pending_matches.remove(&matchup_id) else { return };
    info!("pending matchup {matchup_id} disbanded ({reason}); its groups go back into the queue");
    for group_id in &pending.groups {
        if let Some(group) = world.groups.get_mut(group_id).filter(|group| group.matchup == Some(matchup_id)) {
            group.matchup = None;
        }
    }
    if let Some(server) = world.servers.get_mut(&pending.server_id).filter(|server| server.assigned_matchup == Some(matchup_id)) {
        server.assigned_matchup = None;
    }
}

pub fn match_start_failed(world: &mut World, server_id: i32) {
    let failed: Vec<i32> = world
        .pending_matches
        .iter()
        .filter(|(_, pending)| pending.server_id == server_id && !pending.announced)
        .map(|(matchup_id, _)| *matchup_id)
        .collect();
    for matchup_id in failed {
        disband_pending(world, matchup_id, "Match failed to start.");
    }
}

fn expire_pending(world: &mut World) {
    let expired: Vec<i32> = world
        .pending_matches
        .iter()
        .filter(|(_, pending)| !pending.announced && pending.created.elapsed() > PENDING_MATCH_TIMEOUT)
        .map(|(matchup_id, _)| *matchup_id)
        .collect();
    for matchup_id in expired {
        disband_pending(world, matchup_id, "Expired");
    }
}

fn pending_unannounced(world: &World, group_id: i32) -> Option<i32> {
    let matchup_id = world.groups.get(&group_id)?.matchup?;
    world.pending_matches.get(&matchup_id).filter(|pending| !pending.announced).map(|_| matchup_id)
}

pub fn match_announced(world: &mut World, matchup_id: i32, match_id: i32) {
    let Some(pending) = world.pending_matches.get_mut(&matchup_id) else {
        warn!("announce for unknown matchup {matchup_id}");
        return;
    };
    let first_announce = !pending.announced;
    pending.announced = true;
    let groups = pending.groups.clone();
    let match_found = pending.match_found.clone();
    if first_announce {
        for group_id in groups {
            send_to_group(world, group_id, &PacketWriter::new(opcodes::TMM_GROUP_QUEUE_UPDATE).u8(group_update::GROUP_FOUND_SERVER).finish());
            let Some(group) = world.groups.get_mut(&group_id) else { continue };
            group.queued_at = None;
            group.force_matchup = false;
            send_to_group(world, group_id, &PacketWriter::new(opcodes::TMM_GROUP_LEAVE_QUEUE).finish());
            let Some(group) = world.groups.get_mut(&group_id) else { continue };
            if group.members.len() == 1 {
                let account_id = group.leader();
                world.groups.remove(&group_id);
                if let Some(client) = world.clients.get_mut(&account_id) {
                    client.group_id = None;
                }
                continue;
            }
            for (index, member) in group.members.iter_mut().enumerate() {
                member.ready = index != 0;
                member.loading_percent = 0;
                member.in_game = true;
            }
            let leader = group.leader();
            broadcast_update(world, group_id, group_update::PARTIAL_GROUP_UPDATE, leader);
        }
    }
    let Some(pending) = world.pending_matches.get(&matchup_id) else { return };
    let Some(server) = world.servers.get(&pending.server_id) else { return };
    info!("match {match_id} ready on {}:{}, sending players {:?}", server.address, server.port, pending.players);
    for account_id in &pending.players {
        if first_announce {
            world.send_to(*account_id, match_found.clone());
            world.send_to(*account_id, PacketWriter::new(opcodes::TMM_GROUP_QUEUE_UPDATE).u8(group_update::GROUP_FOUND_SERVER).finish());
        }
        let Some(client) = world.clients.get(account_id) else { continue };
        let address = crate::state::address_for_peer(&server.address, &client.reached_via);
        // AutoMatchConnect `0x1806B8E20`
        // CChatManager::MatchmakingConnect `0x1806B8990`
        let frame = PacketWriter::new(opcodes::AUTO_MATCH_CONNECT)
            .u8(pending.match_type)
            .i32(match_id)
            .str(&address)
            .u16(server.port)
            .i32(rand::random::<i32>() & i32::MAX)
            .finish();
        client.peer.send(frame);
    }
}

fn ban_seconds_left(world: &mut World, account_id: i32) -> Option<i32> {
    let until = *world.tmm_bans.get(&account_id)?;
    let now = Instant::now();
    if until <= now {
        world.tmm_bans.remove(&account_id);
        return None;
    }
    Some((until - now).as_secs_f32().ceil() as i32)
}

fn refuse_if_banned(world: &mut World, account_id: i32) -> bool {
    let Some(seconds) = ban_seconds_left(world, account_id) else { return false };
    // TMMFailedToJoin `0x1806AF5F0`
    world.send_to(account_id, PacketWriter::new(opcodes::TMM_FAILED_TO_JOIN).u8(FAILED_BANNED).i32(seconds).finish());
    true
}

fn enter_queue(world: &mut World, group_id: i32) -> Vec<i32> {
    let Some(group) = world.groups.get_mut(&group_id) else { return Vec::new() };
    group.matchup = None;
    group.queued_at = None;
    for member in &mut group.members {
        member.ready = true;
        member.loading_percent = 0;
        member.in_game = false;
    }
    let leader = group.leader();
    let members: Vec<i32> = group.members.iter().map(|member| member.account_id).collect();
    broadcast_update(world, group_id, group_update::PARTIAL_GROUP_UPDATE, leader);
    send_to_group(world, group_id, &PacketWriter::new(opcodes::TMM_START_LOADING).finish());
    members
}

pub fn report_missing(world: &mut World, missing: &[i32], present: &[i32]) -> Vec<i32> {
    let mut group_ids: Vec<i32> = present.iter().filter_map(|account_id| member_group(world, *account_id)).collect();
    let now = Instant::now();
    for account_id in missing {
        let start = world.tmm_bans.get(account_id).copied().filter(|until| *until > now).unwrap_or(now);
        world.tmm_bans.insert(*account_id, start + MISSING_PLAYER_BAN);
        if let Some(group_id) = member_group(world, *account_id) {
            group_ids.retain(|id| *id != group_id);
        }
    }
    group_ids.sort_unstable();
    group_ids.dedup();
    let mut loading = Vec::new();
    for group_id in group_ids {
        info!("matchmaking group {group_id} goes back into the queue because other players did not connect");
        loading.extend(enter_queue(world, group_id));
    }
    loading
}

pub fn match_finished(world: &mut World, server_id: i32) {
    let finished: Vec<i32> = world
        .pending_matches
        .iter()
        .filter(|(_, pending)| pending.server_id == server_id)
        .map(|(matchup_id, _)| *matchup_id)
        .collect();
    for matchup_id in finished {
        let Some(pending) = world.pending_matches.remove(&matchup_id) else { continue };
        for group_id in pending.groups {
            let Some(group) = world.groups.get_mut(&group_id) else { continue };
            if group.matchup != Some(matchup_id) {
                continue;
            }
            group.matchup = None;
            group.members.iter_mut().for_each(|member| member.in_game = false);
            let leader = group.leader();
            broadcast_update(world, group_id, group_update::FULL_GROUP_UPDATE, leader);
        }
    }
}

fn arranged_match_type(group_type: u8, game_type: u8, ranked: bool) -> u8 {
    match (group_type, game_type) {
        (GROUP_TYPE_COOP, _) => opcodes::MATCH_TYPE_BOT_MATCH,
        (_, 3 | 8 | 9 | 10) => 4,
        (_, 4) => 7,
        (_, 5) => 9,
        (_, 6 | 7) => 10,
        _ if ranked => 1,
        _ => 6,
    }
}

// TMMDisplay `0x1806B47E0`
fn write_update(world: &World, group: &Group, update_type: u8, emitter: i32, leader: i32, recipient: Option<i32>) -> Vec<u8> {
    let full = group_update::is_full(update_type);
    let mode_access = vec!["true"; split(&group.modes).len().max(1)].join("|");
    let mut packet = PacketWriter::new(opcodes::TMM_GROUP_UPDATE)
        .u8(update_type)
        .i32(emitter)
        .u8(group.members.len() as u8)
        .i16(1500)
        .i32(leader)
        .u8(arranged_match_type(group.group_type, group.game_type, group.ranked))
        .u8(group.game_type)
        .str(&group.map)
        .str(&group.modes)
        .str(&group.regions)
        .bool(group.ranked)
        .u8(group.match_fidelity)
        .u8(group.bot_difficulty)
        .bool(group.randomize_bots)
        .str("")
        .str("")
        .u8(world.team_size)
        .u8(group.group_type);

    for (index, member) in group.members.iter().enumerate() {
        if full {
            packet = packet
                .i32(member.account_id)
                .str(&member.name)
                .u8(index as u8 + 1)
                .i32(0)
                .i32(0)
                .i32(-1)
                .i32(-1)
                .bool(true)
                .i16(if group.ranked { 1500 } else { -1 });
        }
        packet = packet.u8(member.loading_percent).bool(member.ready).bool(member.in_game);
        if full {
            packet = packet.bool(true).str("white").str("Default Icon").str("NEWERTH").bool(true).str(&mode_access);
        }
    }
    if full {
        for member in &group.members {
            let friends = recipient.is_some_and(|recipient| world.are_friends(recipient, member.account_id));
            packet = packet.bool(friends);
        }
    }
    packet.finish()
}

fn broadcast_update(world: &World, group_id: i32, update_type: u8, emitter: i32) {
    let Some(group) = world.groups.get(&group_id) else { return };
    let leader = group.leader();
    for member in &group.members {
        let frame = write_update(world, group, update_type, emitter, leader, Some(member.account_id));
        world.send_to(member.account_id, frame);
    }
}
