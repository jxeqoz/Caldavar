use std::fmt::Write as _;
use std::io::{BufRead, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use tracing::field::{Field, Visit};
use tracing::{Event, Level, Subscriber};
use tracing_subscriber::Layer;
use tracing_subscriber::layer::Context;

use crate::chat::opcodes;
use crate::chat::packet::PacketWriter;
use crate::state::AppState;
use crate::store::AccountType;

const RESET: &str = "\x1b[0m";
const BOLD: &str = "\x1b[1m";
const DIM: &str = "\x1b[38;5;240m";
const GRAY: &str = "\x1b[38;5;245m";
const WHITE: &str = "\x1b[38;5;255m";
const RED: &str = "\x1b[38;5;203m";
const GREEN: &str = "\x1b[38;5;114m";
const YELLOW: &str = "\x1b[38;5;221m";
const ORANGE: &str = "\x1b[38;5;215m";
const BLUE: &str = "\x1b[38;5;111m";
const CYAN: &str = "\x1b[38;5;80m";
const MAGENTA: &str = "\x1b[38;5;177m";
const GOLD: &str = "\x1b[38;5;220m";

const BOX_WIDTH: usize = 86;
const HEX_PREVIEW_BYTES: usize = 256;

#[derive(Clone, Copy)]
pub enum Channel {
    Chat,
    Game,
    Manager,
}

impl Channel {
    fn tag(self) -> (&'static str, &'static str) {
        match self {
            Channel::Chat => ("CHAT", CYAN),
            Channel::Game => ("GAME", MAGENTA),
            Channel::Manager => ("MGR", ORANGE),
        }
    }
}

pub struct Console {
    started: Instant,
    output: Mutex<()>,
    ansi: AtomicBool,
    pub trace_packets: AtomicBool,
    pub hex: AtomicBool,
    pub show_ping: AtomicBool,
    pub trace_http: AtomicBool,
    pub http_body: AtomicBool,
    log_file: Mutex<Option<std::fs::File>>,
}

static CONSOLE: LazyLock<Console> = LazyLock::new(|| Console {
    started: Instant::now(),
    log_file: Mutex::new(None),
    output: Mutex::new(()),
    ansi: AtomicBool::new(false),
    trace_packets: AtomicBool::new(true),
    hex: AtomicBool::new(false),
    show_ping: AtomicBool::new(false),
    trace_http: AtomicBool::new(true),
    http_body: AtomicBool::new(false),
});

pub fn console() -> &'static Console {
    &CONSOLE
}

fn flag(flag: &AtomicBool) -> bool {
    flag.load(Ordering::Relaxed)
}

fn timestamp() -> String {
    chrono::Local::now().format("%H:%M:%S%.3f").to_string()
}

fn tag(name: &str, colour: &str) -> String {
    format!("{colour}{BOLD}[{name:<4}]{RESET}")
}

fn human_bytes(bytes: usize) -> String {
    match bytes {
        0..1024 => format!("{bytes}B"),
        1024..1_048_576 => format!("{:.1}KB", bytes as f64 / 1024.0),
        _ => format!("{:.1}MB", bytes as f64 / 1_048_576.0),
    }
}

