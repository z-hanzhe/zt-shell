<script setup lang="ts">
/** 对话按保存的连接归档，草稿和终端视口按 SSH 标签隔离。 */
import { computed, inject, nextTick, onActivated, reactive, ref, watch } from "vue";
import { conversationScope } from "../ai";
import type { Capability } from "../agentConfig";
import { contextUsage } from "../aiContext";
import { useAiChat } from "../stores/aiChat";
import { useAiProviders } from "../stores/aiProviders";
import { useWorkspacesStore } from "../stores/workspaces";
import { terminalScreenReader } from "../terminalScreen";
import AgentComposer from "./AgentComposer.vue";
import AiAnswer from "./AiAnswer.vue";
import AiCommandApproval from "./AiCommandApproval.vue";
import AiCopyButton from "./AiCopyButton.vue";
import AiHistory from "./AiHistory.vue";
import Icon from "./Icon.vue";

const providers = useAiProviders();
const chat = useAiChat();
const workspaces = useWorkspacesStore();
const readTerminal = inject(terminalScreenReader);
const connectionId = computed(() => chat.context?.connectionId ?? "");
const sessionKey = computed(() => chat.context?.id ?? "");
const scope = computed(() => providers.selected ? conversationScope(providers.selected.route) : "");
const historyOpen = ref(false);
const views = reactive<Record<string, string | null | undefined>>({});
const freshOptions = reactive<Record<string, { capabilities?: Capability[]; autoApprove?: boolean }>>({});
const current = computed(() => {
  if (!chat.context) return;
  const id = views[sessionKey.value];
  if (id === null) return;
  return id ? chat.conversations.find(c => c.id === id) : chat.conversations.find(c => c.scope === scope.value && c.connectionId === connectionId.value);
});
const contextName = computed(() => chat.context?.name || "尚未连接");
const caps = computed(() => current.value?.capabilities ?? freshOptions[sessionKey.value]?.capabilities ?? providers.settings.capabilities);
const autoApprove = computed(() => current.value?.autoApprove ?? freshOptions[sessionKey.value]?.autoApprove ?? providers.settings.autoApprove);
const starter = computed(() => caps.value.includes("readCurrent") ? "帮我看看当前终端的输出" : "怎样判断服务器负载过高？");
const drafts = reactive<Record<string, string>>({});
const draftKey = computed(() => current.value?.id ?? `draft:${sessionKey.value}`);
const draft = computed({ get: () => drafts[draftKey.value] ?? "", set: value => { drafts[draftKey.value] = value; } });
const used = computed(() => contextUsage(current.value, providers.settings.prompt, draft.value, caps.value.length));
const ready = computed(() => chat.ready && providers.ready);
const canSend = computed(() => ready.value && !!chat.context && !!providers.selected && !providers.busy && !chat.active && !!draft.value.trim());
const notice = ref("");
const pane = ref<HTMLElement>();
const log = ref<HTMLElement>();
const pinned = ref(true);

/** 面板首次激活时惰性初始化；再次展开继续显示原有回复。 */
async function initialize(): Promise<void> { await Promise.all([providers.init(), chat.init()]); }
onActivated(async () => {
  const previous = document.activeElement;
  await initialize();
  await nextTick();
  if (document.activeElement !== previous || !pane.value?.getClientRects().length) return;
  (pane.value.querySelector<HTMLElement>("textarea:enabled, .welcome-action") ?? pane.value).focus({ preventScroll: true });
});
watch(sessionKey, () => { historyOpen.value = false; notice.value = ""; }, { flush: "sync" });

/** 清空本标签的编辑区，首条提问真正发送时才保存对话。 */
function newConversation(): void {
  if (!chat.context || chat.active) return;
  delete drafts[draftKey.value];
  views[sessionKey.value] = null;
  draft.value = "";
  freshOptions[sessionKey.value] = { capabilities: [...providers.settings.capabilities], autoApprove: providers.settings.autoApprove };
  historyOpen.value = false;
  notice.value = "";
  void nextTick(() => pane.value?.querySelector("textarea")?.focus());
}

/** 开启任何历史记录时优先还原原模型；连接来源只用于筛选。 */
async function openHistoryItem(id: string): Promise<void> {
  const record = chat.conversations.find(c => c.id === id);
  if (!record || !chat.context) return;
  const choice = providers.choices.find(c => conversationScope(c.route) === record.scope);
  views[sessionKey.value] = id;
  historyOpen.value = false;
  notice.value = "";
  if (choice && choice.value !== providers.selected?.value) await providers.choose(choice.value);
}

/** 已有对话保存授权，空白页只更新本标签的待发送选项。 */
function changeCapabilities(value: Capability[]): void {
  if (!chat.context || chat.active) return;
  if (current.value) void chat.setCapabilities(current.value, value);
  else (freshOptions[sessionKey.value] ??= {}).capabilities = value;
}

/** 更新本对话的审批模式，草稿选择只对首条消息生效。 */
function changeAutoApprove(enabled: boolean): void {
  if (!chat.context || chat.active) return;
  if (current.value) void chat.setAutoApprove(current.value, enabled);
  else (freshOptions[sessionKey.value] ??= {}).autoApprove = enabled;
}

