<script setup lang="ts">
/** 管理提供商和 Agent 对话的默认配置。 */
import { onMounted, ref, watch } from "vue";
import { CAPABILITIES, DEFAULT_PROMPT, type Capability } from "../agentConfig";
import type { AiProvider } from "../aiProvider";
import { useAiProviders } from "../stores/aiProviders";
import AgentRows from "./AgentRows.vue";
import AiProviderEditor from "./AiProviderEditor.vue";
import AppDialog from "./AppDialog.vue";
import Icon from "./Icon.vue";

const props = defineProps<{ backRequest: number }>();
const emit = defineEmits<{ pageChange: [page: "root" | "provider"] }>();
const store = useAiProviders();
const providerEditor = ref<{ entry?: AiProvider }>();
const removing = ref<AiProvider | null>(null);
const prompt = ref("");
const defaults = ref<Capability[]>([]);
const autoApprove = ref(false);
const feedback = ref("");
const failed = ref(false);

/** 加载后复制可取消的设置草稿。 */
async function init(): Promise<void> {
  await store.init();
  prompt.value = store.settings.prompt;
  defaults.value = [...store.settings.capabilities];
  autoApprove.value = store.settings.autoApprove;
}
onMounted(init);
watch(() => props.backRequest, () => closeProviderEditor());

function showProviderEditor(provider?: AiProvider): void {
  providerEditor.value = { entry: provider };
  feedback.value = "";
  emit("pageChange", "provider");
}
function closeProviderEditor(): void {
  providerEditor.value = undefined;
  emit("pageChange", "root");
}
function providerSaved(): void {
  closeProviderEditor();
  feedback.value = "提供商已保存";
  failed.value = false;
}
/** 反馈持久化结果，失败时保持原列表和表单。 */
async function commit(action: () => Promise<void>, message: string): Promise<boolean> {
  try { await action(); feedback.value = message; failed.value = false; return true; }
  catch (reason) { feedback.value = String(reason); failed.value = true; return false; }
}

/** 确认后删除提供商，本机聊天记录继续保留。 */
async function remove(): Promise<void> {
  const provider = removing.value;
  removing.value = null;
  if (provider) await commit(() => store.remove(provider.id), "提供商已删除");
}
</script>
<template>
  <section class="settings-page agent-settings">
    <div v-if="store.error" class="settings-error" role="alert">{{ store.error }} <button v-if="!store.ready" class="btn" @click="init">重试</button></div>
    <AiProviderEditor v-if="providerEditor" :provider="providerEditor.entry" @saved="providerSaved" @cancel="closeProviderEditor" />
    <template v-else>
      <section class="settings-card"><h2><Icon name="server" />模型提供商<button class="btn" :disabled="!store.ready || store.busy" @click="showProviderEditor()"><Icon name="plus" :size="14" />添加提供商</button></h2>
        <p v-if="!store.providers.length" class="agent-card-body settings-hint">{{ store.ready ? '添加第一个提供商后，就可以在右侧开始聊天。' : '正在读取配置…' }}</p>
        <AgentRows :items="store.providers" sortable :disabled="store.busy" @move="(from, to) => commit(() => store.reorder(from, to), '顺序已保存')"><template #default="{ item }">{{ item.keys.length }} 个 KEY · {{ item.models.length }} 个模型</template>
          <template #actions="{ item }"><button class="btn" :disabled="store.busy" :aria-label="`编辑 ${item.name}`" @click="showProviderEditor(item)">编辑</button><button class="btn btn-icon" :disabled="store.busy" :aria-label="`删除 ${item.name}`" title="删除提供商" @click="removing = item"><Icon name="trash" :size="14" /></button></template></AgentRows>
      </section>
      <section class="settings-card">
        <h2><Icon name="tool" :size="17" />默认能力设置</h2>
        <label v-for="cap in CAPABILITIES" :key="cap.id" class="settings-row agent-permission">
          <span class="settings-label">{{ cap.label }}<small>{{ cap.detail }}</small></span>
          <input v-model="defaults" type="checkbox" :value="cap.id" :disabled="!store.ready || store.busy" />
        </label>
        <label class="settings-row agent-permission">
          <span class="settings-label">执行命令无需审批<small>默认关闭，每条命令都需要确认。开启后，新对话中已启用的命令工具直接执行。</small></span>
          <span class="settings-toggle">
            <input v-model="autoApprove" type="checkbox" role="switch" :disabled="!store.ready || store.busy" />
            <span>{{ autoApprove ? '启用' : '关闭' }}</span>
          </span>
        </label>
      </section>
      <section class="settings-card"><h2><Icon name="edit" :size="17" />内置提示词<button class="btn" @click="prompt = DEFAULT_PROMPT">恢复默认</button></h2><div class="agent-fields agent-card-body"><textarea v-model="prompt" class="input" aria-label="内置提示词" rows="8" maxlength="16000" /></div></section>
      <footer class="settings-savebar agent-savebar"><span role="status" class="settings-feedback" :class="{error: failed}">{{ feedback }}</span><button class="btn btn-primary" :disabled="!store.ready || store.busy" @click="commit(() => store.saveSettings({ ...store.settings, prompt, capabilities: defaults, autoApprove }), 'Agent 设置已保存')">保存 Agent 设置</button></footer>
    </template>
    <AppDialog :open="!!removing" type="confirm" title="删除提供商" :message="`删除「${removing?.name}」及其已保存的 API 密钥？本机聊天记录将保留。`" confirm-text="删除" confirm-danger @confirm="remove" @cancel="removing = null" />
  </section>
</template>
<style src="../styles/agent-settings.css"></style>
