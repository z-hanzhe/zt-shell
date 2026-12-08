//! 在一次显式发送中固定接收方、SSH 连接实例和允许调用的工具。
use serde_json::{json, Value};
use std::path::Path;
use tokio::{
    sync::watch,
    time::{sleep, timeout, Duration},
};

use super::{
    audit,
    control::RequestGuard,
    endpoint,
    protocol::{Plan, Role},
    stream::input_tokens,
    targets::Targets,
    tools::{StateSource, ToolCall},
    transport::Transport,
    Approval, ChatRequest, Progress, Reply, Requests, ToolNote, ToolStatus,
};
use crate::ssh::{
    manager::{AgentSession, SessionManager},
    monitor,
    session::wait_for_cancellation,
};

/// 估算文本与协议包装所需的 token，检查实际工具结果是否仍可送入当前窗口。
fn tokens(text: &str) -> usize {
    text.chars()
        .map(|ch| if ch.is_ascii() { 1 } else { 6 })
        .sum::<usize>()
        .div_ceil(4)
}

/// 按本轮审批设置执行单条命令，命令内容不参与审批判断。
async fn operate(
    audit_dir: Option<&Path>,
    target: &AgentSession,
    command: &str,
    note: &ToolNote,
    guard: &RequestGuard<'_>,
    notify: &impl Fn(Progress) -> Result<(), String>,
    auto_approve: bool,
) -> Result<(Value, ToolStatus, String), String> {
    audit::record(
        audit_dir,
        "command_requested",
        json!({
            "target": target.label,
            "capability": note.capability,
            "command": command,
            "approvalRequired": !auto_approve
        }),
    )
    .await;

    if !auto_approve {
        let (token, decision) = guard.approval()?;
        notify(Progress::Approval {
            approval: Approval {
                token,
                target: target.label.clone(),
                action: note.title.clone(),
                command: command.to_string(),
            },
        })?;
        let mut closed = target.closed.clone();
        let allowed = guard
            .wait(async {
                tokio::select! { biased;
                    _ = wait_for_cancellation(&mut closed) => Err("操作目标已断开，请重新发送".into()),
                    result = timeout(Duration::from_secs(180), decision) => result.map_err(|_| "操作确认已超时")?.map_err(|_| "操作确认已取消".into()),
                }
            })
            .await?;
        audit::record(
            audit_dir,
            "command_approval",
            json!({"target": target.label, "command": command, "allowed": allowed}),
        )
        .await;
        if !allowed {
            return Ok((
                json!({"executed":false,"reason":"用户已取消"}),
                ToolStatus::Cancelled,
                "用户已取消命令执行".into(),
            ));
        }
    } else {
        audit::record(
            audit_dir,
            "command_auto_approved",
            json!({"target": target.label, "command": command}),
        )
        .await;
    }

    let mut cancel = guard.cancel.clone();
    let mut closed = target.closed.clone();
    let (stop, mut stopping) = watch::channel(false);
    let execution = target
        .session
        .exec_command_cancellable_output(command, &mut stopping, 8192);
    tokio::pin!(execution);
    let result = tokio::select! {
        biased;
        _ = wait_for_cancellation(&mut cancel) => {
            stop.send_replace(true);
            let _ = execution.await;
            return Err("已停止生成".into());
        }
        _ = wait_for_cancellation(&mut closed) => {
            stop.send_replace(true);
            let _ = execution.await;
            return Err("目标连接已断开，操作已中断".into());
        }
        _ = sleep(Duration::from_secs(300)) => {
            stop.send_replace(true);
            let _ = execution.await;
            return Err("运维操作超时，已请求中断".into());
        }
        result = &mut execution => result,
    };
    let output = result.map_err(|error| format!("运维操作失败：{error}"))?;
    let status = output.exit_status;
    audit::record(
        audit_dir,
        "command_finished",
        json!({
            "target": target.label,
            "command": command,
            "exitStatus": status,
            "stdoutBytes": output.stdout.len(),
            "stderrBytes": output.stderr.len()
        }),
    )
    .await;
    let detail = format!(
        "命令执行完成 · 退出状态 {}",
        status.map_or_else(|| "未知".into(), |code| code.to_string())
    );
    let result = json!({"command":command,"exitStatus":status,"stdout":output.stdout,"stderr":output.stderr});
    Ok((
        result,
        if status == Some(0) {
            ToolStatus::Success
        } else {
            ToolStatus::Failed
        },
        detail,
    ))
}

