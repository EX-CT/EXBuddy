//! 本地 WebSocket 双向实时事件总线（`GET /ws?token=...`）。

use std::sync::Arc;
use std::sync::atomic::Ordering;

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use futures_util::{SinkExt, StreamExt};
use serde::Deserialize;
use serde_json::Value;
use uuid::Uuid;

use crate::schema::{BridgeCommand, OverlayFeedItem, ReplyStagedPayload};
use crate::server::BridgeState;

/// WebSocket 连接查询参数。
#[derive(Debug, Deserialize)]
pub struct WsAuthQuery {
    /// 可选访问令牌。
    pub token: Option<String>,
}

/// Axum WebSocket 升级入口。
pub async fn handle_ws(
    State(state): State<Arc<BridgeState>>,
    Query(query): Query<WsAuthQuery>,
    headers: HeaderMap,
    ws: WebSocketUpgrade,
) -> impl IntoResponse {
    if !state.token.is_empty() {
        let query_ok = query.token.as_deref() == Some(state.token.as_str());
        let header_ok = headers
            .get("authorization")
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.strip_prefix("Bearer "))
            .is_some_and(|tok| tok.trim() == state.token);
        if !query_ok && !header_ok {
            return StatusCode::UNAUTHORIZED.into_response();
        }
    }
    ws.on_upgrade(move |socket| serve_socket(state, socket))
}

async fn serve_socket(state: Arc<BridgeState>, socket: WebSocket) {
    state.ws_clients.fetch_add(1, Ordering::Relaxed);
    let (mut sender, mut receiver) = socket.split();
    let mut rx = state.events_tx.subscribe();

    let send_task = tokio::spawn(async move {
        while let Ok(event) = rx.recv().await {
            if let Ok(text) = serde_json::to_string(&event)
                && sender.send(Message::Text(text.into())).await.is_err()
            {
                break;
            }
        }
    });

    while let Some(Ok(msg)) = receiver.next().await {
        let Message::Text(text) = msg else {
            continue;
        };
        let Ok(val) = serde_json::from_str::<Value>(&text) else {
            continue;
        };
        dispatch_ws_inbound(&state, &val);
    }

    send_task.abort();
    state.ws_clients.fetch_sub(1, Ordering::Relaxed);
}

fn dispatch_ws_inbound(state: &Arc<BridgeState>, val: &Value) {
    let kind = val.get("type").and_then(|v| v.as_str()).unwrap_or("");
    let data = val.get("data").unwrap_or(val);
    match kind {
        "push_overlay_item" => {
            if let Some(original_text) = data.get("original_text").and_then(|v| v.as_str()) {
                let item = OverlayFeedItem {
                    id: Uuid::new_v4().to_string(),
                    timestamp: chrono::Local::now().format("%H:%M:%S").to_string(),
                    channel: data
                        .get("channel")
                        .and_then(|v| v.as_str())
                        .unwrap_or("Agent")
                        .to_owned(),
                    source_agent: data
                        .get("source_agent")
                        .and_then(|v| v.as_str())
                        .unwrap_or("WebSocket")
                        .to_owned(),
                    speaker: data
                        .get("speaker")
                        .and_then(|v| v.as_str())
                        .unwrap_or("Agent")
                        .to_owned(),
                    original_text: original_text.to_owned(),
                    translated_text: data
                        .get("translated_text")
                        .and_then(|v| v.as_str())
                        .map(str::to_owned),
                    level: data
                        .get("level")
                        .and_then(|v| v.as_str())
                        .unwrap_or("info")
                        .to_owned(),
                    link_url: data
                        .get("link_url")
                        .and_then(|v| v.as_str())
                        .map(str::to_owned),
                };
                let _ = state.cmd_tx.send(BridgeCommand::PushOverlayItem(item));
            }
        }
        "trigger_thumbnail_alert" => {
            if let Some(target) = data.get("target").and_then(|v| v.as_str()) {
                let _ = state.cmd_tx.send(BridgeCommand::TriggerThumbnailAlert {
                    target: target.to_owned(),
                    color: data
                        .get("color")
                        .and_then(|v| v.as_str())
                        .unwrap_or("#d9a640")
                        .to_owned(),
                    duration_secs: data
                        .get("duration_secs")
                        .and_then(|v| v.as_f64())
                        .unwrap_or(3.0) as f32,
                });
            }
        }
        "stage_reply_clipboard" => {
            if let Some(translated_text) = data.get("translated_text").and_then(|v| v.as_str()) {
                let _ = state.cmd_tx.send(BridgeCommand::StageReply(ReplyStagedPayload {
                    request_id: data
                        .get("request_id")
                        .and_then(|v| v.as_str())
                        .map(str::to_owned),
                    translated_text: translated_text.to_owned(),
                    back_check_text: data
                        .get("back_check_text")
                        .and_then(|v| v.as_str())
                        .map(str::to_owned),
                    channel: data
                        .get("channel")
                        .and_then(|v| v.as_str())
                        .unwrap_or("回复")
                        .to_owned(),
                    auto_copy: data
                        .get("auto_copy")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(true),
                    return_to_game: data
                        .get("return_to_game")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false),
                }));
            }
        }
        "switch_client" => {
            let allowed = state
                .snapshot
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .allow_switch_window;
            if allowed && let Some(target) = data.get("target").and_then(|v| v.as_str()) {
                let _ = state.cmd_tx.send(BridgeCommand::SwitchClient {
                    target: target.to_owned(),
                });
            }
        }
        _ => {}
    }
}
