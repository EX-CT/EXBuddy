//! 方案 A：内置纯 Rust 单文件自动更新器（Cloudflare 镜像优先 + GitHub 回退 + SHA-256 强校验 + 原子换包重启）。

use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;
use std::time::{Duration, Instant};

use chrono::Local;
use exbuddy_core::{
    GITHUB_REPO_SLUG, ReleaseInfo, UpdateSettings, UpdateStatus, is_newer_version,
    normalize_mirror_base_url, parse_sha256sums,
};
use sha2::{Digest, Sha256};

fn now_hms() -> String {
    Local::now().format("%H:%M:%S").to_string()
}

fn build_agent() -> ureq::Agent {
    let cfg = ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(8)))
        .timeout_global(Some(Duration::from_secs(20)))
        .http_status_as_error(false)
        .build();
    cfg.into()
}

fn build_download_agent() -> ureq::Agent {
    let cfg = ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(10)))
        .timeout_global(Some(Duration::from_secs(300)))
        .http_status_as_error(false)
        .build();
    cfg.into()
}

fn sibling_with_suffix(exe_path: &Path, suffix: &str) -> PathBuf {
    let file_name = exe_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("exbuddy.exe");
    exe_path.with_file_name(format!("{file_name}{suffix}"))
}

/// 启动时静默清理上一次热替换遗留的 `.old` 与中断产生的 `.new` 文件。
pub fn cleanup_old_binary() {
    let Ok(exe_path) = std::env::current_exe() else {
        return;
    };
    let old_path = sibling_with_suffix(&exe_path, ".old");
    if old_path.exists()
        && fs::remove_file(&old_path).is_err()
    {
        thread::sleep(Duration::from_millis(250));
        let _ = fs::remove_file(&old_path);
    }
    let new_path = sibling_with_suffix(&exe_path, ".new");
    if new_path.exists() {
        let _ = fs::remove_file(&new_path);
    }
}

fn is_windows_exe_asset(name: &str) -> bool {
    name.starts_with("EXBuddy-v") && name.ends_with("-windows-x64.exe")
}

fn check_mirror(
    agent: &ureq::Agent,
    current_version: &str,
    base_url: &str,
) -> Result<UpdateStatus, String> {
    let url = format!("{base_url}/latest.json");
    let mut resp = agent
        .get(&url)
        .header("User-Agent", format!("EXBuddy/{current_version}"))
        .header("Accept", "application/json")
        .call()
        .map_err(|e| format!("镜像请求失败: {e}"))?;

    let status = resp.status().as_u16();
    if status != 200 {
        return Err(format!("镜像返回 HTTP {status}"));
    }
    let body = resp
        .body_mut()
        .read_to_string()
        .map_err(|e| format!("读取镜像响应失败: {e}"))?;
    let val: serde_json::Value =
        serde_json::from_str(&body).map_err(|e| format!("解析镜像 JSON 失败: {e}"))?;

    let checked_at = now_hms();
    if !val.get("has_release").and_then(|v| v.as_bool()).unwrap_or(false) {
        return Ok(UpdateStatus::NoReleaseYet {
            checked_at,
            source: "Cloudflare 镜像".to_owned(),
        });
    }

    let tag = val
        .get("tag")
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .to_owned();
    let version = val
        .get("version")
        .and_then(|v| v.as_str())
        .map(str::to_owned)
        .unwrap_or_else(|| tag.trim_start_matches('v').to_owned());
    let exe_name = val
        .get("exe_name")
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .to_owned();
    let exe_url = val
        .get("exe_url")
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .to_owned();
    let sha256sums_url = val
        .get("sha256sums_url")
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .to_owned();

    if tag.is_empty() || exe_name.is_empty() || exe_url.is_empty() || sha256sums_url.is_empty() {
        return Err("镜像返回的 Release 元数据不完整".to_owned());
    }

    if !is_newer_version(current_version, &version) {
        return Ok(UpdateStatus::UpToDate {
            checked_at,
            source: "Cloudflare 镜像".to_owned(),
        });
    }

    let release = ReleaseInfo {
        name: val
            .get("name")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or(&tag)
            .to_owned(),
        published_at: val
            .get("published_at")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_owned(),
        notes: val
            .get("notes")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_owned(),
        html_url: val
            .get("html_url")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_owned(),
        exe_size: val.get("exe_size").and_then(|v| v.as_u64()).unwrap_or(0),
        tag,
        version,
        exe_name,
        exe_url,
        sha256sums_url,
        source: "cloudflare-mirror".to_owned(),
    };

    Ok(UpdateStatus::Available {
        release: Box::new(release),
        checked_at,
    })
}

