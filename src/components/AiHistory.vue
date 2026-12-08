<script setup lang="ts">
/** 本机对话索引，查看旧记录不会改变它绑定的提供商和服务器。 */
import { computed, ref } from "vue";
import AppDialog from "./AppDialog.vue";
import Icon from "./Icon.vue";
import { useAiChat } from "../stores/aiChat";

const props = defineProps<{ connectionId: string }>();
const all = ref(false);
const emit = defineEmits<{ (event: "open", id: string): void }>();
const chat = useAiChat();
const removing = ref("");
const visible = computed(() => chat.conversations.filter(item => all.value || item.connectionId === props.connectionId));

/** 确认后删除指定记录。 */
function confirmRemoval(): void {
  void chat.remove(removing.value);
  removing.value = "";
}
</script>

<template>
  <section class="history-list" aria-label="本机聊天记录">
    <label class="history-filter"><input v-model="all" type="checkbox" />查看全部会话</label>
    <p v-if="!visible.length" class="settings-hint">{{ all ? '还没有聊天记录。' : '当前连接还没有聊天记录。' }}</p>
    <div v-for="item in visible" :key="item.id" class="history-row">
      <button class="history-item" @click="emit('open', item.id)"><strong>{{ item.turns[0]?.question || '新对话' }}</strong><span>{{ item.providerName }} · {{ item.model }}</span><small>{{ item.sessionName }} · {{ new Date(item.created).toLocaleDateString() }}</small></button>
      <button class="history-delete" title="删除这条记录" aria-label="删除这条记录" :disabled="chat.active?.conversationId === item.id" @click="removing = item.id"><Icon name="trash" :size="14" /></button>
    </div>
    <AppDialog :open="!!removing" type="confirm" title="删除聊天记录" message="从本机删除整条对话？" confirm-text="删除" confirm-danger @confirm="confirmRemoval" @cancel="removing = ''" />
  </section>
</template>

<style scoped>
.history-filter { display: flex; align-items: center; gap: 6px; padding: 6px 4px; color: var(--text-secondary); }
.history-list { overflow: auto; padding: 10px; }
.history-row { display: flex; align-items: center; gap: 6px; padding: 4px 6px; border-bottom: 1px solid var(--border-light); }
.history-row:hover { background: var(--bg-panel); }
.history-item, .history-delete { border: 0; background: transparent; color: var(--text-secondary); font: inherit; cursor: pointer; }
.history-item { flex: 1; display: grid; gap: 5px; min-width: 0; padding: 8px 4px; text-align: left; }
.history-item strong, .history-item span, .history-item small { overflow: hidden; white-space: nowrap; text-overflow: ellipsis; }
.history-item small { color: var(--text-muted); }
.history-delete { padding: 5px; }
.history-delete:disabled { opacity: .4; }
</style>
