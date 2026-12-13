use crate::config::LlmConfig;
use serde_json::{Value, json};
use std::time::{Duration, Instant};

pub struct LlmClient;

impl LlmClient {
    pub fn is_configured(cfg: &LlmConfig) -> bool {
        !cfg.api_key.trim().is_empty() && !cfg.base_url.trim().is_empty() && !cfg.model.trim().is_empty()
    }

    pub fn chat_completion(
        cfg: &LlmConfig,
        system_prompt: &str,
        user_prompt: &str,
        image_jpeg_b64: Option<&str>,
    ) -> Result<String, String> {
        if !Self::is_configured(cfg) {
            return Err("尚未配置 API Key".into());
        }
        let client = reqwest::blocking::Client::builder()
            .timeout(Duration::from_secs(cfg.timeout_seconds.max(8)))
            .build()
            .map_err(|e| e.to_string())?;

        let user_content = if let Some(b64) = image_jpeg_b64 {
            json!([
                { "type": "text", "text": user_prompt },
                { "type": "image_url", "image_url": { "url": format!("data:image/jpeg;base64,{b64}") } }
            ])
        } else {
            json!(user_prompt)
        };

        let payload = json!({
            "model": cfg.model.trim(),
            "temperature": cfg.temperature,
            "messages": [
                { "role": "system", "content": system_prompt },
                { "role": "user", "content": user_content }
            ]
        });

        let url = format!("{}/chat/completions", cfg.base_url.trim_end_matches('/'));
        let resp = client
            .post(&url)
            .bearer_auth(cfg.api_key.trim())
            .json(&payload)
            .send()
            .map_err(|e| format!("HTTP 请求失败: {e}"))?;

        if !resp.status().is_success() {
            let status = resp.status();
            let body = resp.text().unwrap_or_default();
            return Err(format!("API 返回错误 {status}: {}", body.chars().take(180).collect::<String>()));
        }

        let val: Value = resp.json().map_err(|e| format!("解析响应 JSON 失败: {e}"))?;
        let content = val
            .get("choices")
            .and_then(|c| c.get(0))
            .and_then(|c| c.get("message"))
            .and_then(|m| m.get("content"))
            .and_then(|s| s.as_str())
            .ok_or_else(|| "响应缺少 choices[0].message.content".to_string())?;

        Ok(content.trim().to_string())
    }

    pub fn chat_json(
        cfg: &LlmConfig,
        system_prompt: &str,
        user_prompt: &str,
        image_jpeg_b64: Option<&str>,
    ) -> Result<Value, String> {
        let raw = Self::chat_completion(cfg, system_prompt, user_prompt, image_jpeg_b64)?;
        Self::extract_json(&raw)
    }

    pub fn test_connection(cfg: &LlmConfig) -> Result<(String, u128), String> {
        let t0 = Instant::now();
        let reply = Self::chat_completion(
            cfg,
            "你是连通性测试助手。",
            "请仅回复：TFT Harness Rust 连接正常",
            None,
        )?;
        Ok((reply.chars().take(60).collect(), t0.elapsed().as_millis()))
    }

    pub fn extract_json(raw: &str) -> Result<Value, String> {
        let trimmed = raw.trim();
        let start = trimmed.find('{').ok_or_else(|| "模型输出未包含 JSON 对象".to_string())?;
        let end = trimmed.rfind('}').ok_or_else(|| "模型输出 JSON 未闭合".to_string())?;
        if end <= start {
            return Err("JSON 括号区间无效".into());
        }
        serde_json::from_str(&trimmed[start..=end]).map_err(|e| format!("JSON 解析失败: {e}"))
    }
}
