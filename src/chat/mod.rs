mod channels;
mod client;
mod matchmaking;
pub mod opcodes;
pub mod packet;
mod servers;
mod social;
pub mod wordle;
pub mod world;

use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::io::AsyncWriteExt;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;
use tracing::{debug, info, warn};

use crate::console::{Channel, console};
use crate::state::AppState;
use packet::{PacketWriter, read_frame};
use world::{Outgoing, Peer};

// ConnectChatServer `0x1807037C0`
pub const CLIENT_PORT: u16 = 11031;

#[derive(Clone, Copy, Debug)]
pub enum PeerKind {
    Client,
    MatchServer,
    Manager,
}

impl PeerKind {
    fn label(self) -> &'static str {
        match self {
            PeerKind::Client => "Client",
            PeerKind::MatchServer => "GameServer",
            PeerKind::Manager => "Manager",
        }
    }

    fn channel(self) -> Channel {
        match self {
            PeerKind::Client => Channel::Chat,
            PeerKind::MatchServer => Channel::Game,
            PeerKind::Manager => Channel::Manager,
        }
    }
}

pub struct Connection {
    pub peer: Peer,
    pub address: SocketAddr,
    pub local_address: SocketAddr,
    pub identity: Option<i32>,
}

impl Connection {
    pub fn send(&self, frame: Vec<u8>) {
        self.peer.send(frame);
    }
}

pub async fn run(state: Arc<AppState>) -> anyhow::Result<()> {
    let config = &state.config;
    if config.chat_client_port != CLIENT_PORT {
        warn!("chat_client_port is {}, but the game client always connects to {CLIENT_PORT}", config.chat_client_port);
    }
    let listeners = [
        (config.chat_client_port, PeerKind::Client),
        (config.chat_match_server_port, PeerKind::MatchServer),
        (config.chat_manager_port, PeerKind::Manager),
    ];
    let mut tasks = Vec::new();
    for (port, kind) in listeners {
        let listener = TcpListener::bind((config.bind_address.as_str(), port)).await?;
        info!("chat server ({}) listening on {}:{port}", kind.label(), config.bind_address);
        tasks.push(tokio::spawn(accept_loop(state.clone(), listener, kind)));
    }
    tasks.push(tokio::spawn(matchmaking::broker(state.clone())));
    for task in tasks {
        task.await?;
    }
    Ok(())
}

async fn accept_loop(state: Arc<AppState>, listener: TcpListener, kind: PeerKind) {
    loop {
        match listener.accept().await {
            Ok((socket, address)) => {
                tokio::spawn(handle_connection(state.clone(), socket, address, kind));
            }
            Err(error) => {
                warn!("accept failed: {error}");
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
        }
    }
}

async fn handle_connection(state: Arc<AppState>, socket: TcpStream, address: SocketAddr, kind: PeerKind) {
    let _ = socket.set_nodelay(true);
    let local_address = socket.local_addr().unwrap_or(address);
    let (mut reader, mut writer) = socket.into_split();
    let (tx, mut rx) = mpsc::unbounded_channel::<Outgoing>();
    let label = Arc::new(Mutex::new(format!("{} {}", kind.label(), address)));

    let writer_label = label.clone();
    tokio::spawn(async move {
        while let Some(message) = rx.recv().await {
            match message {
                Outgoing::Frame(frame) => {
                    if frame.len() >= 4 {
                        let opcode = u16::from_le_bytes([frame[2], frame[3]]);
                        let peer = writer_label.lock().map(|label| label.clone()).unwrap_or_default();
                        console().packet(kind.channel(), false, &peer, opcode, &frame[4..]);
                    }
                    if writer.write_all(&frame).await.is_err() {
                        break;
                    }
                }
                Outgoing::Close => break,
            }
        }
        let _ = writer.shutdown().await;
    });

    let connection_id = state.world().next_connection_id();
    let mut connection = Connection { peer: Peer::new(connection_id, tx), address, local_address, identity: None };
    info!("{} connected from {address}", kind.label());

    loop {
        let frame = match read_frame(&mut reader).await {
            Ok(Some(frame)) => frame,
            Ok(None) => break,
            Err(error) => {
                debug!("{} {address}: read error: {error}", kind.label());
                break;
            }
        };
        let (opcode, body) = frame;
        let peer = label.lock().map(|label| label.clone()).unwrap_or_default();
        console().packet(kind.channel(), true, &peer, opcode, &body);
        if opcode == opcodes::PING {
            connection.send(PacketWriter::new(opcodes::PONG).finish());
            continue;
        }
        let identity_before = connection.identity;
        let result = match kind {
            PeerKind::Client => client::handle(&state, &mut connection, opcode, &body),
            PeerKind::MatchServer => servers::handle_match_server(&state, &mut connection, opcode, &body),
            PeerKind::Manager => servers::handle_manager(&state, &mut connection, opcode, &body),
        };
        if let Err(error) = result {
            warn!("{peer}: opcode 0x{opcode:04X} {} failed: {error:#}", opcodes::name(opcode));
        }
        if connection.identity != identity_before {
            if let (Some(id), Ok(mut label)) = (connection.identity, label.lock()) {
                *label = format!("{} ID:{id}", kind.label());
            }
        }
    }

    match kind {
        PeerKind::Client => client::disconnected(&state, &connection),
        PeerKind::MatchServer => servers::match_server_disconnected(&state, &connection),
        PeerKind::Manager => servers::manager_disconnected(&state, &connection),
    }
    let peer = label.lock().map(|label| label.clone()).unwrap_or_default();
    info!("{peer} disconnected");
}