impl Console {
    fn write(&self, text: &str) {
        let plain = strip_ansi(text);
        if let Some(file) = self.log_file.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).as_mut() {
            let _ = file.write_all(plain.as_bytes());
        }
        self.write_screen(if flag(&self.ansi) { text } else { &plain });
    }

    fn write_screen(&self, text: &str) {
        let _guard = self.output.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut stdout = std::io::stdout().lock();
        let _ = stdout.write_all(text.as_bytes());
        let _ = stdout.flush();
    }

    fn open_log_file(&self) -> Option<String> {
        std::fs::create_dir_all("logs").ok()?;
        let path = format!("logs/caldavar-{}.log", chrono::Local::now().format("%Y-%m-%d"));
        let file = std::fs::OpenOptions::new().create(true).append(true).open(&path).ok()?;
        *self.log_file.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(file);
        Some(path)
    }

    fn line(&self, body: &str) {
        self.write(&format!("{DIM}{}{RESET} {body}{RESET}\n", timestamp()));
    }

    pub fn packet(&self, channel: Channel, inbound: bool, peer: &str, opcode: u16, body: &[u8]) {
        if !flag(&self.trace_packets) {
            return;
        }
        if matches!(opcode, opcodes::PING | opcodes::PONG) && !flag(&self.show_ping) {
            return;
        }
        let (name, colour) = channel.tag();
        let (arrow, verb) = if inbound { (format!("{GREEN}◄"), "RECV") } else { (format!("{ORANGE}►"), "SEND") };
        self.line(&format!(
            "{} {arrow} {verb}{RESET} {YELLOW}0x{opcode:04X}{RESET} {WHITE}{:<26}{RESET} {GRAY}{:>7}{RESET}  {DIM}{peer}{RESET}",
            tag(name, colour),
            opcodes::name(opcode),
            human_bytes(body.len()),
        ));
        if flag(&self.hex) && !body.is_empty() {
            self.write(&format!("{DIM}{}{RESET}", hex_dump(body)));
        }
    }

    pub fn http(&self, method: &str, path: &str, function: &str, status: u16, millis: u128, size: usize, remote: &str, body: &str) {
        let failed = status >= 400;
        if !flag(&self.trace_http) && !failed {
            return;
        }
        let status_colour = match status {
            200..=299 => GREEN,
            400..=499 => YELLOW,
            _ => RED,
        };
        let function = if function.is_empty() { String::new() } else { format!(" {CYAN}f={function}{RESET}") };
        self.line(&format!(
            "{} {GREEN}◄{RESET} {WHITE}{method} {path}{RESET}{function} {DIM}→{RESET} {status_colour}{status}{RESET} {GRAY}{millis}ms {}{RESET}  {DIM}{remote}{RESET}",
            tag("HTTP", BLUE),
            human_bytes(size),
        ));
        if flag(&self.http_body) {
            let preview: String = body.chars().take(600).collect();
            let more = if body.chars().count() > 600 { " …" } else { "" };
            self.write(&format!("{DIM}             │ {preview}{more}{RESET}\n"));
        }
    }

    fn reply(&self, text: &str) {
        let mut lines = text.lines();
        if let Some(first) = lines.next() {
            self.line(&format!("{} {WHITE}{first}", tag("CMD", GOLD)));
        }
        for rest in lines {
            self.write(&format!("{WHITE}                    {rest}{RESET}\n"));
        }
    }

    pub fn uptime(&self) -> Duration {
        self.started.elapsed()
    }
}

fn strip_ansi(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut characters = text.chars();
    while let Some(character) = characters.next() {
        if character != '\x1b' {
            out.push(character);
            continue;
        }
        match characters.next() {
            Some('[') => {
                for code in characters.by_ref() {
                    if code.is_ascii_alphabetic() {
                        break;
                    }
                }
            }
            Some(']') => {
                for code in characters.by_ref() {
                    if code == '\x07' {
                        break;
                    }
                }
            }
            _ => {}
        }
    }
    out
}

fn visible_width(text: &str) -> usize {
    strip_ansi(text).chars().count()
}

pub fn hex_dump(bytes: &[u8]) -> String {
    let shown = &bytes[..bytes.len().min(HEX_PREVIEW_BYTES)];
    let mut out = String::new();
    for (line, chunk) in shown.chunks(16).enumerate() {
        let _ = write!(out, "             │ {:04x}  ", line * 16);
        for index in 0..16 {
            match chunk.get(index) {
                Some(byte) => {
                    let _ = write!(out, "{byte:02x} ");
                }
                None => out.push_str("   "),
            }
            if index == 7 {
                out.push(' ');
            }
        }
        out.push(' ');
        out.extend(chunk.iter().map(|byte| if byte.is_ascii_graphic() || *byte == b' ' { *byte as char } else { '·' }));
        out.push('\n');
    }
    if bytes.len() > shown.len() {
        let _ = writeln!(out, "             │ … {} more bytes", bytes.len() - shown.len());
    }
    out
}

