//! 工具首轮也使用 SSE：正文立即展示，结构化参数只在协议结束后交给授权层。
use serde_json::{json, Value};

use super::{protocol::Protocol, stream::MAX_REPLY_BYTES};

const INVALID: &str = "提供商返回了不完整的工具回复";

pub(super) struct DecisionStream {
    protocol: Protocol,
    bytes: usize,
    text: String,
    usage: Value,
    message: Value,
    finish: Option<String>,
    blocks: Vec<Value>,
    open_block: Option<usize>,
    arguments: String,
    response: Option<Value>,
}

/// 合并协议允许跨事件拆开的字符串字段。
fn append(field: &mut Value, delta: &Value) -> Result<(), String> {
    if delta.is_null() {
        return Ok(());
    }
    let part = delta.as_str().ok_or(INVALID)?;
    if field.is_null() {
        *field = json!("");
    }
    let Value::String(text) = field else {
        return Err(INVALID.into());
    };
    text.push_str(part);
    Ok(())
}

impl DecisionStream {
    /// 每个 HTTP 响应独立组装，推理块和工具参数不会作为正文展示。
    pub(super) fn new(protocol: Protocol) -> Self {
        Self {
            protocol,
            bytes: 0,
            text: String::new(),
            usage: Value::Null,
            message: json!({"role":"assistant"}),
            finish: None,
            blocks: Vec::new(),
            open_block: None,
            arguments: String::new(),
            response: None,
        }
    }

    /// 逐事件交付正文，仅接受对应协议的显式结束标记。
    pub(super) fn push(
        &mut self,
        data: &str,
        on_text: &mut impl FnMut(String) -> Result<(), String>,
    ) -> Result<bool, String> {
        self.bytes += data.len();
        if self.bytes > 64 * MAX_REPLY_BYTES {
            return Err("提供商返回的工具事件过多".into());
        }
        if self.protocol == Protocol::ChatCompletions && data == "[DONE]" {
            if !self.message["tool_calls"].is_null() && self.finish.as_deref() != Some("tool_calls")
            {
                return Err(INVALID.into());
            }
            return Ok(true);
        }
        let event: Value = serde_json::from_str(data).map_err(|_| INVALID)?;
        let kind = event["type"].as_str().unwrap_or("");
        if !event["error"].is_null()
            || matches!(kind, "error" | "response.failed" | "response.incomplete")
        {
            return Err("提供商中断了本轮回复".into());
        }
        let mut part = None;
        let done = match self.protocol {
            Protocol::ChatCompletions => {
                self.chat_chunk(&event)?;
                let delta = &event["choices"][0]["delta"];
                part = delta["content"].as_str().or(delta["refusal"].as_str());
                false
            }
            Protocol::Responses => {
                match kind {
                    "response.output_text.delta" | "response.refusal.delta" => {
                        part = event["delta"].as_str()
                    }
                    "response.output_item.done" => self.blocks.push(event["item"].clone()),
                    "response.completed" if event["response"].is_object() => {
                        self.response = Some(event["response"].clone())
                    }
                    _ => (),
                }
                kind == "response.completed"
            }
            Protocol::AnthropicMessages => {
                self.anthropic_chunk(kind, &event)?;
                if kind == "content_block_start" && event["content_block"]["type"] == "text" {
                    part = event["content_block"]["text"].as_str();
                }
                if kind == "content_block_delta" && event["delta"]["type"] == "text_delta" {
                    part = event["delta"]["text"].as_str();
                }
                kind == "message_stop"
            }
        };
        if let Some(text) = part.filter(|p| !p.is_empty()) {
            if self.text.len() + text.len() > MAX_REPLY_BYTES {
                return Err("单条回复超过长度上限".into());
            }
            self.text.push_str(text);
            on_text(text.to_string())?;
        }
        Ok(done)
    }

