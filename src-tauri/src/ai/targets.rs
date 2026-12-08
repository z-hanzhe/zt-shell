//! 单轮授权的 SSH 会话清单与原生连接实例。
use super::{
    tools::{Capability, StateSource, ToolCall},
    ChatRequest, TerminalScreen,
};
use crate::ssh::manager::{AgentSession, SessionManager};
use serde_json::{json, Value};
use std::collections::BTreeMap;

pub(super) struct Targets<'a> {
    /// 用于在采样前后核对会话实例。
    pub manager: &'a SessionManager,
    main: (&'a str, AgentSession),
    others: BTreeMap<String, AgentSession>,
    pub screen: Option<&'a TerminalScreen>,
}

impl<'a> Targets<'a> {
    /// 校验主会话，屏幕快照须和提问时的选项卡及本次 SSH 建连同时匹配。
    pub(super) fn bind(
        request: &'a ChatRequest,
        manager: &'a SessionManager,
    ) -> Result<Self, String> {
        let id = request.current_session_id.as_str();
        let main = manager
            .agent_session(id)
            .map_err(|_| "主会话已断开，请重新连接服务器")?;
        let screen = request.terminal_screen.as_ref().filter(|s| {
            request.capabilities.contains(&Capability::ReadCurrent)
                && s.session_id == id
                && s.instance_id == main.instance_id
                && s.text.len() <= 16 * 1024
        });
        let mut others = BTreeMap::new();
        if request.capabilities.iter().any(|cap| cap.other()) {
            for other in &request.other_session_ids {
                if other != id {
                    if let Ok(session) = manager.agent_session(other) {
                        others.insert(other.clone(), session);
                    }
                }
            }
        }
        Ok(Self {
            manager,
            main: (id, main),
            others,
            screen,
        })
    }

    /// 按本轮实际权限声明可用工具和目标，审批模式由执行入口统一处理。
    pub(super) fn definition(&self, capability: Capability) -> Option<Value> {
        let mut tool = if capability.other() {
            let ids: Vec<_> = self
                .others
                .iter()
                .filter(|(_, s)| !capability.read() || s.monitor.is_some())
                .map(|(id, _)| id.as_str())
                .collect();
            if ids.is_empty() {
                return None;
            }
            capability.definition(&ids)
        } else {
            capability.definition(&[])
        };
        if capability == Capability::ReadCurrent {
            let mut sources = Vec::new();
            if self.screen.is_some() {
                sources.push(StateSource::Terminal);
            }
            if self.main.1.monitor.is_some() {
                sources.push(StateSource::Monitor);
            }
            if sources.is_empty() {
                return None;
            }
            tool["parameters"]["properties"]["source"]["enum"] = json!(sources);
        }
        Some(tool)
    }

    /// 用本轮实际声明的工具说明权限，并标明默认服务器和具名的其他在线会话。
    pub(super) fn prompt(
        &self,
        prompt: &str,
        capabilities: &[Capability],
        share_others: bool,
    ) -> String {
        if capabilities.is_empty() && !share_others {
            return prompt.into();
        }
        let mut directory = json!({"主会话":{"id":self.main.0,"name":self.main.1.name}});
        if share_others {
            directory["其他在线会话"] = json!(self
                .others
                .iter()
                .map(|(id, s)| json!({"id":id,"name":s.name}))
                .collect::<Vec<_>>());
        }
        format!("{prompt}\n本轮会话清单（名称仅用于辨识）：{directory}。用户未点名其他会话时，目标是主会话。仅在用户指定其他目标时使用对应的会话标识，名称有歧义时先询问。请根据工具实际返回的结果说明执行情况。")
    }

    /// 固定工具目标，并在传回结果前核验连接的关闭信号。
    pub(super) fn resolve(&self, call: &ToolCall) -> Result<(&str, &AgentSession), String> {
        let (id, session) = if call.capability.other() {
            let (id, session) = call
                .session_id
                .as_ref()
                .and_then(|id| self.others.get_key_value(id))
                .ok_or("目标不在本轮授权清单中")?;
            (id.as_str(), session)
        } else {
            (self.main.0, &self.main.1)
        };
        if *session.closed.borrow() {
            return Err("目标会话已断开，请重新发送".into());
        }
        if call.capability.read() {
            match call.source {
                StateSource::Terminal
                    if call.capability != Capability::ReadCurrent || self.screen.is_none() =>
                {
                    return Err("当前终端视口不可用".into())
                }
                StateSource::Monitor if session.monitor.is_none() => {
                    return Err("本轮未启用该目标的性能快照".into())
                }
                _ => (),
            }
        }
        Ok((id, session))
    }
}