fn box_line(content: &str) -> String {
    let padding = BOX_WIDTH.saturating_sub(visible_width(content) + 4);
    format!("  {GRAY}│{RESET} {content}{} {GRAY}│{RESET}\n", " ".repeat(padding))
}

fn box_rule(left: char, right: char) -> String {
    format!("  {GRAY}{left}{}{right}{RESET}\n", "─".repeat(BOX_WIDTH - 2))
}

pub fn start(state: &Arc<AppState>) {
    use std::io::IsTerminal;
    let interactive = std::io::stdout().is_terminal();
    #[cfg(windows)]
    let interactive = interactive && nu_ansi_term::enable_ansi_support().is_ok();
    console().ansi.store(interactive, Ordering::Relaxed);
    let log_path = console().open_log_file().unwrap_or_else(|| "(not writable)".into());

    let config = &state.config;
    let address = &state.lan_address;
    let port = config.http_port;
    let accounts = state.accounts().accounts().len();

    let mut banner = String::from("\n");
    banner.push_str(&box_rule('╭', '╮'));
    banner.push_str(&box_line(&format!(
        "{GOLD}{BOLD}{}{RESET}  {GRAY}Heroes of Newerth 4.10.1 · master + chat server · v{}{RESET}",
        config.server_name,
        env!("CARGO_PKG_VERSION")
    )));
    banner.push_str(&box_rule('├', '┤'));
    banner.push_str(&box_line(&format!("{GRAY}Master   {RESET}{WHITE}http://{}:{port}{RESET}", config.bind_address)));
    banner.push_str(&box_line(&format!(
        "{GRAY}Chat     {RESET}{WHITE}:{}{RESET} {GRAY}clients{RESET}   {WHITE}:{}{RESET} {GRAY}match servers{RESET}   {WHITE}:{}{RESET} {GRAY}managers{RESET}",
        config.chat_client_port, config.chat_match_server_port, config.chat_manager_port
    )));
    banner.push_str(&box_line(&format!(
        "{GRAY}Address  {RESET}{YELLOW}{address}{RESET} {GRAY}(public_address = {}){RESET}",
        config.public_address
    )));
    banner.push_str(&box_line(&format!(
        "{GRAY}Accounts {RESET}{WHITE}{accounts}{RESET}        {GRAY}Items unlocked for everyone {RESET}{WHITE}{}{RESET}",
        crate::master::items::owned_count()
    )));
    banner.push_str(&box_rule('├', '┤'));
    banner.push_str(&box_line(&format!("{GOLD}{BOLD}CLIENT{RESET} {GRAY}(players run this; on the internet use the VPS public IP){RESET}")));
    banner.push_str(&box_line(&format!("{WHITE}hon_x64.exe -masterserver {address}:{port} -webserver {address}:{port}{RESET}")));
    banner.push_str(&box_line(&format!(
        "{WHITE}            -messageserver {address}:{port} -mod \"base;game;KONGOR/configuration;{RESET}"
    )));
    banner.push_str(&box_line(&format!("{WHITE}            KONGOR/updates;KONGOR/extensions;client\"{RESET}")));
    banner.push_str(&box_rule('╰', '╯'));
    let _ = writeln!(banner, "  {GRAY}Type {RESET}{GOLD}help{RESET}{GRAY} for commands.   {GREEN}◄{GRAY} received   {ORANGE}►{GRAY} sent   log {log_path}{RESET}\n");
    console().write(&banner);
}

struct ProcessUsage {
    last_cpu: Duration,
    last_wall: Instant,
}

impl ProcessUsage {
    fn new() -> Self {
        Self { last_cpu: process_cpu_time(), last_wall: Instant::now() }
    }

    fn cpu_percent(&mut self) -> f64 {
        let cpu = process_cpu_time();
        let wall = self.last_wall.elapsed();
        let cores = std::thread::available_parallelism().map(|cores| cores.get()).unwrap_or(1) as f64;
        let used = cpu.saturating_sub(self.last_cpu).as_secs_f64();
        self.last_cpu = cpu;
        self.last_wall = Instant::now();
        if wall.is_zero() { 0.0 } else { used / wall.as_secs_f64() / cores * 100.0 }
    }
}

