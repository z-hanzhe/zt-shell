//! Agent 工具声明与本轮参数验证。
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Capability {
    ReadCurrent,
    OperateCurrent,
    ReadOther,
    OperateOther,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum StateSource {
    Monitor,
    Terminal,
}

impl Capability {
    /// 返回工具的稳定协议名称。
    pub fn name(self) -> &'static str {
        match self {
            Self::ReadCurrent => "read_current_state",
            Self::ReadOther => "read_other_monitor",
            Self::OperateCurrent => "operate_current_session",
            Self::OperateOther => "operate_other_session",
        }
    }

    /// 判断工具是否作用于主会话之外的连接。
    pub fn other(self) -> bool {
        matches!(self, Self::ReadOther | Self::OperateOther)
    }

    /// 判断工具是否读取观察数据。
    pub fn read(self) -> bool {
        matches!(self, Self::ReadCurrent | Self::ReadOther)
    }

    /// 其他会话工具只能从本次发送时已授权的连接标识中选择。
    pub fn definition(self, ids: &[&str]) -> Value {
        let target = if self.other() {
            "用户点名的其他在线会话"
        } else {
            "主会话"
        };
        let mut properties = json!({"title":{"type":"string","minLength":1,"maxLength":64,"description":"给用户看的简短标题，说明本次调用的目的。"}});
        let mut required = vec!["title"];
        if self.other() {
            properties["sessionId"] =
                json!({"type":"string", "enum":ids, "description":"本轮会话清单中的目标标识"});
            required.push("sessionId");
        }
        let description = match self {
            Self::ReadCurrent => {
                properties["source"] = json!({"type":"string","enum":["monitor", "terminal"]});
                required.push("source");
                "读取主会话状态。用户问当前控制台上的内容、日志或刚执行的命令输出时，选择 terminal 获取该 SSH 标签在提问时的屏幕文本。查询资源指标选择 monitor。".to_owned()
            }
            Self::ReadOther => format!(
                "读取{target}的完整 Linux 监控快照，包括系统、CPU、内存、磁盘、网卡与进程摘要。"
            ),
            _ => {
                properties["command"] = json!({"type":"string","minLength":1,"maxLength":8192});
                required.push("command");
                format!("在{target}的独立 SSH 通道执行一条模型提供的 POSIX Shell 命令。返回退出状态、标准输出和标准错误。仅在用户请求实际操作时调用。")
            }
        };
        json!({"name":self.name(), "description":description, "parameters":{"type":"object","properties":properties,"required":required,"additionalProperties":false}})
    }
}

#[derive(Debug)]
pub struct ToolCall {
    pub capability: Capability,
    pub session_id: Option<String>,
    pub command: Option<String>,
    pub title: String,
    pub source: StateSource,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Arguments {
    title: Option<String>,
    session_id: Option<String>,
    command: Option<String>,
    source: Option<StateSource>,
}

/// 校验范围与工具参数，模型的标题仅用于展示，权限由工具及目标标识决定。
pub fn parse_call(name: &Value, args: Value, allowed: &[Capability]) -> Result<ToolCall, String> {
    let capability = allowed
        .iter()
        .copied()
        .find(|cap| name == cap.name())
        .ok_or("模型请求了未授权的工具")?;
    let obj = args.as_object().ok_or("工具参数应为对象")?;
    if obj.contains_key("sessionId") != capability.other()
        || obj.contains_key("command") == capability.read()
        || (obj.contains_key("source") && capability != Capability::ReadCurrent)
    {
        return Err("工具参数与声明不符".into());
    }
    let args: Arguments = serde_json::from_value(args).map_err(|_| "工具参数与声明不符")?;
    if capability.other() && args.session_id.as_deref().is_none_or(str::is_empty) {
        return Err("请选择清单内的会话".into());
    }
    let command = if capability.read() {
        None
    } else {
        let command = args
            .command
            .filter(|text| text.len() <= 8192 && !text.trim().is_empty() && !text.contains('\0'))
            .ok_or("远端命令为空或超出范围")?;
        Some(command)
    };
    let source = args.source.unwrap_or(StateSource::Monitor);
    let fallback = if !capability.read() {
        "执行远端命令"
    } else if source == StateSource::Terminal {
        "查看当前终端输出"
    } else {
        "读取性能指标"
    };
    let title: String = args
        .title
        .as_deref()
        .unwrap_or("")
        .trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(64)
        .collect();
    Ok(ToolCall {
        capability,
        session_id: args.session_id,
        command,
        source,
        title: if title.trim().is_empty() {
            fallback.into()
        } else {
            title
        },
    })
}
