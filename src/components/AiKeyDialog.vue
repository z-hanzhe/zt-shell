<script setup lang="ts">
/** 密钥只在编辑该行时从本地密码库读取，取消弹窗不改动提供商草稿。 */
import { computed, onMounted, ref } from "vue";
import { aiReadKey } from "../api";
import { AI_PROTOCOLS, keyEndpoint, normalizeBaseUrl, type AiProtocol, type ProviderKey } from "../aiProvider";
import { genId } from "../utils";
import AppSelect from "./AppSelect.vue";
import AppDialog from "./AppDialog.vue";
const props = defineProps<{ entry?: ProviderKey; change?: string; baseUrl: string; keys: ProviderKey[] }>();
const emit = defineEmits<{ save: [entry: ProviderKey, change?: string]; close: [] }>();
const draft = ref<ProviderKey>(props.entry ? { ...props.entry } : { id: genId(), name: "", protocol: "chatCompletions", suffix: AI_PROTOCOLS[0].suffix, keyRef: null });
const content = ref("");
let initial = "";
const failedRead = ref(false);
const loading = ref(true);
const error = ref("");
const form = ref<HTMLFormElement>();
const preview = computed(() => { try { return keyEndpoint(normalizeBaseUrl(props.baseUrl), draft.value.suffix); } catch { return ""; } });
onMounted(async () => {
  try { initial = props.change ?? (draft.value.keyRef ? await aiReadKey(draft.value.keyRef) : ""); content.value = initial; }
  catch { failedRead.value = true; }
  finally { loading.value = false; }
});
/** 切换协议时同步标准 URL 后缀，并保留用户填写的自定义路径。 */
function selectProtocol(value: AiProtocol): void {
  if (!draft.value.suffix || AI_PROTOCOLS.some(p => p.suffix === draft.value.suffix)) draft.value.suffix = AI_PROTOCOLS.find(p => p.value === value)!.suffix;
  draft.value.protocol = value;
}

/** 提交元数据和实际修改的密码，未编辑的旧凭据继续使用原引用。 */
function save(): void {
  if (loading.value) return;
  try {
    const name = draft.value.name.trim();
    if (!name || props.keys.some(k => k.id !== draft.value.id && k.name === name)) throw new Error("请填写唯一的 KEY 名称");
    keyEndpoint(props.baseUrl ? normalizeBaseUrl(props.baseUrl) : "https://example.org", draft.value.suffix);
    emit("save", { ...draft.value, name }, content.value !== initial ? content.value : props.change);
  } catch (reason) { error.value = String(reason); }
}
</script>
<template>
  <Teleport to="body"><AppDialog open type="confirm" :title="entry ? '编辑 KEY' : '添加 KEY'" confirm-text="保存" :confirm-disabled="loading" @confirm="form?.requestSubmit()" @cancel="emit('close')">
    <form ref="form" class="dialog-form" @submit.prevent="save">
      <label for="agent-key-name">KEY 名称</label>
      <input id="agent-key-name" v-model="draft.name" class="input" required placeholder="例如：oai-resp" />
      <label id="agent-key-protocol-label" for="agent-key-protocol">协议</label>
      <AppSelect id="agent-key-protocol" labelledby="agent-key-protocol-label" :model-value="draft.protocol" :options="AI_PROTOCOLS" @update:model-value="selectProtocol" />
      <label for="agent-key-suffix">URL 后缀</label>
      <div class="dialog-form-control">
        <input id="agent-key-suffix" v-model="draft.suffix" class="input" spellcheck="false" />
        <small v-if="preview" class="dialog-form-hint">{{ preview }}</small>
      </div>
      <label for="agent-key-secret">KEY 内容</label>
      <div class="dialog-form-control">
        <input id="agent-key-secret" v-model="content" class="input" type="password" autocomplete="new-password" :disabled="loading" placeholder="服务无需鉴权时可留空" />
        <small v-if="failedRead" class="dialog-form-hint">密钥读取失败，可重新填写或保留原值。</small>
      </div>
      <span v-if="error" class="dialog-form-message settings-feedback error" role="alert">{{ error }}</span>
    </form>
  </AppDialog></Teleport>
</template>
