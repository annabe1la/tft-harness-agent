use crate::config::{LlmConfig, build_proxied_client, normalize_proxy_url};
use serde_json::{Map, Value, json};
use std::io::{BufRead, BufReader};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SseLineEvent {
    Delta(String),
    Done,
    Ignore,
}

#[derive(Debug, Clone)]
pub struct LlmToolCall {
    pub id: String,
    pub name: String,
    pub arguments_json: String,
}

#[derive(Debug, Clone)]
pub enum LlmTurnOutcome {
    ToolCalls {
        assistant_msg: Value,
        calls: Vec<LlmToolCall>,
    },
    FinalText(String),
}

pub struct LlmClient;

impl LlmClient {
    pub fn is_configured(cfg: &LlmConfig) -> bool {
        !cfg.api_key.trim().is_empty()
            && !cfg.base_url.trim().is_empty()
            && !cfg.model.trim().is_empty()
    }

    /// 判断目标模型是否默认发送 OpenAI 多模态 `image_url` (`1280×720` JPEG 截图)：
    /// 采用纯文本模型黑名单排除法——对 `gpt 6.3 astra` 等一切现代/自定义模型默认发送截图；
    /// 若网关实际不支持图片返回 400，调用方已内置 `strip_vision_images_from_messages` 自动剥离无损重试。
    pub fn supports_vision_input(model: &str) -> bool {
        let m = model.trim().to_lowercase();
        if m.is_empty() {
            return false;
        }
        const TEXT_ONLY_MODELS: &[&str] = &[
            "deepseek-chat",
            "deepseek-reasoner",
            "deepseek-r1",
            "deepseek-v3",
            "qwen-plus",
            "qwen-turbo",
            "gpt-3.5",
        ];
        !TEXT_ONLY_MODELS.iter().any(|kw| m.contains(kw))
    }

    /// 统一构建跨模型 100% 兼容的 Chat Completions 请求 JSON：
    /// 默认省略非必要的 `temperature` 可选字段，彻底根绝推理模型/新一代混合模型与各类中转网关的 `400 temperature does not support` 报错！
    pub fn build_chat_payload(
        model: &str,
        messages: &[Value],
        tools: Option<&[Value]>,
        stream: bool,
    ) -> Value {
        let mut obj = Map::new();
        obj.insert("model".into(), json!(model.trim()));
        if stream {
            obj.insert("stream".into(), json!(true));
        }
        obj.insert("messages".into(), json!(messages));
        if let Some(t_arr) = tools.filter(|t| !t.is_empty()) {
            obj.insert("tools".into(), json!(t_arr));
            obj.insert("tool_choice".into(), json!("auto"));
        }
        Value::Object(obj)
    }

    /// 当目标模型实为纯文本模型却收到多模态 `image_url` 数组返回 400 时，原地剥离图片块还原为纯文本消息
    pub fn strip_vision_images_from_messages(messages: &mut [Value]) -> bool {
        let mut stripped = false;
        for msg in messages.iter_mut() {
            let Some(arr) = msg.get("content").and_then(|c| c.as_array()).cloned() else {
                continue;
            };
            let has_img = arr
                .iter()
                .any(|part| part.get("type").and_then(|t| t.as_str()) == Some("image_url"));
            if has_img {
                let joined_txt: Vec<&str> = arr
                    .iter()
                    .filter(|part| part.get("type").and_then(|t| t.as_str()) == Some("text"))
                    .filter_map(|part| part.get("text").and_then(|t| t.as_str()))
                    .collect();
                if let Some(obj) = msg.as_object_mut() {
                    obj.insert("content".into(), json!(joined_txt.join("\n")));
                    stripped = true;
                }
            }
        }
        stripped
    }

    pub fn is_vision_unsupported_error(err: &str) -> bool {
        let low = err.to_lowercase();
        low.contains("400")
            && (low.contains("image_url")
                || low.contains("image")
                || low.contains("vision")
                || low.contains("multimodal")
                || low.contains("content must be a string"))
    }

    pub fn is_tools_unsupported_error(err: &str) -> bool {
        let low = err.to_lowercase();
        low.contains("400")
            && (low.contains("tool")
                || low.contains("function")
                || low.contains("additionalproperties")
                || low.contains("unrecognized request argument"))
    }

