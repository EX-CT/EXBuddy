//! 通用命令行 `.dat` 布局与画质应用示例：
//! `cargo run -p exbuddy-settings --example apply_layout -- <spec.json>`

use std::fs;
use std::path::PathBuf;

use exbuddy_settings::{
    SyncModule, WindowPatchSpec, enable_full_graphics, patch_eve_char_layout, selective_sync_dat,
};
use serde::Deserialize;

#[derive(Deserialize)]
struct Spec {
    backup_root: PathBuf,
    #[serde(default)]
    char_targets: Vec<PathBuf>,
    #[serde(default)]
    windows: Vec<WindowPatchSpec>,
    #[serde(default)]
    stack_public_chats: bool,
    #[serde(default)]
    full_graphics_targets: Vec<PathBuf>,
    #[serde(default)]
    overview_source: Option<PathBuf>,
    #[serde(default)]
    overview_targets: Vec<PathBuf>,
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 2 {
        eprintln!("Usage: apply_layout <spec.json>");
        std::process::exit(2);
    }
    let raw = fs::read_to_string(&args[1]).expect("read spec json");
    let spec: Spec = serde_json::from_str(&raw).expect("parse spec json");

    if !spec.char_targets.is_empty() {
        let rep = patch_eve_char_layout(
            &spec.char_targets,
            &spec.windows,
            spec.stack_public_chats,
            &spec.backup_root,
            false,
        )
        .expect("patch_eve_char_layout");
        println!(
            "CHAR_LAYOUT updated={} backup={} skipped={:?}",
            rep.updated_count, rep.backup_name, rep.skipped
        );
    }

    if !spec.full_graphics_targets.is_empty() {
        let rep = enable_full_graphics(&spec.full_graphics_targets, &spec.backup_root, false)
            .expect("enable_full_graphics");
        println!(
            "FULL_GFX updated={} backup={} skipped={:?}",
            rep.updated_count, rep.backup_name, rep.skipped
        );
    }

    if let Some(src) = &spec.overview_source
        && !spec.overview_targets.is_empty()
    {
        let rep = selective_sync_dat(
            src,
            &spec.overview_targets,
            &[SyncModule::Overview],
            &spec.backup_root,
            false,
        )
        .expect("selective_sync_dat overview");
        println!(
            "OVERVIEW_SYNC updated={} backup={} skipped={:?}",
            rep.updated_count, rep.backup_name, rep.skipped
        );
    }
}