#[cfg(windows)]
fn process_cpu_time() -> Duration {
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
    let empty = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
    let (mut created, mut exited, mut kernel, mut user) = (empty, empty, empty, empty);
    let ok = unsafe { GetProcessTimes(GetCurrentProcess(), &mut created, &mut exited, &mut kernel, &mut user) };
    if ok == 0 {
        return Duration::ZERO;
    }
    let ticks = |time: FILETIME| (u64::from(time.dwHighDateTime) << 32) | u64::from(time.dwLowDateTime);
    Duration::from_nanos((ticks(kernel) + ticks(user)) * 100)
}

#[cfg(not(windows))]
fn process_cpu_time() -> Duration {
    Duration::ZERO
}

#[cfg(windows)]
fn process_memory_bytes() -> usize {
    use windows_sys::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    let mut counters: PROCESS_MEMORY_COUNTERS = unsafe { std::mem::zeroed() };
    counters.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
    let ok = unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut counters, counters.cb) };
    if ok == 0 { 0 } else { counters.WorkingSetSize }
}

#[cfg(not(windows))]
fn process_memory_bytes() -> usize {
    0
}

pub async fn title_loop(state: Arc<AppState>) {
    let mut ticker = tokio::time::interval(Duration::from_secs(1));
    let mut usage = ProcessUsage::new();
    loop {
        ticker.tick().await;
        let cpu = usage.cpu_percent();
        if !flag(&console().ansi) {
            continue;
        }
        let (online, idle, servers, groups) = {
            let world = state.world();
            let idle = world.servers.values().filter(|server| server.available()).count();
            (world.clients.len(), idle, world.servers.len(), world.groups.len())
        };
        let title = format!(
            "{} | SERVER | Online: {online} | Servers: {idle}/{servers} | Groups: {groups} | RAM {} MB | CPU {cpu:.1}% | Up {} | {}",
            state.config.server_name,
            process_memory_bytes() / 1_048_576,
            format_duration(console().uptime()),
            chrono::Local::now().format("%d/%m/%Y %H:%M:%S"),
        );
        console().write_screen(&format!("\x1b]0;{title}\x07"));
    }
}

fn format_duration(duration: Duration) -> String {
    let seconds = duration.as_secs();
    format!("{:02}:{:02}:{:02}", seconds / 3600, seconds / 60 % 60, seconds % 60)
}

pub fn spawn_command_reader(state: Arc<AppState>) {
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines() {
            let Ok(line) = line else { break };
            let line = line.trim();
            if !line.is_empty() {
                run_command(&state, line);
            }
        }
    });
}

fn say(text: &str) {
    console().reply(text);
}

fn set_flag(target: &AtomicBool, value: Option<&str>, name: &str) {
    let enabled = match value {
        Some("on") => true,
        Some("off") => false,
        _ => !flag(target),
    };
    target.store(enabled, Ordering::Relaxed);
    say(&format!("{name}: {}", if enabled { format!("{GREEN}on{RESET}") } else { format!("{RED}off{RESET}") }));
}

const HELP: &str = "commands
add <name> <password> [player|host|staff]   create an account (host = match server login)
passwd <name> <password>                     change a password
accounts                                     list accounts
online                                       players connected to chat
servers                                      registered match servers
kick <name>                                  disconnect a player
give <name> <gold> <silver> [tickets]        add coins / plinko tickets (negative to take)
code <CODE> <gold> <silver> [tickets]        create a one-use store redeem code
codes                                        list redeem codes
msync                                        download / update the HoN match server files (about 2.3 GB)
mstart / mstop / mstatus                     start, stop or check the match server
mshow / mhide                                show or hide the match server windows (hidden by default)
mail <name|all> <subject> | <body>           put a message in players' in-game mailbox
announce <title> | <body>                    add a news page (use \n for a new paragraph)
announcements / unannounce <number>          list / remove news pages
say <message>                                message every player
rename <name> <new name>                     rename an account (online friends see it at once)
maintenance [chat|matchmaking]               show the maintenance notice to every player
wordle <word>                                set the word of the WORDLE chat channels
trace [on|off]                               chat packet trace
hex [on|off]                                 hex dump under each packet
ping [on|off]                                show PING/PONG
http [on|off]                                HTTP request trace
body [on|off]                                HTTP response bodies
cls                                          clear the window
quit                                         stop the server";

