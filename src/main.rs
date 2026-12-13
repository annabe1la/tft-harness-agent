#![cfg_attr(all(target_os = "windows", not(debug_assertions)), windows_subsystem = "windows")]

mod app;
mod combat_sim;
mod config;
mod economy;
mod harness;
mod kb;
mod llm;
mod quest_solver;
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
        // cargo run target/release/ 或 target/debug/ 向上回溯两级找项目根目录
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
    let options = Options::new("TFT Harness² — 第一性原理战局与追三参谋")
        .size(1180, 800)
        .min_size(860, 580)
        .centered()
        .appearance(Appearance::Dark)
        .locale(Locale::zh_cn())
        .themes(
            Theme::light().with_accent(accent),
            Theme::dark().with_accent(accent),
        );

    cpui::run(options, app_state)
}
