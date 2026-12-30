//! EXBuddy 自动更新领域模型与纯校验辅助（无网络/Win32 依赖）。

use serde::{Deserialize, Serialize};

/// 默认 Cloudflare Worker + R2 加速更新镜像地址。
pub const DEFAULT_UPDATE_MIRROR_URL: &str = "https://update.exbuddy.exct.online";

/// GitHub 官方仓库标识。
pub const GITHUB_REPO_SLUG: &str = "EX-CT/EXBuddy";

/// GitHub 官方 Releases 页面 URL。
pub const GITHUB_RELEASES_PAGE: &str = "https://github.com/EX-CT/EXBuddy/releases";

/// 自动更新偏好设置（保存在 `GeneralSettings.update`）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct UpdateSettings {
    /// 启动后是否延迟静默检查更新。
    pub auto_check_on_startup: bool,
    /// Cloudflare 加速镜像基地址（留空则仅直连 GitHub）。
    pub mirror_base_url: String,
    /// 镜像不可用时是否自动回退到 GitHub 官方 API。
    pub fallback_to_github: bool,
}

impl Default for UpdateSettings {
    fn default() -> Self {
        Self {
            auto_check_on_startup: true,
            mirror_base_url: DEFAULT_UPDATE_MIRROR_URL.to_owned(),
            fallback_to_github: true,
        }
    }
}

/// 远端可下载版本元数据。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseInfo {
    /// Git tag（如 `v0.1.0`）。
    pub tag: String,
    /// 去掉前导 `v` 的版本号（如 `0.1.0`）。
    pub version: String,
    /// Release 标题。
    pub name: String,
    /// 发布时间 ISO-8601 字符串。
    pub published_at: String,
    /// 更新说明文本（Markdown 纯文本预览）。
    pub notes: String,
    /// GitHub Release 详情页 URL。
    pub html_url: String,
    /// Windows 单文件资产名（如 `EXBuddy-v0.1.0-windows-x64.exe`）。
    pub exe_name: String,
    /// 资产字节大小。
    pub exe_size: u64,
    /// 实际下载地址（优先 Cloudflare 镜像，回退 GitHub 官方）。
    pub exe_url: String,
    /// 配套 `SHA256SUMS.txt` 下载地址。
    pub sha256sums_url: String,
    /// 来源通道标识（`cloudflare-mirror` / `github`）。
    pub source: String,
}

/// 当前运行时更新状态机。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum UpdateStatus {
    /// 尚未检查。
    #[default]
    Idle,
    /// 正在检查远端版本。
    Checking,
    /// 当前已是最新版本。
    UpToDate {
        /// 检查时间（`HH:MM:SS`）。
        checked_at: String,
        /// 来源通道。
        source: String,
    },
    /// 远端尚未发布任何正式 Release。
    NoReleaseYet {
        /// 检查时间（`HH:MM:SS`）。
        checked_at: String,
        /// 来源通道。
        source: String,
    },
    /// 发现新版本可供下载更新。
    Available {
        /// 最新版本详情。
        release: Box<ReleaseInfo>,
        /// 检查时间（`HH:MM:SS`）。
        checked_at: String,
    },
    /// 正在流式下载新版本 `.exe.new`。
    Downloading {
        /// 目标 tag。
        tag: String,
        /// 已下载字节数。
        downloaded_bytes: u64,
        /// 总字节数（未知时为 0）。
        total_bytes: u64,
    },
    /// 正在计算并比对 SHA-256。
    Verifying {
        /// 目标 tag。
        tag: String,
    },
    /// 正在原子替换主程序并准备重启。
    Applying {
        /// 目标 tag。
        tag: String,
    },
    /// 更新检查或应用失败。
    Error(String),
}

impl UpdateStatus {
    /// 是否正处于不可重入的忙碌阶段。
    pub fn is_busy(&self) -> bool {
        matches!(
            self,
            Self::Checking | Self::Downloading { .. } | Self::Verifying { .. } | Self::Applying { .. }
        )
    }
}

/// 归一化镜像地址（去空白、去末尾 `/`）。
pub fn normalize_mirror_base_url(raw: &str) -> String {
    raw.trim().trim_end_matches('/').to_owned()
}

/// 解析简化语义化版本号（`major.minor.patch` + 可选 `-prerelease`）。
#[derive(Debug, Clone, PartialEq, Eq)]
struct ParsedSemver {
    major: u64,
    minor: u64,
    patch: u64,
    prerelease: Option<String>,
}

