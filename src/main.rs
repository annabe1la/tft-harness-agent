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
mod pi_agent;
mod quest_solver;
mod self_learner;
mod sentinel;
mod state;
#[cfg(test)]
mod tests;
mod ui_overlay;
mod ui_tabs;
mod unit_compare;
mod video_replay;
mod vision;

use app::{TftHarnessApp, hextech_dark_theme, load_embedded_app_icon};
use config::AppConfig;
use cpui::{Appearance, Locale, Options};
use kb::KnowledgeBase;
use self_learner::SelfLearner;
use std::env;
use std::path::PathBuf;
use video_replay::VideoReplayHarness;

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

fn enable_windows_per_monitor_dpi_v2() {
    #[cfg(target_os = "windows")]
    unsafe {
        use windows::Win32::UI::HiDpi::{
            DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
        };
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
}

fn main() -> Result<(), cpui::Error> {
    enable_windows_per_monitor_dpi_v2();
    let base_dir = resolve_base_dir();
    let args: Vec<String> = env::args().collect();
    if let Some(pos) = args.iter().position(|a| a == "--replay")
        && let Some(target_path) = args.get(pos + 1)
    {
        let fps = args
            .iter()
            .position(|a| a == "--fps")
            .and_then(|i| args.get(i + 1))
            .and_then(|s| s.parse::<f32>().ok())
            .unwrap_or(0.5);
        KnowledgeBase::ensure_season_vault(&base_dir);
        let cfg = AppConfig::load(&base_dir);
        let kb = KnowledgeBase::load_season(&base_dir, &cfg.active_season_id);
        let mut learner = SelfLearner::load_for_season(&base_dir, &kb.season_id);
        match VideoReplayHarness::run_from_path(
            &base_dir,
            &kb,
            &mut learner,
            &PathBuf::from(target_path),
            fps,
        ) {
            Ok(report) => {
                println!("{}", report.summary_line);
                println!(
                    "{}",
                    serde_json::to_string_pretty(&report).unwrap_or_default()
                );
                return Ok(());
            }
            Err(e) => {
                eprintln!("回放执行失败: {e}");
                std::process::exit(1);
            }
        }
    }

    let app_state = TftHarnessApp::new(base_dir);
    let dark = hextech_dark_theme();

    let mut options = Options::new("TFT Harness² — 云顶之弈实时动态决策参谋")
        .app_id("com.annabe1la.tft-harness-agent")
        .size(1240, 820)
        .min_size(960, 620)
        .decorations(false)
        .centered()
        .appearance(Appearance::Dark)
        .locale(Locale::zh_cn())
        .themes(dark, dark);

    if let Some(icon) = load_embedded_app_icon() {
        options = options.icon(icon);
    }

    cpui::run(options, app_state)
}
