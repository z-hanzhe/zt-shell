/** 本机对话记录和正在生成的回复独立于右侧面板的显示生命周期。 */
import { computed, ref } from "vue";
import { defineStore } from "pinia";
import { isTauri } from "@tauri-apps/api/core";
import { aiCancel, aiChat, aiConfirmOperation, loadLocalData, saveLocalData } from "../api";
import { normalizeCapabilities, type Capability, type ThinkingLevel } from "../agentConfig";
import { conversationScope, interruptPendingTurns, type AiRequest, type Approval, type Conversation } from "../ai";
import { estimateTokens, prepareContext, SUMMARY_PROMPT } from "../aiContext";
import type { AiRoute } from "../aiProvider";
import { genId } from "../utils";
import { useSessionsStore } from "./sessions";
import { useConnectionsStore } from "./connections";
import type { ReadTerminalScreen } from "../terminalScreen";

export interface SendOptions {
  prompt: string;
  thinking: ThinkingLevel | null;
  capabilities: Capability[];
  autoApprove: boolean;
  readTerminal?: ReadTerminalScreen;
}
interface ActiveChat {
  id: string; conversationId: string; ready: boolean; stopping: boolean;
  compressing: boolean; approval: Approval | null; confirming: boolean;
}

export const useAiChat = defineStore("aiChat", () => {
  const sessions = useSessionsStore();
  const connections = useConnectionsStore();
  const context = computed(() => {
    const session = sessions.activeSession;
    if (session?.status !== "connected" || !session.config.id || !connections.connections.some(c => c.id === session.config.id)) return undefined;
    return { id: session.id, connectionId: session.config.id, name: session.name };
  });
  const conversations = ref<Conversation[]>([]);
  const active = ref<ActiveChat | null>(null);
  const ready = ref(false);
  const error = ref("");
  let loading: Promise<void> | undefined;
  let writing: Promise<void> = Promise.resolve();

  /** 独立加载本机历史，将上次退出前的未完成请求显示为中断。 */
  function init(): Promise<void> {
    if (ready.value) return Promise.resolve();
    loading ??= (async () => {
      error.value = "";
      if (isTauri()) {
        const { conversations: saved } = await loadLocalData("agentHistory");
        saved.forEach(interruptPendingTurns);
        conversations.value = saved;
      }
      ready.value = true;
    })().catch(reason => { error.value = `加载对话记录失败：${String(reason)}`; }).finally(() => { loading = undefined; });
    return loading;
  }

  /** 按操作顺序保存问题和最终回复，不为每个流式字符写盘。 */
  function persist(): Promise<void> {
    if (!isTauri()) return Promise.resolve();
    const snapshot: Conversation[] = JSON.parse(JSON.stringify(conversations.value));
    writing = writing.then(() => saveLocalData("agentHistory", { conversations: snapshot })).catch(() => { error.value = "对话记录保存失败，当前内容仍可查看"; });
    return writing;
  }

  /** 保存本对话的授权快照，新默认值只对之后建立的对话生效。 */
  async function setCapabilities(chat: Conversation, capabilities: Capability[]): Promise<void> {
    if (active.value?.conversationId === chat.id) return;
    chat.capabilities = normalizeCapabilities(capabilities);
    await persist();
  }

  /** 保存本对话的审批模式，进行中的请求仍使用发送时的设置。 */
  async function setAutoApprove(chat: Conversation, enabled: boolean): Promise<void> {
    if (active.value?.conversationId === chat.id) return;
    chat.autoApprove = enabled;
    await persist();
  }

  /** 处理停止与原生请求登记的时序差。 */
  async function cancelNative(id: string): Promise<void> {
    try { await aiCancel(id); }
    catch { if (active.value?.id === id) active.value.stopping = false; error.value = "停止请求失败，请重试"; }
  }

  /** 停止当前生成并保留已接收的文本。 */
  function stop(): void {
    const task = active.value;
    if (!task || task.stopping) return;
    task.stopping = true;
    task.approval = null;
    if (task.ready) void cancelNative(task.id);
  }

  /** 确认或拒绝已预览的精确操作，令牌由原生层一次性核验。 */
  async function confirmOperation(allow: boolean, token: string): Promise<void> {
    const task = active.value;
    if (!task?.approval || task.approval.token !== token || task.confirming || task.stopping) return;
    task.confirming = true;
    try {
      await aiConfirmOperation(task.id, token, allow);
      if (task.approval?.token === token) task.approval = null;
    }
    catch (reason) { error.value = String(reason); }
    finally { task.confirming = false; }
  }

  /** 压缩与回答共用同一次用户发送，每段请求都有独立取消标识及权限集。 */
  async function send(existing: Conversation | undefined, route: AiRoute, input: string, options: SendOptions): Promise<void> {
    const question = input.trim();
    if (!ready.value || active.value || !question) return;
    const target = context.value;
    if (!target) throw new Error("请先连接一台已保存的服务器，再发送消息");
    if (!isTauri()) throw new Error("请在桌面应用中发送消息");
    if (Array.from(question).length > 8000) throw new Error("单条问题最多支持 8000 字");
    if (options.thinking && !route.thinkingLevels.includes(options.thinking)) throw new Error("该模型未启用所选思考级别");
    const capabilities = normalizeCapabilities(existing?.capabilities ?? options.capabilities);
    const autoApprove = existing?.autoApprove ?? options.autoApprove;
    const request: AiRequest = {
      id: "", endpoint: route.endpoint, model: route.modelId, protocol: route.protocol, keyRef: route.keyRef,
      contextLimit: route.contextLimit, thinking: options.thinking, prompt: options.prompt, messages: [],
      capabilities, autoApprove, currentSessionId: target.id,
      otherSessionIds: capabilities.some(cap => cap === "readOther" || cap === "operateOther")
        ? sessions.sessions.filter(s => s.status === "connected" && s.id !== target.id).map(s => s.id) : [],
      terminalScreen: capabilities.includes("readCurrent") ? options.readTerminal?.(target.id) ?? null : null,
    };
    // 所有发送前校验通过后，首条问题和新记录一起进入历史。
    if (!existing) conversations.value.unshift({ id: genId(), scope: conversationScope(route), connectionId: target.connectionId,
      sessionName: target.name, providerName: route.providerName, model: route.modelName,
      capabilities, autoApprove, created: Date.now(), turns: [] });
    const chat = existing ?? conversations.value[0];
    // 同步固定接收方与请求状态，保存偏好期间切换选项卡不改变本轮目标。
    if (conversationScope(route) !== chat.scope) void changeRoute(chat, route);
    chat.turns.push({ providerName: route.providerName, model: route.modelName, question, answer: "", notice: "", status: "pending", notes: [] });
    const turn = chat.turns[chat.turns.length - 1];
    active.value = { id: "", conversationId: chat.id, ready: false, stopping: false, compressing: false, approval: null, confirming: false };
    const task = active.value;
    void persist();
    /** 按阶段固定接收目标，摘要内容不进入回答区，也不继承服务器访问权限。 */
    async function exchange(body: AiRequest, compressing: boolean): Promise<string> {
      if (task.stopping) throw new Error("已停止生成");
      const id = genId();
      Object.assign(task, { id, ready: false, compressing, approval: null });
      let buffered = "";
      let timer: ReturnType<typeof setTimeout> | undefined;
      /** 将同一批网络增量合并展示，结束或中断时同步交付余量。 */
      function flush(): void {
        clearTimeout(timer);
        timer = undefined;
        if (buffered) { turn.answer += buffered; buffered = ""; }
      }
      try {
        const reply = await aiChat({ ...body, id }, event => {
          if (active.value?.id !== id) return;
          if (event.type === "ready") {
            task.ready = true;
            if (task.stopping) void cancelNative(id);
          } else if (!task.stopping && !compressing) {
            if (event.type === "text") {
              buffered += event.text;
              timer ??= setTimeout(flush, 32);
            }
            if (event.type === "approval") task.approval = event.approval;
            if (event.type === "tool") {
              task.approval = null;
              const notes = turn.notes;
              const index = notes.findIndex(note => note.step === event.note.step);
              notes.splice(index < 0 ? notes.length : index, index < 0 ? 0 : 1, event.note);
              void persist();
            }
          }
        });
        if (!compressing) turn.notes = reply.notes;
        if (task.stopping) throw new Error("已停止生成");
        if (!compressing) {
          if (reply.inputTokens && Number.isSafeInteger(reply.inputTokens)) {
            const estimate = body.messages.reduce((n, m) => n + estimateTokens(m.content) + 4,
              estimateTokens(body.prompt) + body.capabilities.length * 160 + 8);
            chat.tokenAdjustment = reply.inputTokens - estimate;
          } else delete chat.tokenAdjustment;
        }
        return reply.text;
      } finally { flush(); task.ready = false; task.id = ""; task.approval = null; }
    }
    try {
      request.messages = await prepareContext(chat, question, options.prompt, route.contextLimit, capabilities.length,
        (content, budget) => exchange({ ...request, prompt: `${SUMMARY_PROMPT}控制在 ${budget} 个 token 以内。`,
          thinking: null, messages: [{ role: "user", content }], capabilities: [], autoApprove: false, terminalScreen: null, otherSessionIds: [] }, true));
      turn.answer = await exchange(request, false);
      turn.status = "complete";
    } catch (reason) {
      turn.status = task.stopping ? "stopped" : "failed";
      turn.notice = task.stopping ? "已停止生成" : String(reason);
      for (const note of turn.notes) {
        if (note.status === "pending") { note.status = task.stopping ? "cancelled" : "failed"; note.detail = turn.notice; }
      }
    } finally { active.value = null; await persist(); }
  }

  /** 用户明确选择新的接收方后继续同一条记录。 */
  async function changeRoute(chat: Conversation, route: AiRoute): Promise<void> {
    if (active.value) return;
    delete chat.tokenAdjustment;
    Object.assign(chat, { scope: conversationScope(route), model: route.modelName, providerName: route.providerName });
    await persist();
  }

  /** 只移除选定的本机记录，生成中的对话需先停止。 */
  async function remove(id: string): Promise<void> {
    if (active.value?.conversationId === id) return;
    conversations.value = conversations.value.filter(c => c.id !== id);
    await persist();
  }

  return { conversations, active, ready, error, context, init, setCapabilities, setAutoApprove, changeRoute, send, stop, confirmOperation, remove };
});
