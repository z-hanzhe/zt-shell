<script setup lang="ts">
/** 提供商草稿保存后一次提交配置与凭据，行编辑弹窗各自支持取消。 */
import { ref } from "vue";
import { AI_PROTOCOLS, normalizeBaseUrl, type AiProvider, type ProviderKey, type ProviderModel } from "../aiProvider";
import { useAiProviders } from "../stores/aiProviders";
import { genId } from "../utils";
import AgentRows from "./AgentRows.vue";
import AiKeyDialog from "./AiKeyDialog.vue";
import AiModelDialog from "./AiModelDialog.vue";
import Icon from "./Icon.vue";

const props = defineProps<{ provider?: AiProvider }>();
const emit = defineEmits<{ saved: []; cancel: [] }>();
const store = useAiProviders();
const form = ref<AiProvider>(props.provider ? JSON.parse(JSON.stringify(props.provider)) : { id: genId(), name: "", baseUrl: "", keys: [], models: [] });
const changes = new Map<string, string>();
const keyEditor = ref<{ entry?: ProviderKey }>();
const modelEditor = ref<{ entry?: ProviderModel }>();
const error = ref("");

/** 离开地址框时规范化完整输入，输入错误保留原文以便修正。 */
function finishBase(): void {
  if (!form.value.baseUrl.trim()) return;
  try { form.value.baseUrl = normalizeBaseUrl(form.value.baseUrl); error.value = ""; }
  catch (reason) { error.value = String(reason); }
}

/** 将 KEY 行保存到草稿；密钥明文独立于配置对象。 */
function updateKey(key: ProviderKey, change?: string): void {
  const index = form.value.keys.findIndex(k => k.id === key.id);
  form.value.keys.splice(index < 0 ? form.value.keys.length : index, index < 0 ? 0 : 1, key);
  if (change !== undefined) changes.set(key.id, change);
  keyEditor.value = undefined;
}

function moveKey(fromId: string, toId: string): void {
  const keys = form.value.keys;
  const from = keys.findIndex(item => item.id === fromId);
  const target = keys.findIndex(item => item.id === toId);
  if (from >= 0 && target >= 0 && from !== target) keys.splice(target, 0, keys.splice(from, 1)[0]);
}

/** 将模型行保存到草稿。 */
function updateModel(model: ProviderModel): void {
  const index = form.value.models.findIndex(m => m.id === model.id);
  form.value.models.splice(index < 0 ? form.value.models.length : index, index < 0 ? 0 : 1, model);
  modelEditor.value = undefined;
}

/** 按模型配置标识重排，保留真实模型和 KEY 的映射。 */
function moveModel(fromId: string, toId: string): void {
  const models = form.value.models;
  const from = models.findIndex(m => m.id === fromId);
  const to = models.findIndex(m => m.id === toId);
  if (from >= 0 && to >= 0) models.splice(to, 0, models.splice(from, 1)[0]);
}

/** 持久化后返回提供商列表，失败时保留编辑内容。 */
async function save(): Promise<void> {
  if (store.busy) return;
  try { await store.save(form.value, changes); emit("saved"); }
  catch (reason) { error.value = String(reason); }
}
</script>
<template>
  <form class="agent-provider-form" @submit.prevent="save">
    <fieldset :disabled="store.busy">
      <section class="settings-card"><h2><Icon name="server" />{{ provider ? '编辑提供商' : '添加提供商' }}</h2>
        <div class="agent-fields agent-card-body"><label class="settings-label">提供商名称<input v-model="form.name" class="input" maxlength="80" required placeholder="例如：我的中转服务" /></label>
          <label class="settings-label">供应商 URL<input v-model="form.baseUrl" class="input" type="url" spellcheck="false" placeholder="https://gateway.example.com" required @blur="finishBase" /><small>接口版本和路径在下方 KEY 中配置。HTTP 会明文传输密钥和对话内容。</small></label></div>
      </section>
      <section class="settings-card"><h2><Icon name="key" :size="17" />API KEY<button class="btn" type="button" @click="keyEditor = {}"><Icon name="plus" :size="13" />添加 KEY</button></h2>
        <AgentRows :items="form.keys" sortable :disabled="store.busy" @move="moveKey"><template #default="{ item }">{{ AI_PROTOCOLS.find(p => p.value === item.protocol)?.label }}</template>
          <template #actions="{ item }"><button class="btn" type="button" @click="keyEditor = { entry: item }">编辑</button>
            <button class="btn btn-icon" type="button" :disabled="form.models.some(m => m.keyId === item.id)" title="已关联模型的 KEY 需先移除关联" aria-label="移除 KEY" @click="form.keys = form.keys.filter(k => k.id !== item.id); changes.delete(item.id)"><Icon name="trash" :size="14" /></button></template></AgentRows>
      </section>
      <section class="settings-card"><h2><Icon name="cpu" :size="17" />模型管理<button class="btn" type="button" :disabled="!form.keys.length" @click="modelEditor = {}"><Icon name="plus" :size="13" />添加模型</button></h2>
        <AgentRows :items="form.models" sortable :disabled="store.busy" @move="moveModel"><template #default="{ item }">{{ item.modelId }} · {{ item.contextLimit.toLocaleString() }} · {{ form.keys.find(key => key.id === item.keyId)?.name }}</template>
          <template #actions="{ item }"><button class="btn" type="button" @click="modelEditor = { entry: item }">编辑</button><button class="btn btn-icon" type="button" title="移除模型" aria-label="移除模型" @click="form.models = form.models.filter(m => m.id !== item.id)"><Icon name="trash" :size="14" /></button></template></AgentRows>
      </section>
    </fieldset>
    <footer class="settings-savebar agent-savebar"><span v-if="error" role="alert" class="settings-feedback error">{{ error }}</span><button class="btn" type="button" :disabled="store.busy" @click="emit('cancel')">取消</button><button class="btn btn-primary" type="submit" :disabled="store.busy">保存提供商</button></footer>
  </form>
  <AiKeyDialog v-if="keyEditor" :entry="keyEditor.entry" :change="changes.get(keyEditor.entry?.id ?? '')" :base-url="form.baseUrl" :keys="form.keys" @close="keyEditor = undefined" @save="updateKey" />
  <AiModelDialog v-if="modelEditor" :model="modelEditor.entry" :keys="form.keys" :presets="store.settings.presets" @close="modelEditor = undefined" @model="updateModel" />
</template>
