//! Papermech server. Wiring only — every rule lives in engine.rs / sim.rs.
//!
//!   ws clients -> mpsc<Cmd> -> ingest thread (owns Engine + fold Stream)
//!              -> broadcast<(target, json)> -> ws clients
//!
//! A tokio interval feeds Cmd::Tick into the same mpsc, so the ingest
//! thread stays the single writer.

mod engine;
mod sensor;
mod model;
mod parts;
mod sim;

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use axum::{
    Router,
    extract::State,
    extract::ws::{Message, WebSocket, WebSocketUpgrade},
    response::Html,
    routing::get,
};
use tokio::sync::broadcast;

use engine::{Engine, Outbound};
use model::{Cmd, TICK_MS, WireCmd};

/// (Some(conn_id), json) is for one client; (None, json) is for everyone.
type Outgoing = (Option<u64>, String);

fn main() {
    let db_path = std::env::temp_dir().join("papermech.db");
    let _ = std::fs::remove_dir_all(&db_path); // fresh arena per run

    let (cmd_tx, cmd_rx) = mpsc::channel::<Cmd>();
    let (out_tx, _) = broadcast::channel::<Outgoing>(1024);

    let out_tx_ingest = out_tx.clone();
    std::thread::spawn(move || ingest(&db_path, cmd_rx, out_tx_ingest));
    serve(cmd_tx, out_tx);
}

fn ingest(db_path: &std::path::Path, rx: mpsc::Receiver<Cmd>, out: broadcast::Sender<Outgoing>) {
    let mut engine = Engine::new(db_path);
    for cmd in rx {
        for msg in engine.apply(cmd) {
            let sent = match msg {
                Outbound::To(conn, m) => out.send((Some(conn), serde_json::to_string(&m).unwrap())),
                Outbound::Broadcast(m) => out.send((None, serde_json::to_string(&m).unwrap())),
            };
            let _ = sent; // no subscribers yet is fine
        }
    }
}

#[tokio::main]
async fn serve(cmd_tx: mpsc::Sender<Cmd>, out_tx: broadcast::Sender<Outgoing>) {
    let tick_tx = cmd_tx.clone();
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_millis(TICK_MS));
        loop {
            interval.tick().await;
            if tick_tx.send(Cmd::Tick { now_ms: now_ms() }).is_err() {
                return;
            }
        }
    });

    let app = Router::new()
        .route("/", get(index))
        .route("/ws", get(ws_upgrade))
        .with_state((cmd_tx, out_tx));

    let port: u16 = std::env::var("MECH_PORT").ok().and_then(|p| p.parse().ok()).unwrap_or(3000);
    let addr = format!("0.0.0.0:{port}");
    println!("papermech on http://localhost:{port} (ws at /ws; UI served by vite on :5173)");
    let listener = tokio::net::TcpListener::bind(&addr).await.unwrap();
    axum::serve(listener, app).await.unwrap();
}

type AppState = (mpsc::Sender<Cmd>, broadcast::Sender<Outgoing>);

static NEXT_CONN_ID: AtomicU64 = AtomicU64::new(1);

async fn ws_upgrade(State(state): State<AppState>, ws: WebSocketUpgrade) -> impl axum::response::IntoResponse {
    ws.on_upgrade(move |socket| handle_socket(socket, state))
}

async fn handle_socket(mut socket: WebSocket, (cmd_tx, out_tx): AppState) {
    let conn_id = NEXT_CONN_ID.fetch_add(1, Ordering::Relaxed);
    let mut out_rx = out_tx.subscribe();
    loop {
        tokio::select! {
            outgoing = out_rx.recv() => {
                match outgoing {
                    Ok((target, json)) => {
                        if target.is_none_or(|t| t == conn_id)
                            && socket.send(Message::text(json)).await.is_err()
                        {
                            break;
                        }
                    }
                    // lagged: skip missed snapshots, keep going
                    Err(broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
            incoming = socket.recv() => {
                let Some(Ok(Message::Text(text))) = incoming else { break };
                // malformed input simply fails to parse and is dropped
                if let Ok(cmd) = serde_json::from_str::<WireCmd>(&text) {
                    if cmd_tx.send(Cmd::Wire { conn_id, cmd }).is_err() {
                        break;
                    }
                }
            }
        }
    }
    let _ = cmd_tx.send(Cmd::Disconnect { conn_id });
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis() as u64
}

async fn index() -> Html<&'static str> {
    Html("<h1>papermech server</h1><p>Run the client: <code>npm run dev</code> at the repo root, then open http://localhost:5173</p>")
}
