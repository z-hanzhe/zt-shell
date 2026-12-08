<script setup lang="ts">
/** 选择、创建和编辑模型参数预设，供模型编辑弹窗载入。 */
import { computed, ref } from "vue";
import { defaultProfile, normalizeProfile, type ModelPreset } from "../agentConfig";
import { useAiProviders } from "../stores/aiProviders";
import { genId } from "../utils";
import AgentProfileFields from "./AgentProfileFields.vue";
import AppDialog from "./AppDialog.vue";
import Icon from "./Icon.vue";

const props = defineProps<{ presets: ModelPreset[] }>();
const emit = defineEmits<{ close: []; apply: [id: string] }>();
const store = useAiProviders();
const selectedId = ref("");
const deleteTarget = ref<ModelPreset | null>(null);
const editing = ref(false);
const editingExisting = ref(false);
const draft = ref<ModelPreset>(blankPreset());
const form = ref<HTMLFormElement>();
const error = ref("");
const title = computed(() => editing.value ? `${editingExisting.value ? "编辑" : "新建"}预设` : "载入预设");
const confirmText = computed(() => editing.value ? "保存" : "确定");
const confirmDisabled = computed(() => store.busy || (!editing.value && !selectedId.value));

/** 创建一个使用通用模型默认值的预设草稿。 */
function blankPreset(): ModelPreset {
  return { id: genId(), name: "", ...defaultProfile() };
}

/** 打开预设编辑状态并复制已有参数，避免编辑时直接修改列表。 */
function openEditor(entry?: ModelPreset): void {
  draft.value = entry ? { ...entry, thinkingLevels: [...entry.thinkingLevels] } : blankPreset();
  editingExisting.value = !!entry;
  error.value = "";
  editing.value = true;
}

/** 保存预设到 Agent 设置，并保留当前选中项。 */
async function save(): Promise<void> {
  const value = draft.value;
  if (!value || store.busy) return;
  try {
    const name = value.name.trim();
    if (!name) throw new Error("请填写预设名称");
    const preset = { id: value.id, name, ...normalizeProfile(value) };
    if (props.presets.some(item => item.id !== preset.id && item.name === name)) throw new Error("请为预设填写不同的名称");
    const presets = props.presets.some(item => item.id === preset.id)
      ? props.presets.map(item => item.id === preset.id ? preset : item)
      : [...props.presets, preset];
    await store.saveSettings({ ...store.settings, presets });
    selectedId.value = preset.id;
    editing.value = false;
    error.value = "";
  } catch (reason) { error.value = String(reason); }
}

/** 确认后删除弹窗中点名的预设，写盘成功后再更新选中项。 */
async function confirmDelete(): Promise<void> {
  const target = deleteTarget.value;
  if (!target || store.busy) return;
  deleteTarget.value = null;
  error.value = "";
  try {
    const presets = store.settings.presets.filter(preset => preset.id !== target.id);
    await store.saveSettings({ ...store.settings, presets });
    if (selectedId.value === target.id) selectedId.value = "";
  } catch (reason) { error.value = String(reason); }
}

/** 处理弹窗主按钮，在列表状态载入选中预设，在编辑状态提交表单。 */
function confirm(): void {
  if (editing.value) form.value?.requestSubmit();
  else if (selectedId.value) emit("apply", selectedId.value);
}

/** 编辑状态返回列表，列表状态关闭弹窗。 */
function cancel(): void {
  if (editing.value) {
    editing.value = false;
    error.value = "";
  } else emit("close");
}
</script>

<template>
  <Teleport to="body">
    <AppDialog open type="confirm" :title="title" :confirm-text="confirmText" :confirm-disabled="confirmDisabled" @confirm="confirm" @cancel="cancel">
      <form v-if="editing" ref="form" class="preset-form" @submit.prevent="save">
        <fieldset class="dialog-form" :disabled="store.busy">
          <label for="agent-preset-name">预设名称</label>
          <input id="agent-preset-name" v-model="draft.name" class="input" maxlength="80" required placeholder="例如：GPT 通用" />
          <AgentProfileFields :profile="draft" />
        </fieldset>
        <span v-if="error" class="settings-feedback error" role="alert">{{ error }}</span>
      </form>
      <div v-else class="preset-picker">
        <div class="preset-toolbar"><span class="settings-caption">选择后载入上下文大小和思考级别</span><button class="btn" type="button" :disabled="store.busy" @click="openEditor()"><Icon name="plus" :size="13" />新建预设</button></div>
        <div v-if="props.presets.length" class="preset-list" role="listbox" aria-label="模型参数预设">
          <div v-for="preset in props.presets" :key="preset.id" class="preset-row" :class="{ selected: selectedId === preset.id }" role="option" :aria-selected="selectedId === preset.id">
            <button class="preset-select" type="button" @click="selectedId = preset.id"><strong>{{ preset.name }}</strong><span>{{ preset.contextLimit.toLocaleString() }} token · {{ preset.thinkingLevels.join(' / ') || '提供商默认' }}</span></button>
            <button class="btn btn-icon" type="button" title="编辑预设" aria-label="编辑预设" :disabled="store.busy" @click="openEditor(preset)"><Icon name="edit" :size="14" /></button>
            <button class="btn btn-icon" type="button" title="删除预设" aria-label="删除预设" :disabled="store.busy" @click="deleteTarget = preset"><Icon name="trash" :size="14" /></button>
          </div>
        </div>
        <p v-else class="settings-hint">还没有预设，点击右上角新建一条。</p>
        <span v-if="error" class="settings-feedback error" role="alert">{{ error }}</span>
      </div>
    </AppDialog>
    <AppDialog v-if="deleteTarget" open type="confirm" title="删除预设"
      :message="`确定删除模型参数预设「${deleteTarget.name}」？`" confirm-text="删除" confirm-danger focus-cancel
      :confirm-disabled="store.busy" @confirm="confirmDelete" @cancel="deleteTarget = null" />
  </Teleport>
</template>

<style scoped>
.preset-picker, .preset-form { display: grid; gap: 12px; min-width: 0; }
.preset-picker .settings-hint { margin: 0; }
.preset-toolbar { display: flex; align-items: center; justify-content: space-between; gap: 10px; }
.preset-toolbar .settings-caption { min-width: 0; }
.preset-list { display: grid; gap: 6px; max-height: 300px; overflow: auto; padding: 2px; }
.preset-row { display: flex; align-items: stretch; gap: 4px; padding: 4px; border: 1px solid var(--border-light); border-radius: 6px; background: var(--bg-window); }
.preset-row.selected { border-color: var(--accent); background: var(--bg-active); box-shadow: inset 0 0 0 1px var(--accent); }
.preset-select { display: flex; flex: 1; flex-direction: column; align-items: flex-start; min-width: 0; gap: 3px; padding: 6px 7px; border: 0; border-radius: 4px; background: transparent; color: var(--text-secondary); font: inherit; text-align: left; cursor: pointer; }
.preset-select:hover { background: var(--row-hover); }
.preset-select strong, .preset-select span { max-width: 100%; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.preset-select strong { color: var(--text); font-weight: 600; }
.preset-select span { color: var(--text-muted); font-size: 11px; }
.preset-row .btn-icon { align-self: center; }
</style>
