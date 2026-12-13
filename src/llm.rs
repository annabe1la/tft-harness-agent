use crate::config::{LlmConfig, build_proxied_client, normalize_proxy_url};
use serde_json::{Value, json};
use std::time::Instant;

pub struct LlmClient;

impl LlmClient {
    pub fn is_configured(cfg: &LlmConfig) -> bool {
        !cfg.api_key.trim().is_empty() && !cfg.base_url.trim().is_empty() && !cfg.model.trim().is_empty()
    }

    pub fn chat_completion(
        cfg: &LlmConfig,
        proxy_url: &str,
        system_prompt: &str,
        user_prompt: &str,
        image_jpeg_b64: Option<&str>,
    ) -> Result<String, String> {
        if !Self::is_configured(cfg) {
            return Err("尚未配置 API Key".into());
        }
        let client = build_proxied_client(proxy_url, cfg.timeout_seconds.max(8))?;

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
            return Err(format!(
                "API 返回错误 {status}: {}",
                body.chars().take(180).collect::<String>()
            ));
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
        proxy_url: &str,
        system_prompt: &str,
        user_prompt: &str,
        image_jpeg_b64: Option<&str>,
    ) -> Result<Value, String> {
        let raw = Self::chat_completion(cfg, proxy_url, system_prompt, user_prompt, image_jpeg_b64)?;
        Self::extract_json(&raw)
    }

    pub fn test_connection(cfg: &LlmConfig, proxy_url: &str) -> Result<(String, u128), String> {
        let t0 = Instant::now();
        let reply = Self::chat_completion(
            cfg,
            proxy_url,
            "你是连通性测试助手。",
            "请仅回复：TFT Harness 连接正常",
            None,
        )?;
        Ok((reply.chars().take(60).collect(), t0.elapsed().as_millis()))
    }

    /// 无需 API Key 即可单独测试独立代理通道是否畅通（通过 OP.GG MCP 轻量握手验证）
    pub fn test_proxy_channel(proxy_url: &str) -> Result<(String, u128), String> {
        let t0 = Instant::now();
        let mode_label = normalize_proxy_url(proxy_url).unwrap_or_else(|| "本地直连(无代理)".to_string());
        let client = build_proxied_client(proxy_url, 10)?;
        let payload = json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/list",
            "params": {}
        });
        let resp = client
            .post("https://mcp-api.op.gg/mcp")
            .header("Accept", "application/json, text/event-stream")
            .json(&payload)
            .send()
            .map_err(|e| format!("经 [{mode_label}] 请求海外端点失败: {e}"))?;

        let status = resp.status();
        if status.is_success() {
            Ok((format!("通道 [{mode_label}] 访问海外 OP.GG 节点畅通"), t0.elapsed().as_millis()))
        } else {
            Err(format!("通道 [{mode_label}] 返回状态码 {status}"))
        }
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
