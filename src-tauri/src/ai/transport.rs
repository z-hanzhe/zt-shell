//! 提供商 HTTP 传输边界，集中处理认证、限流反馈和有界的流式响应。

use super::{
    decision_stream::DecisionStream,
    protocol::{Plan, Protocol},
    stream::{delta, input_tokens, Decoder, MAX_REPLY_BYTES},
};
use reqwest::{header::ACCEPT, redirect::Policy, Client, Response, Url};
use serde_json::Value;
use std::time::Duration;

pub struct Transport {
    client: Client,
    url: Url,
    protocol: Protocol,
    secret: Option<String>,
}

impl Transport {
    /// 为本轮固定接收方，不允许重定向携带模型上下文或认证头。
    pub fn new(url: Url, protocol: Protocol, secret: Option<String>) -> Result<Self, String> {
        let client = Client::builder()
            .redirect(Policy::none())
            .connect_timeout(Duration::from_secs(15))
            .read_timeout(Duration::from_secs(90))
            .timeout(Duration::from_secs(240))
            .build()
            .map_err(|_| "初始化 AI 网络客户端失败")?;
        Ok(Self {
            client,
            url,
            protocol,
            secret,
        })
    }

    /// 按所选协议注入请求头，远端异常正文可能包含敏感信息，只展示状态码。
    async fn send(&self, body: Value, streaming: bool) -> Result<Response, String> {
        let mut http = self
            .client
            .post(self.url.clone())
            .header(
                ACCEPT,
                if streaming {
                    "text/event-stream"
                } else {
                    "application/json"
                },
            )
            .json(&body);
        if self.protocol == Protocol::AnthropicMessages {
            http = http.header("anthropic-version", "2023-06-01");
            if let Some(key) = &self.secret {
                http = http.header("x-api-key", key);
            }
        } else if let Some(key) = &self.secret {
            http = http.bearer_auth(key);
        }
        let response = http.send().await.map_err(|err| {
            if err.is_timeout() {
                "等待提供商响应超时"
            } else {
                "无法连接 AI 提供商，请检查地址和网络"
            }
        })?;
        let status = response.status();
        if !status.is_success() {
            let hint = match status.as_u16() {
                401 | 403 => "请检查 API 密钥和模型权限",
                404 => "请检查完整接口地址和模型名称",
                429 => "请检查额度或稍后重试",
                300..=399 => "请填写重定向后的最终接口地址",
                _ => "请检查协议、模型和工具调用支持情况",
            };
            return Err(format!("提供商返回 HTTP {}，{}", status.as_u16(), hint));
        }
        if response
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| {
                v.split(';')
                    .next()
                    .is_some_and(|mime| mime.trim().eq_ignore_ascii_case("text/html"))
            })
        {
            return Err("网关返回了 HTML 网页，请检查供应商地址和所选 KEY 的 URL 后缀".into());
        }
        Ok(response)
    }

    /// 按事件展示工具首轮的正文，完整报文才交给协议层验证和分派。
    pub async fn decision(
        &self,
        body: Value,
        mut on_text: impl FnMut(String) -> Result<(), String>,
    ) -> Result<Value, String> {
        let mut response = self.send(body, true).await?;
        if is_json(&response) {
            return read_plan(response).await;
        }
        let mut decoder = Decoder::default();
        let mut decision = DecisionStream::new(self.protocol);
        while let Some(bytes) = response.chunk().await.map_err(|_| "接收回复时连接中断")? {
            if decoder.push(&bytes, |event| decision.push(event, &mut on_text))? {
                return decision.finish();
            }
        }
        Err("回复流提前结束，请检查网络或提供商的流式协议".into())
    }

    /// 读取增量直到协议结束标记，完整文本用于核对最后一批通道事件。
    pub async fn stream(
        &self,
        body: Value,
        on_text: impl Fn(String) -> Result<(), String>,
    ) -> Result<(String, Option<u64>), String> {
        let mut reported = None;
        let mut response = self.send(body, true).await?;
        if is_json(&response) {
            let reply = read_plan(response).await?;
            let usage = input_tokens(self.protocol, &reply);
            let Plan::Answer(text) = self.protocol.plan(reply, &[])? else {
                return Err("提供商没有返回文本回复".into());
            };
            on_text(text.clone())?;
            return Ok((text, usage));
        }
        let mut decoder = Decoder::default();
        let mut text = String::new();
        while let Some(bytes) = response.chunk().await.map_err(|_| "接收回复时连接中断")? {
            let done = decoder.push(&bytes, |event| {
                let (part, done, usage) = delta(self.protocol, event)?;
                reported = usage.or(reported);
                if let Some(part) = part {
                    if text.len() + part.len() > MAX_REPLY_BYTES {
                        return Err("单条回复超过长度上限".into());
                    }
                    text.push_str(&part);
                    on_text(part)?;
                }
                Ok(done)
            })?;
            if done {
                if text.trim().is_empty() {
                    return Err("提供商没有返回文本回复".into());
                }
                return Ok((text, reported));
            }
        }
        Err("回复流提前结束，请检查网络或提供商的流式协议".into())
    }
}

/// 兼容接收流式请求但显式返回完整 JSON 的网关。
fn is_json(response: &Response) -> bool {
    response
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.split(';').next())
        .is_some_and(|v| v.trim().eq_ignore_ascii_case("application/json"))
}

/// 限制非流式工具决策报文大小，避免直接读取任意长度的 HTTP 正文。
async fn read_plan(mut response: Response) -> Result<Value, String> {
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| "读取诊断请求失败")? {
        if bytes.len() + chunk.len() > MAX_REPLY_BYTES {
            return Err("诊断请求超过长度上限".into());
        }
        bytes.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&bytes).map_err(|_| "提供商返回了无效的诊断请求".into())
}