fn run_command(state: &Arc<AppState>, line: &str) {
    let words: Vec<&str> = line.split_whitespace().collect();
    let console = console();
    match words.as_slice() {
        ["help" | "?"] => say(HELP),
        ["add", name, password, rest @ ..] => {
            let account_type = match rest.first() {
                Some(text) => match AccountType::parse(text) {
                    Some(account_type) => account_type,
                    None => return say(&format!("{RED}unknown account type {text:?}: use player, host or staff")),
                },
                None => AccountType::Legacy,
            };
            match state.accounts().create(name, password, account_type) {
                Ok(account) => say(&format!("{GREEN}created{RESET} {:?} account {BOLD}{}{RESET} (ID {})", account.account_type, account.name, account.id)),
                Err(error) => say(&format!("{RED}could not create account: {error}")),
            }
        }
        ["passwd", name, password] => match state.accounts().set_password(name, password) {
            Ok(()) => say(&format!("{GREEN}password changed{RESET} for {name}")),
            Err(error) => say(&format!("{RED}could not change password: {error}")),
        },
        ["accounts"] => {
            let mut text = format!("{} account(s)", state.accounts().accounts().len());
            for account in state.accounts().accounts() {
                let _ = write!(text, "\n{:>5}  {:<16} {:?}", account.id, account.name, account.account_type);
            }
            say(&text);
        }
        ["online"] => {
            let world = state.world();
            let mut text = format!("{} player(s) online", world.clients.len());
            for client in world.clients.values() {
                let channels = client.channels.join(", ");
                let _ = write!(text, "\nID:{:<5} {:<16} status {}  [{channels}]", client.account_id, client.name, client.status);
            }
            say(&text);
        }
        ["servers"] => {
            let world = state.world();
            let mut text = format!("{} match server(s)", world.servers.len());
            for server in world.servers.values() {
                let _ = write!(
                    text,
                    "\nID:{:<11} {:<20} {}:{}  {}  status {}  chat {}  busy {}",
                    server.id,
                    server.name,
                    server.address,
                    server.port,
                    server.location,
                    server.status,
                    if server.chat.is_some() { "yes" } else { "no" },
                    server.assigned_matchup.map(|id| id.to_string()).unwrap_or_else(|| "no".into()),
                );
            }
            say(&text);
        }
        ["give", name, gold, silver, rest @ ..] => {
            let amounts = (gold.parse::<i64>(), silver.parse::<i64>(), rest.first().map_or(Ok(0), |tickets| tickets.parse::<i64>()));
            let (Ok(gold), Ok(silver), Ok(tickets)) = amounts else {
                return say(&format!("{RED}amounts must be whole numbers"));
            };
            let mut accounts = state.accounts();
            let Some(account_id) = accounts.by_name(name).map(|account| account.id) else {
                return say(&format!("{RED}no account named {name}"));
            };
            match accounts.add_currency(account_id, gold, silver, tickets) {
                Ok(account) => say(&format!(
                    "{GREEN}{}{RESET} now has {} gold, {} silver, {} tickets",
                    account.name, account.gold_coins, account.silver_coins, account.plinko_tickets
                )),
                Err(error) => say(&format!("{RED}could not give: {error}")),
            }
        }
        ["code", code, gold, silver, rest @ ..] => {
            let amounts = (gold.parse::<i64>(), silver.parse::<i64>(), rest.first().map_or(Ok(0), |tickets| tickets.parse::<i64>()));
            let (Ok(gold), Ok(silver), Ok(tickets)) = amounts else {
                return say(&format!("{RED}amounts must be whole numbers"));
            };
            match state.accounts().add_redeem_code(code, gold, silver, tickets) {
                Ok(()) => say(&format!("{GREEN}code {}{RESET} gives {gold} gold, {silver} silver, {tickets} tickets", code.to_uppercase())),
                Err(error) => say(&format!("{RED}could not add code: {error}")),
            }
        }
        ["mail", target, ..] => {
            let text = line.splitn(3, ' ').nth(2).unwrap_or_default();
            let (subject, body) = text.split_once('|').map(|(subject, body)| (subject.trim(), body.trim())).unwrap_or((text.trim(), ""));
            if subject.is_empty() {
                return say(&format!("{RED}usage: mail <name|all> <subject> | <body>"));
            }
            let mut accounts = state.accounts();
            let recipients: Vec<i32> = if target.eq_ignore_ascii_case("all") {
                accounts.accounts().iter().filter(|account| account.account_type != AccountType::ServerHost).map(|account| account.id).collect()
            } else {
                accounts.by_name(target).map(|account| vec![account.id]).unwrap_or_default()
            };
            if recipients.is_empty() {
                return say(&format!("{RED}no account named {target}"));
            }
            let mut sent = 0;
            for id in &recipients {
                if accounts.send_message(*id, subject, "", "", body, "CALDAVAR").is_ok() {
                    sent += 1;
                }
            }
            say(&format!("{GREEN}mail sent{RESET} to {sent} account(s)"));
        }
        ["announce", ..] => {
            let text = line.split_once(' ').map(|(_, rest)| rest).unwrap_or_default();
            let (title, body) = text.split_once('|').map(|(title, body)| (title.trim(), body.trim())).unwrap_or((text.trim(), ""));
            if title.is_empty() {
                return say(&format!("{RED}usage: announce <title> | <body>"));
            }
            match state.accounts().add_announcement(title, body) {
                Ok(()) => say(&format!("{GREEN}news page added:{RESET} {title}")),
                Err(error) => say(&format!("{RED}could not add the news page: {error}")),
            }
        }
        ["announcements"] => {
            let accounts = state.accounts();
            let mut text = format!("{} news page(s)", accounts.announcements().len());
            for (index, entry) in accounts.announcements().iter().enumerate() {
                let _ = write!(text, "
{:>3}  {}", index + 1, entry.title);
            }
            say(&text);
        }
        ["unannounce", number] => match number.parse::<usize>().ok().and_then(|number| number.checked_sub(1)) {
            Some(index) => match state.accounts().remove_announcement(index) {
                Ok(true) => say(&format!("{GREEN}news page {number} removed")),
                _ => say(&format!("{RED}no news page {number}")),
            },
            None => say(&format!("{RED}usage: unannounce <number>")),
        },
        ["msync"] => {
            say(&format!("downloading the match server files into {} (progress appears in this window)", state.config.match_server_dir));
            crate::launcher::start_sync(state.config.clone());
        }
        ["mstart"] => crate::launcher::start(state.clone()),
        ["mstop"] => crate::launcher::stop(&state.config),
        ["mstatus"] => say(&crate::launcher::status(&state.config)),
        ["mshow"] => crate::launcher::set_windows_shown(true),
        ["mhide"] => crate::launcher::set_windows_shown(false),
        ["codes"] => {
            let accounts = state.accounts();
            let mut text = format!("{} redeem code(s)", accounts.redeem_codes().len());
            for entry in accounts.redeem_codes() {
                let used = entry.redeemed_by.map(|id| format!("used by account {id}")).unwrap_or_else(|| "unused".into());
                let _ = write!(text, "
{:<20} {:>6} gold {:>6} silver {:>6} tickets  {used}", entry.code, entry.gold, entry.silver, entry.tickets);
            }
            say(&text);
        }
        ["kick", name] => {
            let world = state.world();
            match world.client_by_name(name) {
                Some(client) => {
                    client.peer.send(PacketWriter::new(opcodes::LOGOUT).u8(1).finish());
                    client.peer.close();
                    say(&format!("kicked {}", client.name));
                }
                None => say(&format!("{YELLOW}{name} is not online")),
            }
        }
        ["rename", old, new] => {
            let renamed = {
                let mut accounts = state.accounts();
                match accounts.by_name(old).map(|account| account.id) {
                    Some(account_id) => accounts.rename(account_id, new).map(|account| {
                        let display = accounts.name_with_tag(&account);
                        (account, display)
                    }),
                    None => return say(&format!("{RED}no account named {old}")),
                }
            };
            match renamed {
                Ok((account, display)) => {
                    state.world().rename_client(account.id, &account.name, &display);
                    say(&format!("{GREEN}renamed{RESET} {old} to {BOLD}{}{RESET}", account.name));
                }
                Err(error) => say(&format!("{RED}could not rename: {error}")),
            }
        }
        ["wordle", word] => match crate::chat::wordle::set_word(state, word, &state.config.server_name) {
            Ok(text) => say(&format!("{GREEN}{text}{RESET}")),
            Err(refusal) => say(&format!("{RED}{refusal}")),
        },
        // HandleMaintenanceMessage `0x1806BDFE0`
        ["maintenance", rest @ ..] => {
            let kind = match rest.first().copied() {
                None | Some("chat") => opcodes::maintenance::CHAT,
                Some("matchmaking" | "mm") => opcodes::maintenance::MATCHMAKING,
                Some(other) => return say(&format!("{RED}unknown maintenance notice {other:?}: use chat or matchmaking")),
            };
            let frame = PacketWriter::new(opcodes::MAINTENANCE_MESSAGE).u8(kind).finish();
            let world = state.world();
            for client in world.clients.values() {
                client.peer.send(frame.clone());
            }
            say(&format!("maintenance notice sent to {} player(s)", world.clients.len()));
        }
        ["say", ..] => {
            let message = line.split_once(' ').map(|(_, rest)| rest).unwrap_or_default();
            let frame = PacketWriter::new(opcodes::MESSAGE_ALL).str("Server").str(message).finish();
            let world = state.world();
            for client in world.clients.values() {
                client.peer.send(frame.clone());
            }
            say(&format!("sent to {} player(s)", world.clients.len()));
        }
        ["trace", rest @ ..] => set_flag(&console.trace_packets, rest.first().copied(), "packet trace"),
        ["hex", rest @ ..] => set_flag(&console.hex, rest.first().copied(), "hex dumps"),
        ["ping", rest @ ..] => set_flag(&console.show_ping, rest.first().copied(), "PING/PONG"),
        ["http", rest @ ..] => set_flag(&console.trace_http, rest.first().copied(), "HTTP trace"),
        ["body", rest @ ..] => set_flag(&console.http_body, rest.first().copied(), "HTTP bodies"),
        ["cls" | "clear"] => console.write("\x1b[2J\x1b[3J\x1b[H"),
        ["quit" | "exit" | "stop"] => {
            say("stopping");
            std::process::exit(0);
        }
        _ => say(&format!("{YELLOW}unknown command {line:?}{RESET}, type help")),
    }
}

pub struct ConsoleLayer;

struct MessageVisitor(String);

impl Visit for MessageVisitor {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        if field.name() == "message" {
            let _ = write!(self.0, "{value:?}");
        } else {
            let _ = write!(self.0, " {}={value:?}", field.name());
        }
    }
}

fn source_tag(target: &str) -> &'static str {
    let module = target.trim_start_matches("caldavar::");
    match module {
        _ if module.starts_with("master::client") => "Login",
        _ if module.starts_with("master") => "Master",
        _ if module.starts_with("chat::servers") => "GameSrv",
        _ if module.starts_with("chat::matchmaking") => "Match",
        _ if module.starts_with("chat") => "Chat",
        _ => "Server",
    }
}

impl<S: Subscriber> Layer<S> for ConsoleLayer {
    fn on_event(&self, event: &Event<'_>, _context: Context<'_, S>) {
        let metadata = event.metadata();
        let mut visitor = MessageVisitor(String::new());
        event.record(&mut visitor);
        let source = format!("{GRAY}{:<9}{RESET}", format!("[{}]", source_tag(metadata.target())));
        let message = visitor.0;
        let body = match *metadata.level() {
            Level::ERROR => format!("{} {source} {RED}{message}", tag("ERR", RED)),
            Level::WARN => format!("{} {source} {YELLOW}{message}", tag("WARN", YELLOW)),
            Level::INFO => format!("{} {source} {WHITE}{message}", tag("INFO", GREEN)),
            _ => format!("{} {source} {GRAY}{message}", tag("DBG", DIM)),
        };
        console().line(&body);
    }
}
