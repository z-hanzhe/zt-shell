# AI Agent

右侧 Agent 面板随 SSH 工作区提供流式对话。提供商、KEY、模型和参数预设在「设置 → Agent 设置」维护。[聊天面板](../../src/components/AiChatPanel.vue) · [设置入口](../../src/components/AiSettings.vue)

- 每个模型通过关联的 KEY 选择端点和协议，支持 OpenAI Chat Completions、OpenAI Responses 和 Anthropic Messages。[原生协议](../../src-tauri/src/ai/protocol.rs)
- 配置和聊天历史分别保存为带软件版本的业务文档。提供商元数据只引用本地加密库中的密钥。[本地持久化](persistence.md)
- 聊天按创建时的连接归档。恢复历史时，本轮工具以选中的在线 SSH 会话为主目标。切换模型时保留每轮的实际接收方。[对话 Store](../../src/stores/aiChat.ts)
- 历史达到上下文预算时，当前模型分批摘要已完成的问答。摘要请求没有服务器工具权限，完整问答保存在本机。[上下文管理](../../src/aiContext.ts)
- 终端视口和性能指标按本轮能力共享。跨会话工具只能选择本轮清单中的在线目标。[授权范围](../../src-tauri/src/ai/targets.rs)
- 两个命令工具原样传递命令，不按业务关键词、读写类型或白名单分流。审批开关默认关闭，关闭时逐条确认，开启时直接执行。[工具执行](../../src-tauri/src/ai/runtime.rs)
- Agent 设置提供新对话的默认审批模式，侧栏开关只修改当前对话；本轮请求固定发送时的模式，之后的修改不影响在途执行。
- 连接在等待确认时重建 → 旧操作可能误入新连接 → 授权绑定原连接实例，取消或断开后旧令牌不能继续执行。
- 本机操作审计位于应用数据目录的 `agent-audit.jsonl`，记录目标、命令和执行状态。[审计入口](../../src-tauri/src/ai/audit.rs)