fn check_github(agent: &ureq::Agent, current_version: &str) -> Result<UpdateStatus, String> {
    let url = format!("https://api.github.com/repos/{GITHUB_REPO_SLUG}/releases/latest");
    let mut resp = agent
        .get(&url)
        .header("User-Agent", format!("EXBuddy/{current_version}"))
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .call()
        .map_err(|e| format!("GitHub 请求失败: {e}"))?;

    let status = resp.status().as_u16();
    let checked_at = now_hms();
    if status == 404 {
        return Ok(UpdateStatus::NoReleaseYet {
            checked_at,
            source: "GitHub 官方".to_owned(),
        });
    }
    if status != 200 {
        return Err(format!("GitHub API 返回 HTTP {status}"));
    }

    let body = resp
        .body_mut()
        .read_to_string()
        .map_err(|e| format!("读取 GitHub 响应失败: {e}"))?;
    let val: serde_json::Value =
        serde_json::from_str(&body).map_err(|e| format!("解析 GitHub JSON 失败: {e}"))?;

    let tag = val
        .get("tag_name")
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .to_owned();
    if tag.is_empty() {
        return Err("GitHub Release 缺少 tag_name".to_owned());
    }
    let version = tag.trim_start_matches('v').to_owned();

    let assets = val
        .get("assets")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let exe_asset = assets.iter().find(|a| {
        a.get("name")
            .and_then(|n| n.as_str())
            .is_some_and(is_windows_exe_asset)
    });
    let sums_asset = assets
        .iter()
        .find(|a| a.get("name").and_then(|n| n.as_str()) == Some("SHA256SUMS.txt"));

    let (Some(exe_a), Some(sums_a)) = (exe_asset, sums_asset) else {
        return Ok(UpdateStatus::NoReleaseYet {
            checked_at,
            source: "GitHub 官方".to_owned(),
        });
    };

    if !is_newer_version(current_version, &version) {
        return Ok(UpdateStatus::UpToDate {
            checked_at,
            source: "GitHub 官方".to_owned(),
        });
    }

    let exe_name = exe_a
        .get("name")
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .to_owned();
    let exe_url = exe_a
        .get("browser_download_url")
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .to_owned();
    let sha256sums_url = sums_a
        .get("browser_download_url")
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .to_owned();
    if exe_url.is_empty() || sha256sums_url.is_empty() {
        return Err("GitHub Release 资产链接不完整".to_owned());
    }

    let release = ReleaseInfo {
        name: val
            .get("name")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or(&tag)
            .to_owned(),
        published_at: val
            .get("published_at")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_owned(),
        notes: val
            .get("body")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .chars()
            .take(8000)
            .collect(),
        html_url: val
            .get("html_url")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_owned(),
        exe_size: exe_a.get("size").and_then(|v| v.as_u64()).unwrap_or(0),
        tag,
        version,
        exe_name,
        exe_url,
        sha256sums_url,
        source: "github".to_owned(),
    };

    Ok(UpdateStatus::Available {
        release: Box::new(release),
        checked_at,
    })
}

/// 检查更新：优先 Cloudflare 自定义域名镜像，失败时按配置自动回退 GitHub 官方 API。
pub fn check_for_updates(current_version: &str, settings: &UpdateSettings) -> UpdateStatus {
    let agent = build_agent();
    let mirror = normalize_mirror_base_url(&settings.mirror_base_url);
    let mut errors = Vec::new();

    if !mirror.is_empty() {
        match check_mirror(&agent, current_version, &mirror) {
            Ok(status) => return status,
            Err(err) => {
                tracing::warn!(error = %err, mirror = %mirror, "Cloudflare 镜像检查更新失败");
                errors.push(err);
            }
        }
    }

    if settings.fallback_to_github || mirror.is_empty() {
        match check_github(&agent, current_version) {
            Ok(status) => return status,
            Err(err) => {
                tracing::warn!(error = %err, "GitHub 官方更新检查失败");
                errors.push(err);
            }
        }
    }

    UpdateStatus::Error(if errors.is_empty() {
        "未配置可用更新源".to_owned()
    } else {
        errors.join("；")
    })
}

fn hex_encode_lower(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        use std::fmt::Write as _;
        let _ = write!(out, "{b:02x}");
    }
    out
}