/** 用户向上阅读时保持位置，到达末尾才恢复跟随流式文本。 */
function onScroll(): void {
  const element = log.value;
  if (element) pinned.value = element.scrollHeight - element.scrollTop - element.clientHeight < 32;
}
watch(() => [current.value?.id, historyOpen.value], () => { pinned.value = true; });
watch(() => { const turns = current.value?.turns; const last = turns?.[turns.length - 1]; return [current.value?.id, turns?.length, last?.answer.length, last?.status, last?.notes?.length, chat.active?.approval?.token, historyOpen.value]; },
  () => { if (log.value && pinned.value) log.value.scrollTop = log.value.scrollHeight; }, { flush: "post" });

/** 发送首条消息后把当前草稿切换到实际写入的对话记录。 */
async function send(): Promise<void> {
  const route = providers.selected?.route;
  const question = draft.value.trim();
  if (!route || !canSend.value) return;
  const key = draftKey.value;
  notice.value = "";
  try {
    const task = chat.send(current.value, route, question, { prompt: providers.settings.prompt, thinking: providers.thinking,
      capabilities: caps.value, autoApprove: autoApprove.value, readTerminal });
    if (chat.active) {
      views[sessionKey.value] = chat.active.conversationId;
      delete drafts[key];
      delete freshOptions[sessionKey.value];
      pinned.value = true;
    }
    await task;
  } catch (reason) { drafts[key] = question; notice.value = String(reason); }
}
</script>
<template>
  <section ref="pane" class="chat-pane" tabindex="-1" aria-label="AI Agent">
    <div class="chat-tools"><span class="chat-context" :title="contextName"><Icon :name="historyOpen ? 'history' : 'terminal'" :size="14" />{{ historyOpen ? '本机聊天记录' : contextName }}</span>
      <button aria-label="新建对话" title="新建对话" :disabled="!ready || !chat.context || !providers.selected || !!chat.active" @click="newConversation"><Icon name="plus" :size="15" /></button>
      <button aria-label="聊天记录" title="聊天记录" :disabled="!chat.context" :aria-pressed="historyOpen" @click="historyOpen = !historyOpen"><Icon name="history" :size="15" /></button>
    </div>
    <div v-if="providers.error || chat.error || notice" class="chat-notice" role="alert">{{ notice || providers.error || chat.error }} <button v-if="!ready" @click="initialize">重试</button></div>
    <AiCommandApproval v-if="chat.active?.approval" :key="chat.active.approval.token" :approval="chat.active.approval" :busy="chat.active.confirming" @decide="chat.confirmOperation" />
    <div v-if="!chat.context" class="chat-scroll"><div class="chat-welcome"><div class="chat-emblem"><Icon name="terminal" :size="29" /></div><h2>连接服务器后开始对话</h2><p>在连接管理器中打开连接，再选择已连接的 SSH 标签。</p></div></div>
    <AiHistory v-else-if="historyOpen" :connection-id="connectionId" @open="openHistoryItem" />
    <template v-else>
      <div v-if="current && current.connectionId !== connectionId" class="source-note">记录来源：{{ current.sessionName }} · 当前目标：{{ contextName }}</div>
      <div ref="log" class="chat-scroll" aria-label="对话内容" @scroll="onScroll">
        <div v-if="!current?.turns.length" class="chat-welcome"><div class="chat-emblem"><Icon name="aiChat" :size="29" /></div>
          <h2>{{ providers.selected ? '有什么想了解的？' : '连接你的 AI 助手' }}</h2><p>{{ providers.selected ? '可以直接提问，也可以结合服务器指标分析问题。' : '先添加提供商和模型，即可开始对话。' }}</p>
          <button v-if="!providers.selected" class="btn welcome-action" @click="workspaces.openSettings('ai')">配置提供商<Icon name="chevronRight" :size="12" /></button><button v-else class="starter" @click="draft = starter; pane?.querySelector('textarea')?.focus()"><Icon name="activity" :size="14" />{{ starter }}</button>
        </div>
        <article v-for="(turn, index) in current?.turns" :key="index" class="exchange"><div class="question">{{ turn.question }}</div>
          <div class="answer-label"><Icon name="aiChat" :size="14" /><strong>AI Agent</strong><span>{{ turn.providerName }}/{{ turn.model }}</span></div>
          <div v-for="note in turn.notes" :key="note.step" class="sample-card tool-card">
              <span>{{ note.target }} · {{ note.title }}</span>
              <span class="tool-state" :class="note.status" tabindex="0" role="img" :aria-label="note.detail" :title="note.detail"><Icon :name="note.status === 'success' ? 'check' : note.status === 'pending' ? 'history' : 'close'" :size="15" /></span>
          </div>
          <AiAnswer v-if="turn.answer" :text="turn.answer" />
          <span v-if="turn.status === 'pending' && !turn.answer" class="turn-status" role="status">{{ chat.active?.compressing ? '正在压缩历史上下文…' : chat.active?.approval ? '等待确认运维操作…' : '正在等待回复…' }}</span>
          <p v-if="turn.notice" class="turn-status" :class="{ failed: turn.status === 'failed' }">{{ turn.notice }}</p>
          <div class="turn-actions"><AiCopyButton v-if="turn.status !== 'pending' && turn.answer" :text="turn.answer" label="复制本轮回答" compact /></div>
        </article>
      </div>
      <AgentComposer v-model="draft" :ready="ready" :busy="!!chat.active" :stopping="!!chat.active?.stopping" :sendable="canSend" :capabilities="caps" :used="used" :auto-approve="autoApprove" @capabilities="changeCapabilities" @auto-approve="changeAutoApprove" @send="send" @stop="chat.stop" @setup="workspaces.openSettings('ai')" />
    </template>
  </section>
</template>
<style src="../styles/ai-chat.css" scoped></style>
