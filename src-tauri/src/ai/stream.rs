//! 逐行解码 SSE，保留跨网络分块的 UTF-8、换行和多行事件。

use serde_json::Value;

use super::protocol::Protocol;

pub const MAX_REPLY_BYTES: usize = 256 * 1024;
const MAX_EVENT_BYTES: usize = 1024 * 1024;

#[derive(Default)]
pub struct Decoder {
    line: Vec<u8>,
    data: String,
}

impl Decoder {
    /// 仅在完整空行处分派事件，心跳和扩展字段不参与正文。
    pub fn push(
        &mut self,
        bytes: &[u8],
        mut on_event: impl FnMut(&str) -> Result<bool, String>,
    ) -> Result<bool, String> {
        for part in bytes.split_inclusive(|byte| *byte == b'\n') {
            if self.line.len() + part.len() + self.data.len() > MAX_EVENT_BYTES {
                return Err("提供商返回的单个流式事件过大".into());
            }
            self.line.extend_from_slice(part);
            if self.line.last() != Some(&b'\n') {
                continue;
            }
            let line = std::str::from_utf8(&self.line)
                .map_err(|_| "提供商返回了无效的文本编码")?
                .trim_end_matches(['\r', '\n']);
            if line.is_empty() && !self.data.is_empty() {
                if on_event(self.data.trim_end_matches('\n'))? {
                    return Ok(true);
                }
                self.data.clear();
            } else if let Some(data) = line.strip_prefix("data:") {
                self.data.push_str(data.strip_prefix(' ').unwrap_or(data));
                self.data.push('\n');
            }
            self.line.clear();
        }
        Ok(false)
    }
}

/// 优先采用服务端分词用量，缓存命中与创建的输入在 Anthropic 中分别计数。
pub fn input_tokens(protocol: Protocol, reply: &Value) -> Option<u64> {
    let usage = &reply["usage"];
    let count = match protocol {
        Protocol::ChatCompletions => usage["prompt_tokens"].as_u64()?,
        Protocol::Responses => usage["input_tokens"].as_u64()?,
        Protocol::AnthropicMessages => usage["input_tokens"]
            .as_u64()?
            .saturating_add(usage["cache_read_input_tokens"].as_u64().unwrap_or(0))
            .saturating_add(usage["cache_creation_input_tokens"].as_u64().unwrap_or(0)),
    };
    (count > 0 && count <= 64_000_000).then_some(count)
}

/// 从协议事件中提取可展示的增量；最终状态和中途错误单独处理。
pub fn delta(
    protocol: Protocol,
    data: &str,
) -> Result<(Option<String>, bool, Option<u64>), String> {
    if protocol == Protocol::ChatCompletions && data == "[DONE]" {
        return Ok((None, true, None));
    }
    let event: Value = serde_json::from_str(data).map_err(|_| "提供商返回了无效的流式数据")?;
    let kind = event["type"].as_str().unwrap_or("");
    if !event["error"].is_null()
        || matches!(kind, "error" | "response.failed" | "response.incomplete")
    {
        return Err("提供商中断了回答，请检查模型配置或缩短对话后重试".into());
    }
    let (text, done) = match protocol {
        Protocol::ChatCompletions => {
            let choice = &event["choices"][0];
            if matches!(
                choice["finish_reason"].as_str(),
                Some("length" | "content_filter" | "tool_calls")
            ) {
                return Err("提供商提前结束了回答".into());
            }
            (
                choice
                    .pointer("/delta/content")
                    .or_else(|| choice.pointer("/delta/refusal")),
                false,
            )
        }
        Protocol::Responses => (
            matches!(
                kind,
                "response.output_text.delta" | "response.refusal.delta"
            )
            .then(|| &event["delta"]),
            kind == "response.completed",
        ),
        Protocol::AnthropicMessages => {
            if kind == "message_delta"
                && event.pointer("/delta/stop_reason").and_then(Value::as_str) == Some("max_tokens")
            {
                return Err("回复达到了提供商的输出上限".into());
            }
            (
                (kind == "content_block_delta" && event["delta"]["type"] == "text_delta")
                    .then(|| &event["delta"]["text"]),
                kind == "message_stop",
            )
        }
    };
    Ok((
        text.and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_owned),
        done,
        input_tokens(
            protocol,
            match protocol {
                Protocol::Responses => &event["response"],
                Protocol::AnthropicMessages => &event["message"],
                Protocol::ChatCompletions => &event,
            },
        ),
    ))
}