/// 下载 `SHA256SUMS.txt` 与新单文件 `.exe.new`，流式写入并执行 SHA-256 强校验。
pub fn download_and_verify_update(
    release: &ReleaseInfo,
    mut on_progress: impl FnMut(u64, u64),
    on_verifying: impl FnOnce(),
) -> Result<PathBuf, String> {
    if release.exe_url.is_empty() || release.sha256sums_url.is_empty() {
        return Err("更新地址或校验文件地址为空".to_owned());
    }

    let agent = build_download_agent();
    let mut sums_resp = agent
        .get(&release.sha256sums_url)
        .header("User-Agent", format!("EXBuddy/{}", env!("CARGO_PKG_VERSION")))
        .call()
        .map_err(|e| format!("下载 SHA256SUMS.txt 失败: {e}"))?;
    if sums_resp.status().as_u16() != 200 {
        return Err(format!("下载 SHA256SUMS.txt 返回 HTTP {}", sums_resp.status().as_u16()));
    }
    let sums_text = sums_resp
        .body_mut()
        .read_to_string()
        .map_err(|e| format!("读取 SHA256SUMS.txt 失败: {e}"))?;
    let expected_hash = parse_sha256sums(&sums_text, &release.exe_name)
        .ok_or_else(|| format!("SHA256SUMS.txt 中未找到 {} 的有效摘要", release.exe_name))?;

    let current_exe = std::env::current_exe().map_err(|e| format!("定位当前程序路径失败: {e}"))?;
    let new_path = sibling_with_suffix(&current_exe, ".new");
    let _ = fs::remove_file(&new_path);

    let mut exe_resp = agent
        .get(&release.exe_url)
        .header("User-Agent", format!("EXBuddy/{}", env!("CARGO_PKG_VERSION")))
        .call()
        .map_err(|e| format!("下载新版本失败: {e}"))?;
    if exe_resp.status().as_u16() != 200 {
        return Err(format!("下载新版本返回 HTTP {}", exe_resp.status().as_u16()));
    }

    let header_len = exe_resp
        .headers()
        .get("content-length")
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(0);
    let total_bytes = if header_len > 0 { header_len } else { release.exe_size };

    let mut file = File::create(&new_path).map_err(|e| format!("创建临时文件失败: {e}"))?;
    let mut reader = exe_resp.body_mut().as_reader();
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    let mut downloaded: u64 = 0;
    let mut last_reported: u64 = 0;
    let mut last_emit = Instant::now();

    let copy_res: Result<(), String> = (|| {
        loop {
            let n = reader
                .read(&mut buf)
                .map_err(|e| format!("下载流读取中断: {e}"))?;
            if n == 0 {
                break;
            }
            file.write_all(&buf[..n])
                .map_err(|e| format!("写入新版本文件失败: {e}"))?;
            hasher.update(&buf[..n]);
            downloaded += n as u64;
            if downloaded.saturating_sub(last_reported) >= 128 * 1024
                || last_emit.elapsed() >= Duration::from_millis(120)
            {
                on_progress(downloaded, total_bytes);
                last_reported = downloaded;
                last_emit = Instant::now();
            }
        }
        on_progress(downloaded, total_bytes);
        file.flush().map_err(|e| format!("刷新文件缓冲失败: {e}"))?;
        Ok(())
    })();

    drop(file);
    if let Err(err) = copy_res {
        let _ = fs::remove_file(&new_path);
        return Err(err);
    }

    on_verifying();
    let actual_hash = hex_encode_lower(&hasher.finalize());
    if actual_hash != expected_hash {
        let _ = fs::remove_file(&new_path);
        return Err(format!(
            "SHA-256 校验失败，已删除损坏文件（预期 {}…，实际 {}…）",
            &expected_hash[..12],
            &actual_hash[..12]
        ));
    }

    Ok(new_path)
}

/// 同目录原子替换主程序，释放锁与端口后直接拉起新进程（零 cmd / PowerShell）。
pub fn swap_and_relaunch(new_exe_path: &Path, release_locks: impl FnOnce()) -> Result<(), String> {
    let current_exe = std::env::current_exe().map_err(|e| format!("定位当前程序失败: {e}"))?;
    let exe_dir = current_exe
        .parent()
        .ok_or_else(|| "无法确定程序所在目录".to_owned())?;
    let old_exe = sibling_with_suffix(&current_exe, ".old");

    if old_exe.exists() {
        let _ = fs::remove_file(&old_exe);
    }

    fs::rename(&current_exe, &old_exe)
        .map_err(|e| format!("重命名旧版本主程序失败: {e}"))?;

    if let Err(err) = fs::rename(new_exe_path, &current_exe) {
        let _ = fs::rename(&old_exe, &current_exe);
        return Err(format!("写入新版本主程序失败（已回滚旧版本）: {err}"));
    }

    release_locks();

    if let Err(err) = Command::new(&current_exe).current_dir(exe_dir).spawn() {
        tracing::error!(error = %err, path = %current_exe.display(), "启动新版本失败，尝试回滚");
        return Err(format!("新版本已就绪但自动重启失败，请手动启动: {err}"));
    }

    Ok(())
}