fn parse_semver(raw: &str) -> Option<ParsedSemver> {
    let trimmed = raw.trim();
    let no_v = trimmed
        .strip_prefix('v')
        .or_else(|| trimmed.strip_prefix('V'))
        .unwrap_or(trimmed);
    let no_build = no_v.split('+').next()?;
    let (core, prerelease) = match no_build.split_once('-') {
        Some((c, pre)) if !pre.is_empty() => (c, Some(pre.to_owned())),
        Some((c, _)) => (c, None),
        None => (no_build, None),
    };
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next()?.parse::<u64>().ok()?;
    let patch = parts.next()?.parse::<u64>().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some(ParsedSemver {
        major,
        minor,
        patch,
        prerelease,
    })
}

/// 比较候选版本是否严格高于当前版本（同核心号时正式版高于预发布版）。
pub fn is_newer_version(current: &str, candidate: &str) -> bool {
    let (Some(cur), Some(cand)) = (parse_semver(current), parse_semver(candidate)) else {
        return false;
    };
    match (cand.major, cand.minor, cand.patch).cmp(&(cur.major, cur.minor, cur.patch)) {
        std::cmp::Ordering::Greater => true,
        std::cmp::Ordering::Less => false,
        std::cmp::Ordering::Equal => match (&cur.prerelease, &cand.prerelease) {
            (Some(_), None) => true,
            (None, Some(_)) => false,
            (None, None) => false,
            (Some(a), Some(b)) => b > a,
        },
    }
}

/// 从 `SHA256SUMS.txt` 内容中提取目标文件对应的 64 位小写 SHA-256 十六进制摘要。
pub fn parse_sha256sums(content: &str, target_filename: &str) -> Option<String> {
    let target = target_filename.trim();
    if target.is_empty() {
        return None;
    }
    for raw_line in content.lines() {
        let line = raw_line.trim().trim_start_matches('\u{feff}');
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut iter = line.splitn(2, |c: char| c.is_ascii_whitespace());
        let Some(hash_raw) = iter.next() else {
            continue;
        };
        let Some(name_raw) = iter.next() else {
            continue;
        };
        let hash = hash_raw.trim().to_ascii_lowercase();
        let name = name_raw.trim().trim_start_matches('*');
        if name == target
            && hash.len() == 64
            && hash.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Some(hash);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semver_comparison_handles_stable_and_prerelease() {
        assert!(is_newer_version("0.1.0", "0.1.1"));
        assert!(is_newer_version("v0.1.0", "v0.2.0"));
        assert!(is_newer_version("0.1.0", "1.0.0"));
        assert!(is_newer_version("0.1.0-alpha.1", "0.1.0"));
        assert!(is_newer_version("0.1.0-alpha.1", "0.1.0-beta.1"));
        assert!(!is_newer_version("0.1.0", "0.1.0"));
        assert!(!is_newer_version("0.1.0", "v0.1.0"));
        assert!(!is_newer_version("0.2.0", "0.1.9"));
        assert!(!is_newer_version("0.1.0", "0.1.0-rc.1"));
        assert!(!is_newer_version("0.1.0", "invalid"));
    }

    #[test]
    fn parse_sha256sums_supports_plain_and_binary_marker_and_bom() {
        let digest = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
        let upper = digest.to_ascii_uppercase();
        let sample = format!(
            "\u{feff}# comment\n{upper}  EXBuddy-v0.1.0-windows-x64.exe\n{digest} *other.exe\n"
        );
        assert_eq!(
            parse_sha256sums(&sample, "EXBuddy-v0.1.0-windows-x64.exe").as_deref(),
            Some(digest)
        );
        assert_eq!(parse_sha256sums(&sample, "other.exe").as_deref(), Some(digest));
        assert_eq!(parse_sha256sums(&sample, "missing.exe"), None);
    }

    #[test]
    fn parse_sha256sums_rejects_short_or_non_hex_hashes() {
        let bad = "zzzz56789abcdef0123456789abcdef0123456789abcdef0123456789abcdef  a.exe\n1234  b.exe\n";
        assert_eq!(parse_sha256sums(bad, "a.exe"), None);
        assert_eq!(parse_sha256sums(bad, "b.exe"), None);
    }

    #[test]
    fn normalize_mirror_base_url_trims_slashes_and_whitespace() {
        assert_eq!(
            normalize_mirror_base_url("  https://update.exbuddy.exct.online///  "),
            "https://update.exbuddy.exct.online"
        );
    }
}