    fn build_request_payload(
        cfg: &LlmConfig,
        system_prompt: &str,
        user_prompt: &str,
        image_jpeg_b64: Option<&str>,
        stream: bool,
    ) -> Value {
        let user_content = if let Some(b64) = image_jpeg_b64.filter(|_| Self::supports_vision_input(&cfg.model)) {
            json!([
                { "type": "text", "text": user_prompt },
                { "type": "image_url", "image_url": { "url": format!("data:image/jpeg;base64,{b64}") } }
            ])
        } else {
            json!(user_prompt)
        };
        let msgs = [
            json!({ "role": "system", "content": system_prompt }),
            json!({ "role": "user", "content": user_content }),
        ];
        Self::build_chat_payload(&cfg.model, &msgs, None, stream)
    }

    /// 解析单行 OpenAI 标准 SSE 数据帧 (`data: {...}` 或 `data: [DONE]`)
    pub fn parse_sse_data_line(line: &str) -> SseLineEvent {
        let trimmed = line.trim();
        let Some(data) = trimmed.strip_prefix("data:") else {
            return SseLineEvent::Ignore;
        };
        let payload = data.trim();
        if payload == "[DONE]" {
            return SseLineEvent::Done;
        }
        let Ok(val) = serde_json::from_str::<Value>(payload) else {
            return SseLineEvent::Ignore;
        };
        if let Some(delta_txt) = val
            .get("choices")
            .and_then(|c| c.get(0))
            .and_then(|c0| {
                c0.get("delta")
                    .and_then(|d| d.get("content"))
                    .or_else(|| c0.get("message").and_then(|m| m.get("content")))
            })
            .and_then(|s| s.as_str())
            && !delta_txt.is_empty()
        {
            return SseLineEvent::Delta(delta_txt.to_string());
        }
        SseLineEvent::Ignore
    }

    /// 实时流式对话（OpenAI SSE `stream: true`，兼容非流式网关自动回退 + 可随时抢占取消）
    #[allow(dead_code)]
    pub fn chat_stream<F, C>(
        cfg: &LlmConfig,
        proxy_url: &str,
        system_prompt: &str,
        user_prompt: &str,
        image_jpeg_b64: Option<&str>,
        is_cancelled: C,
        mut on_progress: F,
    ) -> Result<String, String>
    where
        F: FnMut(&str),
        C: Fn() -> bool,
    {
        if !Self::is_configured(cfg) {
            return Err(
                "尚未配置大模型 API Key（请在「5. API Key 与代理设置」填入 Key，当前下方已展示本地物理引擎实时建议）"
                    .into(),
            );
        }

        let client = build_proxied_client(proxy_url, cfg.timeout_seconds.clamp(10, 45))?;
        let payload =
            Self::build_request_payload(cfg, system_prompt, user_prompt, image_jpeg_b64, true);
        let url = format!("{}/chat/completions", cfg.base_url.trim_end_matches('/'));

        let resp = client
            .post(&url)
            .header("Accept", "text/event-stream, application/json")
            .bearer_auth(cfg.api_key.trim())
            .json(&payload)
            .send()
            .map_err(|e| {
                let route = normalize_proxy_url(proxy_url).unwrap_or_else(|| "直连(未配代理)".into());
                format!("请求大模型失败 [通道: {route}]: {e}")
            })?;

        if !resp.status().is_success() {
            let status = resp.status();
            let body = resp.text().unwrap_or_default();
            return Err(format!(
                "API 错误 ({status}): {}",
                body.chars().take(180).collect::<String>()
            ));
        }

        let mut reader = BufReader::new(resp);
        let mut line_buf = String::new();
        let mut raw_fallback = String::new();
        let mut accumulated = String::new();
        let mut saw_sse_prefix = false;
        let mut last_emit = Instant::now();

        loop {
            if is_cancelled() {
                return Ok(accumulated);
            }
            line_buf.clear();
            let bytes_read = reader
                .read_line(&mut line_buf)
                .map_err(|e| format!("读取流式响应中断: {e}"))?;
            if bytes_read == 0 {
                break;
            }

            if line_buf.trim_start().starts_with("data:") {
                saw_sse_prefix = true;
                match Self::parse_sse_data_line(&line_buf) {
                    SseLineEvent::Delta(chunk) => {
                        accumulated.push_str(&chunk);
                        if last_emit.elapsed() >= Duration::from_millis(35) {
                            on_progress(&accumulated);
                            last_emit = Instant::now();
                        }
                    }
                    SseLineEvent::Done => break,
                    SseLineEvent::Ignore => {}
                }
            } else if !saw_sse_prefix && raw_fallback.len() < 65536 {
                raw_fallback.push_str(&line_buf);
            }
        }

        // 兼容部分中转网关忽略 stream:true 直接返回单块 JSON 的情况
        if !saw_sse_prefix && accumulated.is_empty() && !raw_fallback.trim().is_empty() {
            if let Ok(val) = serde_json::from_str::<Value>(raw_fallback.trim())
                && let Some(content) = val
                    .get("choices")
                    .and_then(|c| c.get(0))
                    .and_then(|c| c.get("message"))
                    .and_then(|m| m.get("content"))
                    .and_then(|s| s.as_str())
            {
                accumulated = content.trim().to_string();
            }
        }

        let final_text = accumulated.trim().to_string();
        if final_text.is_empty() {
            return Err("模型返回了空内容（请检查所填模型名称是否有效）".into());
        }
        on_progress(&final_text);
        Ok(final_text)
    }