/// 工具卡的状态由原生执行结果决定，与后续模型生成是否成功独立。
async fn perform(
    audit_dir: Option<&Path>,
    sessions: &SessionManager,
    targets: &Targets<'_>,
    call: &ToolCall,
    step: usize,
    guard: &RequestGuard<'_>,
    notify: &impl Fn(Progress) -> Result<(), String>,
    auto_approve: bool,
) -> Result<(Value, ToolNote), String> {
    let mut note = ToolNote {
        step,
        capability: call.capability,
        target: "当前会话".into(),
        title: call.title.clone(),
        status: ToolStatus::Pending,
        detail: "正在处理工具调用".into(),
    };
    let (id, target) = match targets.resolve(call) {
        Ok(target) => target,
        Err(reason) => {
            note.target = if call.capability.other() {
                "其他会话"
            } else {
                "当前会话"
            }
            .into();
            note.status = ToolStatus::Failed;
            note.detail = reason.clone();
            notify(Progress::Tool { note })?;
            return Err(reason);
        }
    };
    note.target = target.name.clone();
    notify(Progress::Tool { note: note.clone() })?;
    let result = if let Some(command) = &call.command {
        operate(
            audit_dir,
            target,
            command,
            &note,
            guard,
            notify,
            auto_approve,
        )
        .await
    } else if call.source == StateSource::Terminal {
        let screen = targets.screen.ok_or("当前终端视口不可用")?;
        Ok((
            json!({"source":"terminal", "text":screen.text, "truncated":screen.truncated}),
            ToolStatus::Success,
            "已读取提问时的终端可见文本".into(),
        ))
    } else {
        audit::record(
            audit_dir,
            "monitor_requested",
            json!({"target": target.label, "capability": call.capability}),
        )
        .await;
        let monitor = target.monitor.as_ref().ok_or("目标连接未启用性能监控")?;
        guard
            .wait(async {
                monitor::sample(sessions, id, monitor, false)
                    .await
                    .map(|data| {
                        (
                            json!(data),
                            ToolStatus::Success,
                            "已读取完整监控快照".into(),
                        )
                    })
                    .map_err(|error| format!("性能采样失败：{error}"))
            })
            .await
    };
    let detail = match &result {
        Ok((_, status, detail)) => {
            note.status = *status;
            detail
        }
        Err(reason) => {
            note.status = ToolStatus::Failed;
            reason
        }
    };
    note.detail = match &call.command {
        Some(command) => format!("{}\n命令：{}\n{}", target.label, command, detail),
        None => format!("{}\n{}", target.label, detail),
    };
    notify(Progress::Tool { note: note.clone() })?;
    result.map(|(data, _, _)| (data, note))
}

/// 完成本轮的网络请求及模型需要的连续工具调用。
pub(super) async fn run(
    audit_dir: Option<&Path>,
    secret: Option<String>,
    request: &ChatRequest,
    sessions: &SessionManager,
    requests: &Requests,
    notify: impl Fn(Progress) -> Result<(), String>,
) -> Result<Reply, String> {
    let guard = requests.begin(&request.id)?;
    let url = endpoint(&request.endpoint)?;
    if request.model.trim().is_empty()
        || request.model.len() > 256
        || request.prompt.trim().is_empty()
        || request.prompt.len() > 64_000
        || !(1024..=4_000_000).contains(&request.context_limit)
        || request.capabilities.len() > 4
        || !request
            .messages
            .last()
            .is_some_and(|message| message.role == Role::User && !message.content.trim().is_empty())
    {
        return Err("模型或对话内容无效，请缩短问题或新建对话".into());
    }
    let targets = Targets::bind(request, sessions)?;
    let mut capabilities = Vec::new();
    let mut definitions = Vec::new();
    for &capability in &request.capabilities {
        if let Some(tool) = targets.definition(capability) {
            capabilities.push(capability);
            definitions.push(tool);
        }
    }
    let prompt = targets.prompt(
        &request.prompt,
        &capabilities,
        request.capabilities.iter().any(|c| c.other()),
    );
    let mut used = tokens(&prompt)
        + tokens(&json!(definitions).to_string())
        + request
            .messages
            .iter()
            .map(|m| tokens(&m.content) + 4)
            .sum::<usize>();
    if used > request.context_limit {
        return Err("对话与会话清单超过模型上下文上限".into());
    }
    notify(Progress::Ready)?;
    let transport = Transport::new(url, request.protocol, secret)?;
    let mut body = request.protocol.request(
        &request.model,
        &request.messages,
        &prompt,
        request.thinking,
        &definitions,
    );
    let mut preface = String::new();
    let mut reported = None;
    let mut notes = Vec::new();
    if !capabilities.is_empty() {
        // 每次工具结果都回送模型，允许它继续操作同一台或其他已授权服务器。
        const MAX_TOOL_STEPS: usize = 32;
        for step in 1..=MAX_TOOL_STEPS {
            let start = preface.len();
            let decision = guard
                .wait(transport.decision(body.clone(), |text| {
                    preface.push_str(&text);
                    notify(Progress::Text { text })
                }))
                .await?;
            reported = input_tokens(request.protocol, &decision).or(reported);
            match request.protocol.plan(decision, &capabilities)? {
                Plan::Answer(answer) => {
                    preface.truncate(start);
                    preface.push_str(&answer);
                    return Ok(Reply {
                        text: preface,
                        notes,
                        input_tokens: reported,
                    });
                }
                Plan::Tool {
                    id,
                    assistant,
                    call,
                } => {
                    let (result, record) = perform(
                        audit_dir,
                        sessions,
                        &targets,
                        &call,
                        step,
                        &guard,
                        &notify,
                        request.auto_approve,
                    )
                    .await?;
                    notes.push(record);
                    used += tokens(&result.to_string()) + tokens(&assistant.to_string()) + 8;
                    if used > request.context_limit {
                        return Err("工具结果超过本轮剩余上下文，请增大模型上限或新建对话".into());
                    }
                    request
                        .protocol
                        .continue_with(&mut body, id, assistant, result);
                    if preface.len() > start {
                        preface.push_str("\n\n");
                        notify(Progress::Text {
                            text: "\n\n".into(),
                        })?;
                    }
                }
            }
        }
        return Err("本轮工具调用次数超过上限，请拆分任务后重试".into());
    }
    let (text, streamed) = guard
        .wait(transport.stream(body, |text| notify(Progress::Text { text })))
        .await?;
    preface.push_str(&text);
    Ok(Reply {
        text: preface,
        notes,
        input_tokens: streamed,
    })
}
