#![cfg_attr(all(target_os = "windows", not(debug_assertions)), windows_subsystem = "windows")]

mod app;
mod auto_sync;
mod combat_sim;
mod config;
mod economy;
mod harness;
mod kb;
mod llm;
mod matchmaking;
mod meta_advisor;
mod quest_solver;
mod self_learner;
mod sentinel;
mod state;
#[cfg(test)]
mod tests;
mod unit_compare;
mod vision;

use app::{TftHarnessApp, hextech_dark_theme, load_embedded_app_icon};
use cpui::{Appearance, Locale, Options};
use std::env;
use std::path::PathBuf;

fn resolve_base_dir() -> PathBuf {
    if let Ok(exe) = env::current_exe()
        && let Some(dir) = exe.parent()
    {
        if dir.join("data").exists() {
            return dir.to_path_buf();
        }
        if let Some(root) = dir.parent().and_then(|p| p.parent())
            && root.join("data").exists()
        {
            return root.to_path_buf();
        }
    }
    env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

fn main() -> Result<(), cpui::Error> {
    let base_dir = resolve_base_dir();
    let app_state = TftHarnessApp::new(base_dir);
    let dark = hextech_dark_theme();

    let mut options = Options::new("TFT Harness² — 云顶之弈实时动态决策参谋")
        .app_id("com.annabe1la.tft-harness-agent")
        .size(1160, 810)
        .min_size(900, 600)
        .decorations(false)
        .transparent(true)
        .centered()
        .appearance(Appearance::Dark)
        .locale(Locale::zh_cn())
        .themes(dark, dark);

    if let Some(icon) = load_embedded_app_icon() {
        options = options.icon(icon);
    }

    cpui::run(options, app_state)
}
