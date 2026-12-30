//! EVE 目录解析与完整环境自检报告采集。

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use chrono::{DateTime, Local};
use exbuddy_core::{DataPaths, EnvironmentReport, EveServerSettingsDir, LogFolderStatus};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::UI::Shell::{
    FOLDERID_Documents, FOLDERID_LocalAppData, KF_FLAG_DEFAULT, SHGetKnownFolderPath,
};

fn known_folder(folder_id: &windows::core::GUID) -> Option<PathBuf> {
    let ptr = unsafe { SHGetKnownFolderPath(folder_id, KF_FLAG_DEFAULT, None) }.ok()?;
    let result = unsafe { ptr.to_string() }.ok().map(PathBuf::from);
    unsafe {
        CoTaskMemFree(Some(ptr.0.cast()));
    }
    result
}

/// 解析 Windows 文档目录。
pub fn documents_dir() -> PathBuf {
    known_folder(&FOLDERID_Documents)
        .or_else(|| std::env::var_os("USERPROFILE").map(|p| PathBuf::from(p).join("Documents")))
        .unwrap_or_else(|| PathBuf::from("Documents"))
}

/// 解析 Windows LocalAppData 目录。
pub fn local_app_data_dir() -> PathBuf {
    known_folder(&FOLDERID_LocalAppData)
        .or_else(|| std::env::var_os("LOCALAPPDATA").map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from("."))
}

fn inspect_folder(path: PathBuf) -> LogFolderStatus {
    if !path.is_dir() {
        return LogFolderStatus {
            path,
            exists: false,
            file_count: 0,
            latest_modified_text: None,
            recently_active: false,
        };
    }

    let mut file_count = 0usize;
    let mut latest: Option<SystemTime> = None;
    if let Ok(entries) = fs::read_dir(&path) {
        for entry in entries.flatten() {
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if meta.is_file() {
                file_count += 1;
                if let Ok(modified) = meta.modified()
                    && latest.is_none_or(|prev| modified > prev)
                {
                    latest = Some(modified);
                }
            }
        }
    }

    let recently_active = latest
        .and_then(|t| SystemTime::now().duration_since(t).ok())
        .is_some_and(|age| age <= Duration::from_secs(24 * 3600));
    let latest_modified_text = latest.map(|t| {
        let dt: DateTime<Local> = t.into();
        dt.format("%Y-%m-%d %H:%M:%S").to_string()
    });

    LogFolderStatus {
        path,
        exists: true,
        file_count,
        latest_modified_text,
        recently_active,
    }
}

fn scan_eve_settings(root: &Path) -> Vec<EveServerSettingsDir> {
    if !root.is_dir() {
        return Vec::new();
    }
    let Ok(entries) = fs::read_dir(root) else {
        return Vec::new();
    };
    let mut servers = Vec::new();
    for entry in entries.flatten() {
        let server_path = entry.path();
        if !server_path.is_dir() {
            continue;
        }
        let server_name = entry.file_name().to_string_lossy().into_owned();
        let Ok(sub_entries) = fs::read_dir(&server_path) else {
            continue;
        };
        let mut profile_folders = Vec::new();
        let mut user_dat_count = 0usize;
        let mut char_dat_count = 0usize;
        for sub in sub_entries.flatten() {
            let sub_path = sub.path();
            if !sub_path.is_dir() {
                continue;
            }
            let sub_name = sub.file_name().to_string_lossy().into_owned();
            if !sub_name.to_ascii_lowercase().starts_with("settings_") {
                continue;
            }
            profile_folders.push(sub_name);
            if let Ok(files) = fs::read_dir(&sub_path) {
                for f in files.flatten() {
                    let fname = f.file_name().to_string_lossy().to_ascii_lowercase();
                    if fname.starts_with("core_user_") && fname.ends_with(".dat") {
                        user_dat_count += 1;
                    } else if fname.starts_with("core_char_") && fname.ends_with(".dat") {
                        char_dat_count += 1;
                    }
                }
            }
        }
        profile_folders.sort();
        if !profile_folders.is_empty() {
            servers.push(EveServerSettingsDir {
                server_name,
                path: server_path,
                profile_folders,
                user_dat_count,
                char_dat_count,
            });
        }
    }
    servers.sort_by(|a, b| a.server_name.cmp(&b.server_name));
    servers
}

/// 采集一份完整的本地环境自检报告（全部只读，仅对 EXBuddy 数据目录做临时写入探测）。
pub fn collect_environment_report(data_paths: &DataPaths) -> EnvironmentReport {
    let checked_at = Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
    let self_elevated = crate::process::is_current_process_elevated();
    let running_clients = crate::process::discover_eve_clients();
    let monitors = crate::screens::enumerate_monitors();
    let has_mixed_dpi = crate::screens::has_mixed_dpi(&monitors);

    let eve_documents_dir = documents_dir().join("EVE");
    let logs_root = eve_documents_dir.join("logs");
    let gamelogs = inspect_folder(logs_root.join("Gamelogs"));
    let chatlogs = inspect_folder(logs_root.join("Chatlogs"));
    let overview_dir = inspect_folder(eve_documents_dir.join("Overview"));

    let eve_settings_root = local_app_data_dir().join("CCP").join("EVE");
    let eve_settings_exists = eve_settings_root.is_dir();
    let eve_server_dirs = scan_eve_settings(&eve_settings_root);

    let unified_data_root = data_paths.root().to_path_buf();
    let unified_data_writable = data_paths.check_writable();

    EnvironmentReport {
        checked_at,
        self_elevated,
        running_clients,
        monitors,
        has_mixed_dpi,
        eve_documents_dir,
        gamelogs,
        chatlogs,
        overview_dir,
        eve_settings_root,
        eve_settings_exists,
        eve_server_dirs,
        unified_data_root,
        unified_data_writable,
    }
}
