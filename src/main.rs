#![cfg_attr(all(target_os = "windows", not(debug_assertions)), windows_subsystem = "windows")]

mod app;
mod auto_sync;
mod combat_sim;
mod config;
mod economy;
mod harness;
mod kb;
mod llm;
mod meta_advisor;
mod quest_solver;
mod self_learner;
mod state;
#[cfg(test)]
mod tests;
mod vision;

use app::TftHarnessApp;
use cpui::{Appearance, Color, Locale, Options, Theme};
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

    let accent = Color::hex(0x0284c7);
    let options = Options::new("TFT Harness² — OP.GG大数据 + 第一性原理自进化参谋")
        .size(1200, 810)
        .min_size(880, 580)
        .centered()
        .appearance(Appearance::Dark)
        .locale(Locale::zh_cn())
        .themes(
            Theme::light().with_accent(accent),
            Theme::dark().with_accent(accent),
        );

    cpui::run(options, app_state)
}
