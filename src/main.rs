mod chat;
mod config;
mod console;
mod crypto;
mod launcher;
mod master;
mod match_stats;
mod php;
mod srp;
mod state;
mod store;

use std::path::Path;
use std::sync::Arc;

use anyhow::{Context, bail};
use tracing_subscriber::EnvFilter;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;

use config::{CONFIG_FILE, Config};
use match_stats::MatchStats;
use state::AppState;
use store::{AccountStore, AccountType};

const USAGE: &str = "\
usage:
  caldavar [serve]                                  run the master server and chat server
  caldavar add-account <name> <password> [type]      type: player (default), host, staff
  caldavar set-password <name> <password>
  caldavar list-accounts
  caldavar sync-match-server                         download / update the HoN match server files";

fn main() -> anyhow::Result<()> {
    if let Some(directory) = std::env::current_exe().ok().and_then(|exe| exe.parent().map(Path::to_path_buf)) {
        std::env::set_current_dir(directory)?;
    }
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let config = Config::load_or_create(Path::new(CONFIG_FILE))?;
    let mut accounts = AccountStore::open(Path::new(&config.accounts_file))?;

    match arguments.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
        [] | ["serve"] => {
            let match_stats = MatchStats::open(&Path::new(&config.accounts_file).with_file_name("match_stats.json"))?;
            serve(config, accounts, match_stats)
        }
        ["sync-match-server"] => {
            if launcher::synchronise_with_progress(&config) { Ok(()) } else { bail!("the match server files could not be synchronised") }
        }
        ["add-account", name, password, rest @ ..] => {
            let account_type = match rest.first() {
                Some(text) => AccountType::parse(text).with_context(|| format!("unknown account type {text:?}"))?,
                None => AccountType::Legacy,
            };
            let account = accounts.create(name, password, account_type)?;
            println!("created {:?} account {} with ID {}", account.account_type, account.name, account.id);
            Ok(())
        }
        ["set-password", name, password] => {
            accounts.set_password(name, password)?;
            println!("password updated for {name}");
            Ok(())
        }
        ["list-accounts"] => {
            for account in accounts.accounts() {
                println!("{:>6}  {:<16} {:?}", account.id, account.name, account.account_type);
            }
            Ok(())
        }
        _ => bail!("{USAGE}"),
    }
}

fn detect_local_address() -> String {
    std::net::UdpSocket::bind(("0.0.0.0", 0))
        .and_then(|socket| {
            socket.connect(("8.8.8.8", 80))?;
            socket.local_addr()
        })
        .map(|address| address.ip().to_string())
        .unwrap_or_else(|_| "127.0.0.1".into())
}

fn serve(config: Config, accounts: AccountStore, match_stats: MatchStats) -> anyhow::Result<()> {
    let bound_children = launcher::kill_children_on_exit();
    if config.match_server_autostart {
        launcher::setup(&config);
    }
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("caldavar=info"));
    tracing_subscriber::registry().with(filter).with(console::ConsoleLayer).init();
    if cfg!(windows) && !bound_children {
        tracing::warn!("could not tie the match server to this window: close it with mstop before exiting");
    }

    let state = Arc::new(AppState::new(config, accounts, match_stats, detect_local_address()));
    console::start(&state);
    let has_players = state
        .accounts()
        .accounts()
        .iter()
        .any(|account| !matches!(account.account_type, AccountType::Staff | AccountType::ServerHost));
    if !has_players {
        tracing::warn!("no accounts yet: type `add <name> <password>` to create one");
    }
    console::spawn_command_reader(state.clone());
    launcher::autostart(&state);

    let runtime = tokio::runtime::Runtime::new()?;
    runtime.block_on(async move {
        tokio::spawn(console::title_loop(state.clone()));
        tokio::select! {
            result = master::run(state.clone()) => result,
            result = chat::run(state.clone()) => result,
            _ = tokio::signal::ctrl_c() => {
                tracing::info!("shutting down");
                Ok(())
            }
        }
    })
}
