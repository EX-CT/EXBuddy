//! EXBuddy EVE Settings Manager 与频道管家（M3）。
//!
//! 职责：
//! - 深度扫描欧服（Tranquility）/ 国服（Serenity）/ 测试服 `core_user_*.dat` 与 `core_char_*.dat`。
//! - 通过公开 ESI `universe/names` 识别角色 ID 对应的真实角色名并本地缓存。
//! - 写入前强制进程安全锁、自动时间戳快照备份与一键回滚。
//! - 全量克隆 + 基于 `blue-marshal` 的按模块精细同步 & 副号土豆画质预设。
//! - 用户自有总览 YAML 管理与频道清单管理。

pub mod backup;
pub mod channels;
pub mod esi;
pub mod groups_catalog;
pub mod inspect;
pub mod overview;
pub mod prefs_ini;
pub mod public_yaml;
pub mod scanner;
pub mod shortcuts;
pub mod studio;
pub mod sync;

pub use backup::{BackupSnapshot, create_snapshot, list_snapshots, restore_snapshot};
pub use channels::credential_target_key;
pub use esi::{CharNameCache, resolve_character_names};
pub use groups_catalog::{
    CORE_CATEGORIES, EveCategoryEntry, EveGroupEntry, EveGroupsCache, OVERVIEW_COLUMNS,
    audit_preset_missing_in_category, overview_column_label, overview_state_label,
    sync_groups_from_esi,
};
pub use inspect::{EveDatInspection, EveWindowLayoutItem, decode_dat_json, inspect_eve_dat};
pub use overview::{OverviewFile, backup_overview, list_overview_files};
pub use prefs_ini::{
    EvePrefsConfig, KNOWN_EVE_LANGUAGES, detect_eve_launcher_language, load_prefs_ini,
    normalize_language_id, parse_prefs_ini_content, save_prefs_ini, update_prefs_ini_content,
};
pub use public_yaml::{
    EvePublicConfig, load_public_yaml, parse_public_yaml_content, save_public_yaml,
    update_public_yaml_content,
};
pub use scanner::{
    DatFileEntry, DatKind, EveProfileDir, EveServerCatalog, infer_account_character_links,
    scan_eve_settings,
};
pub use shortcuts::{
    EVE_SHORTCUT_CATALOG, EveShortcutDef, SHORTCUT_CATEGORIES, build_vk_tuple,
    detect_shortcut_conflicts, eve_cmd_label_zh, key_name_to_vk, vk_code_to_name,
    vk_tuple_to_label,
};
pub use studio::{
    EveProfileMeta, EveStudioDocument, FloatingMessageConfig, KNOWN_SUPPRESS_KEYS,
    LogicalRectEntry, OverviewPresetModel, OverviewTabModel, SimSceneMode, SimWindow,
    SimWindowTier, SimWindowVisibility, StudioApplyOptions, StudioApplyReport, StudioCollision,
    UserSettingsModel, apply_studio_document, delete_eve_profile, detect_studio_collisions,
    list_eve_profiles, load_eve_profile, load_studio_document, load_studio_preset_snapshot,
    overview_window_id, parse_extra_overview_index, save_eve_profile, save_studio_preset_snapshot,
    suppress_label_zh,
};
pub use sync::{
    SyncModule, SyncReport, WindowPatchSpec, apply_potato_graphics, clone_dat_files,
    enable_full_graphics, patch_eve_char_layout, selective_sync_dat,
};
