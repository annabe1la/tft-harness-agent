use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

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
    25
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
            timeout_seconds: 25,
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

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    #[serde(default)]
    pub llm: LlmConfig,
    #[serde(default)]
    pub capture: CaptureConfig,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            llm: LlmConfig::default(),
            capture: CaptureConfig::default(),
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
