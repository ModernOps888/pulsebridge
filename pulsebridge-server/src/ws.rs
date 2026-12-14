use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use axum::{
    extract::{
        ws::{Message, WebSocket, WebSocketUpgrade},
        ConnectInfo, Query, State,
    },
    http::{header, HeaderMap},
    response::IntoResponse,
};
use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;
use chrono::Local;
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use tokio::time::interval;

use crate::capture::ScreenCapturer;
use crate::models::{IdeSource, WsClientMessage, WsServerMessage};
use crate::state::SharedState;

#[derive(Debug, Deserialize)]
pub struct WsQuery {
    pub token: Option<String>,
}

pub async fn ws_handler(
    ws: WebSocketUpgrade,
    State(state): State<SharedState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Query(query): Query<WsQuery>,
) -> impl IntoResponse {
    let client_ip = crate::auth::extract_client_ip(addr, &headers);
    let bearer_token = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.strip_prefix("Bearer "))
        .map(|s| s.trim().to_string());
    let initial_token = bearer_token.or(query.token);

    ws.on_upgrade(move |socket| handle_socket(socket, state, initial_token, client_ip))
}

async fn handle_socket(
    socket: WebSocket,
    state: SharedState,
    initial_token: Option<String>,
    client_ip: String,
) {
    let (mut sender, mut receiver) = socket.split();

    // Check if initial token was provided in Authorization Bearer header or query param
    let mut is_authenticated = false;
    let mut initial_auth_err: Option<String> = None;
    if let Some(ref tok) = initial_token {
        match state.auth().verify_ws_token(&client_ip, tok) {
            Ok(()) => {
                is_authenticated = true;
            }
            Err(err) => {
                initial_auth_err = Some(err);
            }
        }
    }

    let auth_flag = Arc::new(AtomicBool::new(is_authenticated));

    if let Some(err_msg) = initial_auth_err {
        let resp = WsServerMessage::AuthResponse {
            success: false,
            message: err_msg.clone(),
        };
        if let Ok(json_str) = serde_json::to_string(&resp) {
            let _ = sender.send(Message::Text(json_str)).await;
        }
        if err_msg.to_lowercase().contains("locked out") {
            let _ = sender.send(Message::Close(None)).await;
            return;
        }
    }

    // If pre-authenticated via query token, send initial state immediately
    if is_authenticated {
        let init_msg = WsServerMessage::InitialState {
            task: state.get_task_progress(),
            recent_steps: state.get_recent_steps(),
            telemetry: state.get_telemetry(),
            windows: ScreenCapturer::list_ide_windows(),
            projects: state.get_project_chats(),
        };

        if let Ok(json_str) = serde_json::to_string(&init_msg) {
            let _ = sender.send(Message::Text(json_str)).await;
        }
    }

    let mut broadcast_rx = state.subscribe();
    let state_for_reader = state.clone();

    // Channel for forwarding messages to WebSocket writer
    let (ws_out_tx, mut ws_out_rx) = tokio::sync::mpsc::unbounded_channel::<Message>();

    // Task 1: Forward from internal channel to WebSocket sender
    let writer_task = tokio::spawn(async move {
        while let Some(msg) = ws_out_rx.recv().await {
            if sender.send(msg).await.is_err() {
                break;
            }
        }
    });

    // Task 2: Broadcast listener forwarding to ws_out_tx (GATED strictly by authentication)
    let ws_out_tx_broadcast = ws_out_tx.clone();
    let auth_flag_broadcast = auth_flag.clone();
    let broadcast_task = tokio::spawn(async move {
        while let Ok(server_msg) = broadcast_rx.recv().await {
            if !auth_flag_broadcast.load(Ordering::Relaxed) {
                continue;
            }
            if let Ok(json) = serde_json::to_string(&server_msg) {
                if ws_out_tx_broadcast.send(Message::Text(json)).is_err() {
                    break;
                }
            }
        }
    });

    // Task 3: Telemetry heartbeat (every 3s, GATED strictly by authentication)
    let ws_out_tx_heartbeat = ws_out_tx.clone();
    let state_telemetry = state.clone();
    let auth_flag_telem = auth_flag.clone();
    let telemetry_task = tokio::spawn(async move {
        let mut tick = interval(Duration::from_secs(3));
        loop {
            tick.tick().await;
            if !auth_flag_telem.load(Ordering::Relaxed) {
                continue;
            }
            let telem = state_telemetry.get_telemetry();
            let msg = WsServerMessage::TelemetryUpdate(telem);
            if let Ok(json) = serde_json::to_string(&msg) {
                if ws_out_tx_heartbeat.send(Message::Text(json)).is_err() {
                    break;
                }
            }
        }
    });

    // Task 4: Unauthenticated connection timeout (15s disconnect)
    let auth_flag_timeout = auth_flag.clone();
    let ws_out_tx_timeout = ws_out_tx.clone();
    let timeout_task = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_secs(15)).await;
        if !auth_flag_timeout.load(Ordering::Relaxed) {
            let _ = ws_out_tx_timeout.send(Message::Close(None));
        }
    });

    // Reader loop: handle incoming messages from mobile client
    let mut socket_failed_auths: u32 = 0;
    while let Some(Ok(msg)) = receiver.next().await {
        match msg {
            Message::Text(text) => {
                // Support both unit and empty-object payloads for emergency_stop / ping
                let parsed_msg = serde_json::from_str::<WsClientMessage>(&text).or_else(|e| {
                    if let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) {
                        match v.get("type").and_then(|t| t.as_str()) {
                            Some("emergency_stop") => Ok(WsClientMessage::EmergencyStop),
                            Some("ping") => Ok(WsClientMessage::Ping),
                            _ => Err(e),
                        }
                    } else {
                        Err(e)
                    }
                });

                if let Ok(client_msg) = parsed_msg {
                    match client_msg {
                        WsClientMessage::Auth { token } => {
                            match state_for_reader.auth().verify_ws_token(&client_ip, &token) {
                                Ok(()) => {
                                    socket_failed_auths = 0;
                                    let already_authed = is_authenticated;
                                    is_authenticated = true;
                                    auth_flag.store(true, Ordering::Relaxed);
                                    let resp = WsServerMessage::AuthResponse {
                                        success: true,
                                        message: "Access granted".to_string(),
                                    };
                                    let _ = ws_out_tx.send(Message::Text(serde_json::to_string(&resp).unwrap()));
                                    if !already_authed {
                                        let init = WsServerMessage::InitialState {
                                            task: state_for_reader.get_task_progress(),
                                            recent_steps: state_for_reader.get_recent_steps(),
                                            telemetry: state_for_reader.get_telemetry(),
                                            windows: ScreenCapturer::list_ide_windows(),
                                            projects: state_for_reader.get_project_chats(),
                                        };
                                        let _ = ws_out_tx.send(Message::Text(serde_json::to_string(&init).unwrap()));
                                    }
                                }
                                Err(err_msg) => {
                                    socket_failed_auths += 1;
                                    let is_locked = err_msg.to_lowercase().contains("locked out");
                                    let resp = WsServerMessage::AuthResponse {
                                        success: false,
                                        message: err_msg,
                                    };
                                    let _ = ws_out_tx.send(Message::Text(serde_json::to_string(&resp).unwrap()));
                                    if is_locked || socket_failed_auths >= 5 {
                                        let _ = ws_out_tx.send(Message::Close(None));
                                        break;
                                    }
                                }
                            }
                        }
                        WsClientMessage::Ping => {
                            let resp = WsServerMessage::Pong;
                            let _ = ws_out_tx.send(Message::Text(serde_json::to_string(&resp).unwrap()));
                        }
                        _ if !is_authenticated => {
                            let resp = WsServerMessage::AuthResponse {
                                success: false,
                                message: "Authentication required".to_string(),
                            };
                            let _ = ws_out_tx.send(Message::Text(serde_json::to_string(&resp).unwrap()));
                        }
                        WsClientMessage::SendPrompt {
                            message,
                            target_ide,
                            project_name,
                            conversation_id,
                            project_path,
                        } => {
                            let ide = target_ide.unwrap_or(IdeSource::Antigravity);
                            let cmd = crate::remote_action::RemotePromptCommand {
                                message,
                                target_ide: Some(ide),
                                action_mode: Some(crate::remote_action::RemoteActionMode::InjectWindow),
                                project_path,
                                command: None,
                                project_name,
                                conversation_id,
                            };
                            crate::remote_action::RemoteActionDispatcher::dispatch(cmd, &state_for_reader).await;
                        }
                        WsClientMessage::RequestSnapshot { window_id, quality } => {
                            let q = quality.unwrap_or(65);
                            let capture_res = match window_id {
                                Some(hwnd) if hwnd > 0 => ScreenCapturer::capture_window(hwnd, q),
                                _ => ScreenCapturer::capture_desktop(q),
                            };

                            if let Ok(jpeg) = capture_res {
                                let b64 = BASE64.encode(jpeg);
                                let frame_msg = WsServerMessage::ScreenFrame {
                                    format: "image/jpeg".to_string(),
                                    data_base64: b64,
                                    timestamp: Local::now().to_rfc3339(),
                                    width: 1280,
                                    height: 720,
                                };
                                let _ = ws_out_tx.send(Message::Text(serde_json::to_string(&frame_msg).unwrap()));
                            }
                        }
                        WsClientMessage::EmergencyStop => {
                            let win_res = crate::remote_action::RemoteActionDispatcher::trigger_emergency_stop();
                            let detail = match win_res {
                                Ok(w) => format!("Sent Esc + Ctrl+C to '{w}'"),
                                Err(e) => format!("Stop signal triggered ({e})"),
                            };
                            state_for_reader.send_alert("warning", "Emergency Stop Triggered", &detail);
                        }
                    }
                }
            }
            Message::Close(_) => break,
            _ => {}
        }
    }

    writer_task.abort();
    broadcast_task.abort();
    telemetry_task.abort();
    timeout_task.abort();
}
