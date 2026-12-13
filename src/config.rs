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
            vision_enabled: false,
            timeout_seconds: 28,
            temperature: 0.2,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CaptureConfig {
    #[serde(default = "default_source_type")]
    pub source_type: String,
    #[serde(default = "default_monitor_idx")]
    pub monitor_index: usize,
    #[serde(default)]
    pub window_keyword: String,
}

fn default_source_type() -> String {
    "screen".to_string()
}
fn default_monitor_idx() -> usize {
    0
}

impl Default for CaptureConfig {
    fn default() -> Self {
        Self {
            source_type: "screen".to_string(),
            monitor_index: 0,
            window_keyword: "League of Legends".to_string(),
        }
    }
}

fn default_active_season() -> String {
    "2026.S19".to_string()
}

fn default_scout_window_secs() -> u64 {
    5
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
    /// 后台战术突变检测模式：
    /// 0 = 仅在悬浮窗顶栏亮金色提醒条提示按 Alt+1 (默认，不自动消耗 Token)
    /// 1 = 检测到海克斯/天胡Key牌/D牌止损/残血时自动触发 AI 重排多回合剧本
    /// 2 = 关闭后台 3 秒采样，100% 纯手动按键触发
    #[serde(default)]
    pub pivot_trigger_mode: usize,
    /// Alt+2 主动巡视连拍时间窗时长（秒，默认 5 秒）
    #[serde(default = "default_scout_window_secs")]
    pub scout_window_seconds: u64,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            llm: LlmConfig::default(),
            capture: CaptureConfig::default(),
            proxy_url: String::new(),
            active_season_id: default_active_season(),
            pivot_trigger_mode: 0,
            scout_window_seconds: 5,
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
            && let Ok(cfg) = serde_json::from_str::<AppConfig>(&raw)
        {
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
