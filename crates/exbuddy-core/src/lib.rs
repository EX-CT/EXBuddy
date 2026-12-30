//! EXBuddy 纯领域核心库（不依赖 Win32 与 UI 框架）。

pub mod config;
pub mod config_store;
pub mod diagnostics;
pub mod hotkeys;
pub mod layout;
pub mod paths;
pub mod slot_binder;
pub mod updater;

pub use config::{
    AccountSlot, AppConfig, CURRENT_SCHEMA_VERSION, ChannelEntry, CycleGroup, DpsOverlaySettings,
    EveAccountProfile, GeneralHotkeys, GeneralSettings, PixelRect, Preset, ThemePreference,
    ThumbnailDpsMode, UtilitySlot, UtilityWidgetKind,
};
pub use config_store::{ConfigError, ConfigStore, LoadStatus};
pub use diagnostics::{
    CheckSeverity, EnvironmentReport, EveServerSettingsDir, LogFolderStatus, MonitorInfo,
    RunningEveClient,
};
pub use hotkeys::{HotkeyScope, HotkeySpec, HotkeyTrigger, next_cycle_slot};
pub use layout::{
    AlignMode, SnapGuide, align_slots, align_slots_with_utility, clamp_rect_to_monitors,
    rescue_all_slots_to_primary, rescue_all_with_utility, snap_rect, sync_resize_slots,
    sync_resize_slots_with_utility,
};
pub use paths::DataPaths;
pub use slot_binder::{SlotAssignment, SlotBinder};
pub use updater::{
    DEFAULT_UPDATE_MIRROR_URL, GITHUB_RELEASES_PAGE, GITHUB_REPO_SLUG, ReleaseInfo, UpdateSettings,
    UpdateStatus, is_newer_version, normalize_mirror_base_url, parse_sha256sums,
};
