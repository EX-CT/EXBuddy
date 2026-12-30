//! 独立 Tokio 线程上的 MCP / WebSocket HTTP 服务生命周期管理。

use std::net::SocketAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, RwLock};
use std::thread::{self, JoinHandle};

use axum::extract::State;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::json;
use tokio::sync::{broadcast, oneshot};

use crate::mcp::handle_mcp_post;
use crate::schema::{BridgeCommand, HubEvent, HubSnapshot};
use crate::ws_bus::handle_ws;

/// HTTP / WebSocket 服务共享状态。
pub struct BridgeState {
    /// Bearer 访问令牌。
    pub token: String,
    /// 最新只读快照。
    pub snapshot: Arc<RwLock<HubSnapshot>>,
    /// 向主协调器投递的反向指令通道。
    pub cmd_tx: Sender<BridgeCommand>,
    /// 向 WebSocket 订阅者广播的实时事件通道。
    pub events_tx: broadcast::Sender<HubEvent>,
    /// 当前连接的 WebSocket 客户端数量。
    pub ws_clients: AtomicUsize,
}

/// 运行中的 MCP / WebSocket 服务句柄。
pub struct BridgeServerHandle {
    /// 实际绑定的本地地址（例如 `127.0.0.1:17390`）。
    pub local_addr: SocketAddr,
    /// 共享状态引用。
    pub state: Arc<BridgeState>,
    shutdown_tx: Option<oneshot::Sender<()>>,
    join: Option<JoinHandle<()>>,
}

async fn health_handler(State(state): State<Arc<BridgeState>>) -> Json<serde_json::Value> {
    Json(json!({
        "ok": true,
        "service": "exbuddy-bridge",
        "version": env!("CARGO_PKG_VERSION"),
        "ws_clients": state.ws_clients.load(Ordering::Relaxed)
    }))
}

impl BridgeServerHandle {
    /// 在独立 Tokio 运行时线程上启动本地服务（仅绑定 `127.0.0.1`）。
    pub fn start(
        port: u16,
        token: String,
        snapshot: Arc<RwLock<HubSnapshot>>,
        cmd_tx: Sender<BridgeCommand>,
    ) -> Result<Self, String> {
        let (events_tx, _) = broadcast::channel(256);
        let state = Arc::new(BridgeState {
            token,
            snapshot,
            cmd_tx,
            events_tx,
            ws_clients: AtomicUsize::new(0),
        });
        let state_for_srv = Arc::clone(&state);
        let (shutdown_tx, shutdown_rx) = oneshot::channel::<()>();
        let (ready_tx, ready_rx) = std::sync::mpsc::channel::<Result<SocketAddr, String>>();

        let join = thread::Builder::new()
            .name("exbuddy-bridge".to_owned())
            .spawn(move || {
                let Ok(rt) = tokio::runtime::Builder::new_multi_thread()
                    .worker_threads(2)
                    .enable_all()
                    .build()
                else {
                    let _ = ready_tx.send(Err("创建 Tokio 运行时失败".to_owned()));
                    return;
                };
                rt.block_on(async move {
                    let addr = SocketAddr::from(([127, 0, 0, 1], port));
                    let listener = match tokio::net::TcpListener::bind(addr).await {
                        Ok(l) => l,
                        Err(e) => {
                            let _ = ready_tx.send(Err(format!("绑定 {addr} 失败: {e}")));
                            return;
                        }
                    };
                    let bound = match listener.local_addr() {
                        Ok(a) => a,
                        Err(e) => {
                            let _ = ready_tx.send(Err(e.to_string()));
                            return;
                        }
                    };
                    let app = Router::new()
                        .route("/health", get(health_handler))
                        .route("/mcp", post(handle_mcp_post))
                        .route("/ws", get(handle_ws))
                        .with_state(state_for_srv);

                    let _ = ready_tx.send(Ok(bound));
                    let _ = axum::serve(listener, app)
                        .with_graceful_shutdown(async {
                            let _ = shutdown_rx.await;
                        })
                        .await;
                });
            })
            .map_err(|e| format!("启动桥接线程失败: {e}"))?;

        let local_addr = ready_rx
            .recv()
            .map_err(|_| "桥接服务线程提前退出".to_owned())??;

        Ok(Self {
            local_addr,
            state,
            shutdown_tx: Some(shutdown_tx),
            join: Some(join),
        })
    }

    /// 广播一条实时事件给所有已连接的 WebSocket 客户端。
    pub fn broadcast(&self, event: HubEvent) {
        let _ = self.state.events_tx.send(event);
    }

    /// 当前在线 WebSocket 客户端数。
    pub fn ws_client_count(&self) -> usize {
        self.state.ws_clients.load(Ordering::Relaxed)
    }
}

impl Drop for BridgeServerHandle {
    fn drop(&mut self) {
        if let Some(tx) = self.shutdown_tx.take() {
            let _ = tx.send(());
        }
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpStream;

    fn http_post_json(addr: SocketAddr, path: &str, token: &str, body: &str) -> String {
        let mut stream = TcpStream::connect(addr).expect("connect");
        let req = format!(
            "POST {path} HTTP/1.1\r\nHost: {addr}\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        stream.write_all(req.as_bytes()).unwrap();
        let mut resp = String::new();
        stream.read_to_string(&mut resp).unwrap();
        resp
    }

    #[test]
    fn mcp_endpoint_enforces_token_and_write_guard() {
        let snap = Arc::new(RwLock::new(HubSnapshot {
            allow_write_settings: false,
            allow_switch_window: true,
            ..Default::default()
        }));
        let (cmd_tx, cmd_rx) = std::sync::mpsc::channel();
        let srv = BridgeServerHandle::start(0, "secret-tok".to_owned(), snap, cmd_tx)
            .expect("start ephemeral bridge");

        let init = http_post_json(
            srv.local_addr,
            "/mcp",
            "secret-tok",
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize"}"#,
        );
        assert!(init.contains("200 OK"));
        assert!(init.contains("exbuddy-mcp"));

        let unauth = http_post_json(
            srv.local_addr,
            "/mcp",
            "wrong",
            r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#,
        );
        assert!(unauth.contains("401 Unauthorized"));

        let denied = http_post_json(
            srv.local_addr,
            "/mcp",
            "secret-tok",
            r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"upsert_linked_preset","arguments":{"preset":{}}}}"#,
        );
        assert!(denied.contains("isError\":true") || denied.contains("Denied"));

        let push = http_post_json(
            srv.local_addr,
            "/mcp",
            "secret-tok",
            r#"{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"push_overlay_item","arguments":{"original_text":"hello","translated_text":"你好"}}}"#,
        );
        assert!(push.contains("pushed"));
        assert!(matches!(
            cmd_rx.try_recv().expect("overlay cmd"),
            BridgeCommand::PushOverlayItem(_)
        ));
    }
}
