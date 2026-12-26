use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LlmConfig {
    pub base_url: String,
    pub api_key: String,
    pub model: String,
    #[serde(default)]
    pub vision_enabled: bool,
    #[serde(default = "default_timeout")]
    pub timeout_seconds: u64,
    #[serde(default = "default_temp")]
    pub temperature: f32,
}

fn default_timeout() -> u64 {
    28
}
fn default_temp() -> f32 {
    0.2
}

impl Default for LlmConfig {
    fn default() -> Self {
        Self {
            base_url: "https://api.openai.com/v1".to_string(),
            api_key: String::new(),
            model: "gpt-4o-mini".to_string(),
            vision_enabled: true,
            timeout_seconds: 28,
            temperature: 0.2,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CaptureConfig {
    /// 捕获源类型："window" = 游戏窗口内容捕获 (默认锁定国服 TFT 窗口)，"screen" = 指定显示器全屏屏幕捕获
    #[serde(default = "default_source_type")]
    pub source_type: String,
    #[serde(default = "default_monitor_idx")]
    pub monitor_index: usize,
    #[serde(default = "default_window_keyword")]
    pub window_keyword: String,
}

fn default_source_type() -> String {
    "window".to_string()
}
fn default_monitor_idx() -> usize {
    0
}
fn default_window_keyword() -> String {
    "TFT".to_string()
}

impl Default for CaptureConfig {
    fn default() -> Self {
        Self {
            source_type: "window".to_string(),
            monitor_index: 0,
            window_keyword: "TFT".to_string(),
        }
    }
}

fn default_active_season() -> String {
    "2026.S19".to_string()
}

fn default_scout_window_secs() -> u64 {
    5
}

fn default_ai_trigger_hotkey() -> String {
    "Alt+1".to_string()
}

pub const AI_HOTKEY_PRESETS: [&str; 4] = ["Alt+1", "F8", "F9", "Alt+`"];

pub const BLITZ_RANK_PRESETS: [(&str, &str); 3] = [
    ("PLATINUM+", "铂金及以上 (PLATINUM+ · 全量样本最大，覆盖更多套路)"),
    ("DIAMOND+", "钻石及以上 (DIAMOND+ · 兼顾高分含金量与样本量)"),
    ("MASTER+", "大师及以上 (MASTER+ · 王者顶尖风向)"),
];

fn default_blitz_rank() -> String {
    "PLATINUM+".to_string()
}

pub fn normalize_blitz_rank(raw: &str) -> &'static str {
    let clean = raw.trim();
    for (code, _) in BLITZ_RANK_PRESETS {
        if clean.eq_ignore_ascii_case(code) {
            return code;
        }
    }
    "PLATINUM+"
}

pub fn normalize_ai_trigger_hotkey(raw: &str) -> &'static str {
    let clean = raw.trim();
    for preset in AI_HOTKEY_PRESETS {
        if clean.eq_ignore_ascii_case(preset) {
            return preset;
        }
    }
    "Alt+1"
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    #[serde(default)]
    pub llm: LlmConfig,
    #[serde(default)]
    pub capture: CaptureConfig,
    /// Agent 进程级独立代理地址（支持 http://, https://, socks5://, socks5h://，为空则直连）
    #[serde(default)]
    pub proxy_url: String,
    /// 当前激活的大版本 / 赛季档案 ID（对应 data/seasons/<active_season_id>/）
    #[serde(default = "default_active_season")]
    pub active_season_id: String,
    /// 一键呼叫 AI 参谋的全局触发快捷键（默认 "Alt+1"，支持 "Alt+1" / "F8" / "F9" / "Alt+`"）
    #[serde(default = "default_ai_trigger_hotkey")]
    pub ai_trigger_hotkey: String,
    /// 后台实时监控转折事件提示方式（注：远端 AI 调用严格仅由快捷键主动触发，后台绝不自动消耗 Token）：
    /// 0 = 实时监控盘面 + 在 HUD 点亮金色转折事件提醒横幅（默认推荐，0 Token）
    /// 2 = 实时监控盘面，但不弹出转折事件提醒横幅
    #[serde(default = "default_pivot_mode")]
    pub pivot_trigger_mode: usize,
    /// Alt+2 主动巡视连拍时间窗时长（秒，默认 5 秒）
    #[serde(default = "default_scout_window_secs")]
    pub scout_window_seconds: u64,
    /// Blitz.gg 实时同步排位分段口径（默认 "PLATINUM+"，支持 "PLATINUM+" / "DIAMOND+" / "MASTER+"）
    #[serde(default = "default_blitz_rank")]
    pub blitz_rank_filter: String,
}

fn default_pivot_mode() -> usize {
    0
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            llm: LlmConfig::default(),
            capture: CaptureConfig::default(),
            proxy_url: String::new(),
            active_season_id: default_active_season(),
            ai_trigger_hotkey: default_ai_trigger_hotkey(),
            pivot_trigger_mode: 0,
            scout_window_seconds: 5,
            blitz_rank_filter: default_blitz_rank(),
        }
    }
}