    /// Chat Completions 将同一个函数的名称、标识和参数分片送达。
    fn chat_chunk(&mut self, event: &Value) -> Result<(), String> {
        if event["usage"].is_object() {
            self.usage = event["usage"].clone();
        }
        let choice = &event["choices"][0];
        if let Some(reason) = choice["finish_reason"].as_str() {
            if !matches!(reason, "stop" | "tool_calls") {
                return Err("提供商提前结束了回答".into());
            }
            self.finish = Some(reason.to_owned());
        }
        let delta = &choice["delta"];
        append(
            &mut self.message["reasoning_content"],
            &delta["reasoning_content"],
        )?;
        if let Some(calls) = delta["tool_calls"].as_array() {
            for call in calls {
                if call["index"].as_u64() != Some(0)
                    || call["type"].as_str().is_some_and(|t| t != "function")
                {
                    return Err("每轮只支持一项工具调用".into());
                }
                if self.message["tool_calls"].is_null() {
                    self.message["tool_calls"] = json!([{"type":"function","function":{}}]);
                }
                let item = &mut self.message["tool_calls"][0];
                append(&mut item["id"], &call["id"])?;
                append(&mut item["function"]["name"], &call["function"]["name"])?;
                append(
                    &mut item["function"]["arguments"],
                    &call["function"]["arguments"],
                )?;
            }
        }
        Ok(())
    }

    /// Messages 按块索引恢复工具 JSON 并原样保留签名推理块。
    fn anthropic_chunk(&mut self, kind: &str, event: &Value) -> Result<(), String> {
        let index = event["index"]
            .as_u64()
            .and_then(|n| usize::try_from(n).ok());
        match kind {
            "message_start" => self.usage = event["message"]["usage"].clone(),
            "content_block_start" => {
                if self.open_block.is_some() || index != Some(self.blocks.len()) {
                    return Err(INVALID.into());
                }
                self.open_block = index;
                self.blocks.push(event["content_block"].clone());
            }
            "content_block_delta" | "content_block_stop" => {
                let i = self
                    .open_block
                    .filter(|i| Some(*i) == index)
                    .ok_or(INVALID)?;
                let block = &mut self.blocks[i];
                if kind == "content_block_stop" {
                    if !self.arguments.is_empty() {
                        block["input"] =
                            serde_json::from_str(&self.arguments).map_err(|_| INVALID)?;
                        self.arguments.clear();
                    }
                    self.open_block = None;
                } else {
                    let delta = &event["delta"];
                    match delta["type"].as_str() {
                        Some("text_delta") if block["type"] == "text" => {
                            append(&mut block["text"], &delta["text"])?
                        }
                        Some("thinking_delta") if block["type"] == "thinking" => {
                            append(&mut block["thinking"], &delta["thinking"])?
                        }
                        Some("signature_delta") => {
                            append(&mut block["signature"], &delta["signature"])?
                        }
                        Some("input_json_delta") if block["type"] == "tool_use" => self
                            .arguments
                            .push_str(delta["partial_json"].as_str().ok_or(INVALID)?),
                        _ => return Err(INVALID.into()),
                    }
                }
            }
            "message_delta"
                if matches!(
                    event["delta"]["stop_reason"].as_str(),
                    Some("max_tokens" | "pause_turn")
                ) =>
            {
                return Err("提供商提前结束了回答".into())
            }
            "message_stop" if self.open_block.is_some() => return Err(INVALID.into()),
            _ => (),
        }
        Ok(())
    }

    /// 将流还原为已有协议校验器识别的回复，不执行任何分片中的工具参数。
    pub(super) fn finish(mut self) -> Result<Value, String> {
        let reply = match self.protocol {
            Protocol::ChatCompletions => {
                self.message["content"] = json!(self.text);
                if self.message["reasoning_content"].is_null() {
                    self.message
                        .as_object_mut()
                        .ok_or(INVALID)?
                        .remove("reasoning_content");
                }
                json!({"choices":[{"message":self.message}],"usage":self.usage})
            }
            Protocol::AnthropicMessages => json!({"content":self.blocks,"usage":self.usage}),
            Protocol::Responses => {
                let mut full = self.response.take().unwrap_or_else(|| json!({}));
                if !full["output"].is_array() {
                    if self.blocks.is_empty() && !self.text.is_empty() {
                        self.blocks.push(json!({"type":"message","content":[{"type":"output_text","text":self.text}]}));
                    }
                    full["output"] = json!(self.blocks);
                }
                full
            }
        };
        if reply.to_string().len() > MAX_REPLY_BYTES {
            return Err("诊断请求超过长度上限".into());
        }
        Ok(reply)
    }
}
