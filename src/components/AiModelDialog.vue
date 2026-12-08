<script setup lang="ts">
/** 编辑模型的路由信息和参数，预设通过独立弹窗载入。 */
import { computed, ref } from "vue";
import { defaultProfile, normalizeProfile, type ModelPreset } from "../agentConfig";
import type { ProviderKey, ProviderModel } from "../aiProvider";
import { genId } from "../utils";
import AgentProfileFields from "./AgentProfileFields.vue";
import AiPresetDialog from "./AiPresetDialog.vue";
import AppDialog from "./AppDialog.vue";
import AppSelect from "./AppSelect.vue";

const props = defineProps<{ model?: ProviderModel; keys?: ProviderKey[]; presets: ModelPreset[] }>();
const emit = defineEmits<{ model: [model: ProviderModel]; close: [] }>();
const entry = props.model;
const draft = ref<ProviderModel>({
  id: entry?.id ?? genId(),
  name: entry?.name ?? "",
  modelId: entry?.modelId ?? "",
  keyId: entry?.keyId ?? props.keys?.[0]?.id ?? "",
  ...(entry ? normalizeProfile(entry) : defaultProfile()),
});
const form = ref<HTMLFormElement>();
const error = ref("");
const presetPickerOpen = ref(false);
const keyOptions = computed(() => (props.keys ?? []).map(key => ({ value: key.id, label: key.name })));

/** 将选中的预设复制到当前模型草稿，不修改预设本身。 */
function applyPreset(id: string): void {
  const preset = props.presets.find(item => item.id === id);
  if (!preset) return;
  Object.assign(draft.value, normalizeProfile(preset));
  presetPickerOpen.value = false;
}

/** 仅将校验成功的模型草稿返回提供商编辑页。 */
function save(): void {
  try {
    const name = draft.value.name.trim();
    const modelId = draft.value.modelId.trim();
    if (!name) throw new Error("请填写显示名称");
    if (!modelId || new TextEncoder().encode(modelId).length > 256 || !props.keys?.some(key => key.id === draft.value.keyId)) {
      throw new Error("请填写模型显示名称和有效的真实 ID，并选择 KEY");
    }
    emit("model", { ...draft.value, name, modelId, thinkingLevels: [...draft.value.thinkingLevels] });
  } catch (reason) { error.value = String(reason); }
}
</script>

<template>
  <Teleport to="body"><AppDialog open type="confirm" :title="`${entry ? '编辑' : '添加'}模型`" confirm-text="保存" @confirm="form?.requestSubmit()" @cancel="emit('close')">
    <form ref="form" class="dialog-form" @submit.prevent="save">
      <label for="agent-model-name">显示名称</label>
      <input id="agent-model-name" v-model="draft.name" class="input" maxlength="80" required placeholder="例如：GPT Sol" />
      <label for="agent-model-id">真实模型 ID</label>
      <input id="agent-model-id" v-model="draft.modelId" class="input" required placeholder="例如：gpt-6.2-sol" spellcheck="false" />
      <label id="agent-model-key-label" for="agent-model-key">使用的 KEY</label>
      <AppSelect id="agent-model-key" labelledby="agent-model-key-label" :model-value="draft.keyId" :options="keyOptions" @update:model-value="draft.keyId = $event" />
      <AgentProfileFields :profile="draft" show-load-preset @load-preset="presetPickerOpen = true" />
      <span v-if="error" role="alert" class="dialog-form-message settings-feedback error">{{ error }}</span>
    </form>
  </AppDialog></Teleport>
  <AiPresetDialog v-if="presetPickerOpen" :presets="presets" @close="presetPickerOpen = false" @apply="applyPreset" />
</template>
