//! EXBuddy MCP Server (Streamable HTTP + SSE) 与本地 WebSocket 双向中转枢纽（M5）。

pub mod mcp;
pub mod schema;
pub mod server;
pub mod ws_bus;

pub use schema::{
    BridgeCommand, HubEvent, HubSnapshot, OverlayFeedItem, PerfMetricView, ReplyRequestPayload,
    ReplyStagedPayload,
};
pub use server::{BridgeServerHandle, BridgeState};