    /// Pi Agent 工具探测单步调用：支持 OpenAI 标准 `tools` / `tool_calls`，返回工具调用请求或直接最终回复文本
    pub fn chat_turn_with_tools(
        cfg: &LlmConfig,
        proxy_url: &str,
        messages: &[Value],
        tools: &[Value],
    ) -> Result<LlmTurnOutcome, String> {
        if !Self::is_configured(cfg) {
            return Err("尚未配置 API Key".into());
        }
        let client = build_proxied_client(proxy_url, cfg.timeout_seconds.clamp(10, 45))?;
        let payload = Self::build_chat_payload(
            &cfg.model,
            messages,
            (!tools.is_empty()).then_some(tools),
            false,
        );

        let url = format!("{}/chat/completions", cfg.base_url.trim_end_matches('/'));
        let resp = client
            .post(&url)
            .bearer_auth(cfg.api_key.trim())
            .json(&payload)
            .send()
            .map_err(|e| {
                let route = normalize_proxy_url(proxy_url).unwrap_or_else(|| "直连(未配代理)".into());
                format!("请求大模型失败 [通道: {route}]: {e}")
            })?;

        if !resp.status().is_success() {
            let status = resp.status();
            let body = resp.text().unwrap_or_default();
            return Err(format!(
                "API 错误 ({status}): {}",
                body.chars().take(180).collect::<String>()
            ));
        }

        let val: Value = resp.json().map_err(|e| format!("解析响应 JSON 失败: {e}"))?;
        let msg = val
            .get("choices")
            .and_then(|c| c.get(0))
            .and_then(|c0| c0.get("message"))
            .cloned()
            .ok_or_else(|| "响应缺少 choices[0].message".to_string())?;

        if let Some(tc_arr) = msg.get("tool_calls").and_then(|t| t.as_array())
            && !tc_arr.is_empty()
        {
            let mut calls = Vec::new();
            for tc in tc_arr {
                let id = tc
                    .get("id")
                    .and_then(|s| s.as_str())
                    .unwrap_or("call_0")
                    .to_string();
                let fn_obj = tc.get("function");
                let name = fn_obj
                    .and_then(|f| f.get("name"))
                    .and_then(|s| s.as_str())
                    .unwrap_or("")
                    .to_string();
                let arguments_json = fn_obj
                    .and_then(|f| f.get("arguments"))
                    .and_then(|s| s.as_str())
                    .unwrap_or("{}")
                    .to_string();
                if !name.is_empty() {
                    calls.push(LlmToolCall {
                        id,
                        name,
                        arguments_json,
                    });
                }
            }
            if !calls.is_empty() {
                return Ok(LlmTurnOutcome::ToolCalls {
                    assistant_msg: msg,
                    calls,
                });
            }
        }

        let content = msg
            .get("content")
            .and_then(|s| s.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        if content.is_empty() {
            return Err("模型返回了空内容".into());
        }
        Ok(LlmTurnOutcome::FinalText(content))
    }

    /// Pi Agent 多轮消息流式生成：接收完整对话与工具回执历史 `messages`，SSE 流式输出最终回复
    pub fn chat_messages_stream<F, C>(
        cfg: &LlmConfig,
        proxy_url: &str,
        messages: &[Value],
        tools: Option<&[Value]>,
        is_cancelled: C,
        mut on_progress: F,
    ) -> Result<String, String>
    where
        F: FnMut(&str),
        C: Fn() -> bool,
    {
        if !Self::is_configured(cfg) {
            return Err("尚未配置大模型 API Key".into());
        }

        let client = build_proxied_client(proxy_url, cfg.timeout_seconds.clamp(10, 45))?;
        let payload = Self::build_chat_payload(&cfg.model, messages, tools, true);

        let url = format!("{}/chat/completions", cfg.base_url.trim_end_matches('/'));
        let resp = client
            .post(&url)
            .header("Accept", "text/event-stream, application/json")
            .bearer_auth(cfg.api_key.trim())
            .json(&payload)
            .send()
            .map_err(|e| {
                let route = normalize_proxy_url(proxy_url).unwrap_or_else(|| "直连(未配代理)".into());
                format!("请求大模型失败 [通道: {route}]: {e}")
            })?;

        if !resp.status().is_success() {
            let status = resp.status();
            let body = resp.text().unwrap_or_default();
            return Err(format!(
                "API 错误 ({status}): {}",
                body.chars().take(180).collect::<String>()
            ));
        }

        let mut reader = BufReader::new(resp);
        let mut line_buf = String::new();
        let mut raw_fallback = String::new();
        let mut accumulated = String::new();
        let mut saw_sse_prefix = false;
        let mut last_emit = Instant::now();

        loop {
            if is_cancelled() {
                return Ok(accumulated);
            }
            line_buf.clear();
            let bytes_read = reader
                .read_line(&mut line_buf)
                .map_err(|e| format!("读取流式响应中断: {e}"))?;
            if bytes_read == 0 {
                break;
            }

            if line_buf.trim_start().starts_with("data:") {
                saw_sse_prefix = true;
                match Self::parse_sse_data_line(&line_buf) {
                    SseLineEvent::Delta(chunk) => {
                        accumulated.push_str(&chunk);
                        if last_emit.elapsed() >= Duration::from_millis(35) {
                            on_progress(&accumulated);
                            last_emit = Instant::now();
                        }
                    }
                    SseLineEvent::Done => break,
                    SseLineEvent::Ignore => {}
                }
            } else if !saw_sse_prefix && raw_fallback.len() < 65536 {
                raw_fallback.push_str(&line_buf);
            }
        }

        if !saw_sse_prefix && accumulated.is_empty() && !raw_fallback.trim().is_empty()
            && let Ok(val) = serde_json::from_str::<Value>(raw_fallback.trim())
            && let Some(content) = val
                .get("choices")
                .and_then(|c| c.get(0))
                .and_then(|c| c.get("message"))
                .and_then(|m| m.get("content"))
                .and_then(|s| s.as_str())
        {
            accumulated = content.trim().to_string();
        }

        let final_text = accumulated.trim().to_string();
        if final_text.is_empty() {
            return Err("模型返回了空内容".into());
        }
        on_progress(&final_text);
        Ok(final_text)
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
        let payload =
            Self::build_request_payload(cfg, system_prompt, user_prompt, image_jpeg_b64, false);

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

    pub fn test_proxy_channel(proxy_url: &str) -> Result<(String, u128), String> {
        let t0 = Instant::now();
        let mode_label =
            normalize_proxy_url(proxy_url).unwrap_or_else(|| "本地直连(无代理)".to_string());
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
            Ok((
                format!("通道 [{mode_label}] 访问海外 OP.GG 节点畅通"),
                t0.elapsed().as_millis(),
            ))
        } else {
            Err(format!("通道 [{mode_label}] 返回状态码 {status}"))
        }
    }
}