impl AppConfig {
    pub fn config_path(base_dir: &Path) -> PathBuf {
        base_dir.join("config.json")
    }

    pub fn load(base_dir: &Path) -> Self {
        let p = Self::config_path(base_dir);
        if let Ok(raw) = fs::read_to_string(&p)
            && let Ok(mut cfg) = serde_json::from_str::<AppConfig>(&raw)
        {
            // 自动迁移旧版默认英文标题关键字至国服默认 "TFT"
            if cfg.capture.window_keyword.trim().eq_ignore_ascii_case("League of Legends")
                || cfg.capture.window_keyword.trim().is_empty()
            {
                cfg.capture.window_keyword = "TFT".to_string();
            }
            cfg.ai_trigger_hotkey =
                normalize_ai_trigger_hotkey(&cfg.ai_trigger_hotkey).to_string();
            cfg.blitz_rank_filter =
                normalize_blitz_rank(&cfg.blitz_rank_filter).to_string();
            // 迁移旧版自动调 AI 模式 (1) 至纯本地 0-Token 提醒模式 (0)，确保 AI 严格仅由按键触发
            if cfg.pivot_trigger_mode == 1 {
                cfg.pivot_trigger_mode = 0;
            }
            return cfg;
        }
        let example = base_dir.join("config.example.json");
        if let Ok(raw) = fs::read_to_string(&example)
            && let Ok(cfg) = serde_json::from_str::<AppConfig>(&raw)
        {
            let _ = cfg.save(base_dir);
            return cfg;
        }
        AppConfig::default()
    }

    pub fn save(&self, base_dir: &Path) -> Result<(), String> {
        let p = Self::config_path(base_dir);
        let txt = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        fs::write(p, txt).map_err(|e| e.to_string())
    }
}

/// 规范化用户输入的代理 URL：若用户仅输入 `127.0.0.1:7890`，自动补全 `http://` 前缀
pub fn normalize_proxy_url(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.contains("://") {
        Some(trimmed.to_string())
    } else {
        Some(format!("http://{trimmed}"))
    }
}

/// 构建走 Agent 独立代理的 HTTP 客户端（专供海外大模型 API 与 OP.GG MCP 接口）
pub fn build_proxied_client(proxy_raw: &str, timeout_secs: u64) -> Result<reqwest::blocking::Client, String> {
    let mut builder = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(timeout_secs.max(5)))
        .user_agent("Mozilla/5.0 (Windows NT 10.0; Win64; x64) TFTHarnessAgent/0.6");

    if let Some(proxy_str) = normalize_proxy_url(proxy_raw) {
        let proxy = reqwest::Proxy::all(&proxy_str)
            .map_err(|e| format!("独立代理地址格式无效 ({proxy_str}): {e}"))?;
        builder = builder.proxy(proxy);
    } else {
        builder = builder.no_proxy();
    }

    builder.build().map_err(|e| format!("初始化网络客户端失败: {e}"))
}

/// 构建强制国内直连（跳过一切代理）的 HTTP 客户端（专供腾讯国服 game.gtimg.cn 官方数据源）
pub fn build_direct_client(timeout_secs: u64) -> Result<reqwest::blocking::Client, String> {
    reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(timeout_secs.max(5)))
        .user_agent("Mozilla/5.0")
        .no_proxy()
        .build()
        .map_err(|e| format!("初始化直连客户端失败: {e}"))
}
