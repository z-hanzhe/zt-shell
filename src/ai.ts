/** AI 提供商、原生协议及本地对话记录的共享契约。 */
import type { Capability, ThinkingLevel } from "./agentConfig";
import type { TerminalScreen } from "./terminalScreen";
import type { AiProtocol, AiRoute } from "./aiProvider";

export interface AiMessage { role: "user" | "assistant"; content: string }
export interface AiRequest {
  id: string;
  endpoint: string;
  protocol: AiProtocol;
  keyRef: string | null;
  model: string;
  messages: AiMessage[];
  prompt: string;
  thinking: ThinkingLevel | null;
  contextLimit: number;
  capabilities: Capability[];
  autoApprove: boolean;
  currentSessionId: string;
  otherSessionIds: string[];
  terminalScreen: TerminalScreen | null;
}

/** 一次原生工具调用在历史中保留的最终状态。 */
export interface ToolNote {
  step: number;
  capability: Capability;
  detail: string;
  target: string;
  title: string;
  status: "pending" | "success" | "failed" | "cancelled";
}
export interface Approval { token: string; target: string; action: string; command: string }
export type AiProgress = { type: "ready" } | { type: "text"; text: string } |
  { type: "approval"; approval: Approval } | { type: "tool"; note: ToolNote };
export interface AiReply { text: string; notes: ToolNote[]; inputTokens: number | null }
export interface ChatTurn {
  providerName: string;
  model: string;
  question: string;
  answer: string;
  status: "pending" | "complete" | "failed" | "stopped";
  notice: string;
  notes: ToolNote[];
}
export interface Conversation {
  id: string;
  scope: string;
  /** 首次发送时所属的已保存连接，恢复对话后保留原归属。 */
  connectionId: string;
  capabilities: Capability[];
  /** 本对话的命令审批模式，每次发送时固定为本轮设置。 */
  autoApprove: boolean;
  providerName: string;
  model: string;
  sessionName: string;
  created: number;
  turns: ChatTurn[];
  /** 最近一次实际输入用量相对本地估算的偏差，重新摘要或更改接收方即失效。 */
  tokenAdjustment?: number;
  summary?: { through: number; text: string };
}

/** 模型接收方单独隔离，恢复记录时可以选择另一条已登录的 SSH 会话。 */
export function conversationScope(route: AiRoute): string {
  return JSON.stringify([route.providerId, route.protocol, route.endpoint, route.modelId, route.keyId]);
}

/** 将应用退出时仍在进行的本轮生成和工具调用标记为中断。 */
export function interruptPendingTurns(chat: Conversation): void {
  for (const turn of chat.turns) {
    if (turn.status !== "pending") continue;
    turn.status = "stopped";
    turn.notice = "上次生成已中断";
    for (const note of turn.notes) {
      if (note.status === "pending") { note.status = "cancelled"; note.detail = "上次工具调用已中断"; }
    }
  }
}
