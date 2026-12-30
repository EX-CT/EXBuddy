//! 频道管理辅助：生成 Windows 凭据管理器键名。

/// 构造某个频道在 Windows 凭据管理器中的目标键名。
pub fn credential_target_key(channel_id: &str) -> String {
    format!("EXBuddy.ChannelPassword.{channel_id}")
}
