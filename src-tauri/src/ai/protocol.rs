//! 三种模型协议的提示词、思考参数及单轮工具调用适配。

use super::tools::{parse_call, Capability, ToolCall};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Thinking {
    Off,
    Minimal,
    Low,
    Medium,
    High,
    Xhigh,
    Max,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Protocol {
    ChatCompletions,
    Responses,
    AnthropicMessages,
}

#[derive(Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    User,
    Assistant,
}

#[derive(Serialize, Deserialize)]
pub struct Message {
    pub role: Role,
    pub content: String,
}

/// 状态读取和 SSH 命令工具共用协议适配。
pub enum Plan {
    Answer(String),
    Tool {
        id: String,
        assistant: Value,
        call: ToolCall,
    },
}

impl Protocol {
    /// 普通对话直接流式回答，获准诊断的首轮先解析完整的结构化工具请求。
    pub fn request(
        self,
        model: &str,
        history: &[Message],
        prompt: &str,
        thinking: Option<Thinking>,
        tools: &[Value],
    ) -> Value {
        let mut body = match self {
            Self::ChatCompletions => {
                let mut messages = vec![json!({"role":"system", "content": prompt})];
                messages.extend(history.iter().map(|message| json!(message)));
                json!({"model":model, "messages":messages})
            }
            Self::Responses => {
                json!({"model":model, "instructions":prompt, "input":history, "store":false})
            }
            Self::AnthropicMessages => {
                json!({"model":model, "system":prompt, "messages":history, "max_tokens":4096})
            }
        };
        if let Some(level) = thinking {
            let effort = if level == Thinking::Off {
                json!("none")
            } else {
                json!(level)
            };
            match self {
                Self::ChatCompletions => body["reasoning_effort"] = effort,
                Self::Responses => body["reasoning"] = json!({"effort":effort}),
                Self::AnthropicMessages if level == Thinking::Off => {
                    body["thinking"] = json!({"type":"disabled"})
                }
                Self::AnthropicMessages if level == Thinking::Minimal => {
                    body["thinking"] = json!({"type":"enabled", "budget_tokens":1024});
                }
                Self::AnthropicMessages => {
                    body["thinking"] = json!({"type":"adaptive"});
                    body["output_config"] = json!({"effort":effort});
                }
            }
        }
        body["stream"] = json!(true);
        if self == Self::ChatCompletions {
            body["stream_options"] = json!({"include_usage":true});
        }
        if !tools.is_empty() {
            if self == Self::Responses {
                body["include"] = json!(["reasoning.encrypted_content"]);
            }
            let definitions: Vec<_> = tools.iter().cloned().map(|mut function| {
                match self {
                    Self::ChatCompletions => json!({"type":"function", "function":function}),
                    Self::Responses => { function["type"] = json!("function"); function }
                    Self::AnthropicMessages => json!({"name":function["name"], "description":function["description"], "input_schema":function["parameters"]}),
                }
            }).collect();
            body["tools"] = json!(definitions);
            if self != Self::AnthropicMessages {
                body["parallel_tool_calls"] = json!(false);
            }
        }
        body
    }

    /// 严格识别单个本轮已注册工具，额外的目标或命令参数均使本轮失败。
    pub fn plan(self, reply: Value, allowed: &[Capability]) -> Result<Plan, String> {
        let invalid = "提供商返回了无法识别的诊断回复";
        let (assistant, calls, answer) = match self {
            Self::ChatCompletions => {
                let message = reply.pointer("/choices/0/message").ok_or(invalid)?;
                let calls = message["tool_calls"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default();
                (
                    message.clone(),
                    calls,
                    message["content"]
                        .as_str()
                        .or(message["refusal"].as_str())
                        .unwrap_or("")
                        .to_owned(),
                )
            }
            Self::Responses => {
                let output = reply["output"].as_array().ok_or(invalid)?;
                let mut text = String::new();
                let mut calls = Vec::new();
                for item in output {
                    match item["type"].as_str() {
                        Some("message") => {
                            for block in item["content"].as_array().into_iter().flatten() {
                                let value = match block["type"].as_str() {
                                    Some("output_text") => block["text"].as_str(),
                                    Some("refusal") => block["refusal"].as_str(),
                                    _ => None,
                                };
                                if let Some(part) = value {
                                    text.push_str(part);
                                }
                            }
                        }
                        Some("reasoning") => (),
                        Some("function_call") => calls.push(item.clone()),
                        _ => return Err(invalid.into()),
                    }
                }
                (reply["output"].clone(), calls, text)
            }
            Self::AnthropicMessages => {
                let blocks = reply["content"].as_array().ok_or(invalid)?;
                let calls = blocks
                    .iter()
                    .filter(|b| b["type"] == "tool_use")
                    .cloned()
                    .collect();
                (
                    reply["content"].clone(),
                    calls,
                    block_text(&reply["content"], "text"),
                )
            }
        };
        if calls.is_empty() && !answer.trim().is_empty() {
            return Ok(Plan::Answer(answer));
        }
        let [call] = calls.as_slice() else {
            return Err("每轮只支持一项工具调用或一条文本回答".into());
        };
        let (id, name, args) = match self {
            Self::ChatCompletions if call["type"] == "function" => (
                &call["id"],
                &call["function"]["name"],
                parse_arguments(&call["function"]["arguments"]),
            ),
            Self::Responses => (
                &call["call_id"],
                &call["name"],
                parse_arguments(&call["arguments"]),
            ),
            Self::AnthropicMessages => (&call["id"], &call["name"], call["input"].clone()),
            _ => return Err(invalid.into()),
        };
        let id = id
            .as_str()
            .filter(|s| !s.is_empty() && s.len() <= 256)
            .ok_or(invalid)?;
        let call = parse_call(name, args, allowed)?;
        Ok(Plan::Tool {
            id: id.into(),
            assistant,
            call,
        })
    }

    /// 回送工具结果，保留本轮工具声明，让模型根据结果继续交互或回答。
    pub fn continue_with(self, body: &mut Value, id: String, assistant: Value, snapshot: Value) {
        let output = snapshot.to_string();
        let key = if self == Self::Responses {
            "input"
        } else {
            "messages"
        };
        let messages = body[key].as_array_mut().expect("请求包含消息列表");
        match self {
            Self::ChatCompletions => {
                messages.push(assistant);
                messages.push(json!({"role":"tool", "tool_call_id":id, "content":output}));
            }
            Self::Responses => {
                if let Value::Array(items) = assistant {
                    messages.extend(items);
                }
                messages
                    .push(json!({"type":"function_call_output", "call_id":id, "output":output}));
            }
            Self::AnthropicMessages => {
                messages.push(json!({"role":"assistant", "content":assistant}));
                messages.push(json!({"role":"user", "content":[{"type":"tool_result", "tool_use_id":id, "content":output}]}));
            }
        }
    }
}

/// 拼接消息中的指定文本块，跳过推理和其他非展示块。
fn block_text(blocks: &Value, kind: &str) -> String {
    blocks
        .as_array()
        .into_iter()
        .flatten()
        .filter(|b| b["type"] == kind)
        .filter_map(|b| b["text"].as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

/// 解析 OpenAI 的字符串型函数参数，畸形数据不得降级为空对象。
fn parse_arguments(args: &Value) -> Value {
    args.as_str()
        .and_then(|s| serde_json::from_str(s).ok())
        .unwrap_or(Value::Null)
}
