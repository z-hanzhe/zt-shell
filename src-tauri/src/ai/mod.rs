//! 主窗口的 Agent 对话、工具授权和原生凭据入口。
mod audit;
mod control;
mod decision_stream;
mod protocol;
mod runtime;
mod stream;
mod targets;
#[cfg(test)]
mod tests;
mod tools;
mod transport;

use reqwest::Url;
use serde::{Deserialize, Serialize};
use tauri::{ipc::Channel, AppHandle, Manager, State, WebviewWindow};

use crate::{credentials::CredentialManager, ssh::manager::SessionManager};
pub use control::Requests;
use protocol::Message;
pub(crate) use protocol::{Protocol, Thinking};
use runtime::run;
pub(crate) use tools::Capability;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ChatRequest {
    id: String,
    endpoint: String,
    protocol: Protocol,
    key_ref: Option<String>,
    model: String,
    messages: Vec<Message>,
    prompt: String,
    thinking: Option<Thinking>,
    context_limit: usize,
    capabilities: Vec<Capability>,
    /// 用户在本轮发送前选定的审批模式，模型工具参数不能覆盖。
    auto_approve: bool,
    current_session_id: String,
    other_session_ids: Vec<String>,
    terminal_screen: Option<TerminalScreen>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TerminalScreen {
    session_id: String,
    instance_id: String,
    text: String,
    truncated: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ToolStatus {
    Pending,
    Success,
    Failed,
    Cancelled,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ToolNote {
    step: usize,
    capability: Capability,
    target: String,
    title: String,
    status: ToolStatus,
    detail: String,
}

#[derive(Clone, Serialize)]
pub struct Approval {
    token: String,
    target: String,
    action: String,
    command: String,
}

#[derive(Clone, Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum Progress {
    Ready,
    Approval { approval: Approval },
    Tool { note: ToolNote },
    Text { text: String },
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Reply {
    text: String,
    notes: Vec<ToolNote>,
    input_tokens: Option<u64>,
}

/// 桌面主窗口持有提供商凭据与单轮诊断的授权入口。
fn main_window(window: &WebviewWindow) -> Result<(), String> {
    if window.label() != "main" {
        return Err("请在主窗口使用 AI 助手".into());
    }
    Ok(())
}

/// 接受自建网关和云服务的完整 HTTP 或 HTTPS 请求地址。
pub(crate) fn endpoint(value: &str) -> Result<Url, String> {
    let url = Url::parse(value.trim()).map_err(|_| "请输入完整的 AI 接口地址")?;
    if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none() {
        return Err("请输入完整的 HTTP 或 HTTPS 接口地址".into());
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err("请在 KEY 中填写凭据，供应商地址不能包含用户名或密码".into());
    }
    Ok(url)
}

/// 写入提供商的独立密钥并返回引用。
#[tauri::command]
pub async fn ai_save_key(
    window: WebviewWindow,
    credentials: State<'_, CredentialManager>,
    secret: String,
) -> Result<String, String> {
    main_window(&window)?;
    credentials
        .save_agent_key(secret)
        .await
        .map_err(|e| e.to_string())
}

/// 为主窗口的密码框读取已有密钥。
#[tauri::command]
pub async fn ai_read_key(
    window: WebviewWindow,
    credentials: State<'_, CredentialManager>,
    key_ref: String,
) -> Result<String, String> {
    main_window(&window)?;
    credentials
        .read_agent_key(&key_ref)
        .await
        .map_err(|e| e.to_string())
}

/// 删除一份本地密码库中的 AI 密钥。
#[tauri::command]
pub async fn ai_delete_key(
    window: WebviewWindow,
    credentials: State<'_, CredentialManager>,
    key_ref: String,
) -> Result<(), String> {
    main_window(&window)?;
    credentials
        .delete_agent_key(&key_ref)
        .await
        .map_err(|e| e.to_string())
}

/// 对指定生成请求发出取消信号，迟到的取消不会影响下一轮。
#[tauri::command]
pub fn ai_cancel(
    window: WebviewWindow,
    requests: State<'_, Requests>,
    id: String,
) -> Result<(), String> {
    main_window(&window)?;
    requests.stop(&id)
}

/// 结算用户看到的单个运维操作，执行内容和目标均不接受前端回填。
#[tauri::command]
pub fn ai_confirm_operation(
    window: WebviewWindow,
    requests: State<'_, Requests>,
    id: String,
    token: String,
    allow: bool,
) -> Result<(), String> {
    main_window(&window)?;
    requests.resolve(&id, &token, allow)
}

/// 执行可取消的对话，即使界面已经收起也将结果交给原请求的通道。
#[tauri::command]
pub async fn ai_chat(
    app: AppHandle,
    window: WebviewWindow,
    requests: State<'_, Requests>,
    sessions: State<'_, SessionManager>,
    credentials: State<'_, CredentialManager>,
    request: ChatRequest,
    on_progress: Channel<Progress>,
) -> Result<Reply, String> {
    main_window(&window)?;
    let secret = match request.key_ref.as_deref() {
        Some(id) => Some(
            credentials
                .read_agent_key(id)
                .await
                .map_err(|e| e.to_string())?,
        ),
        None => None,
    };
    let audit_dir = app.path().app_data_dir().ok();
    run(
        audit_dir.as_deref(),
        secret,
        &request,
        &sessions,
        &requests,
        |event| on_progress.send(event).map_err(|_| "聊天面板已关闭".into()),
    )
    .await
}
