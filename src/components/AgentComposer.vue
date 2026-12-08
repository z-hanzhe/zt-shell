<script setup lang="ts">
/** 输入区的高度、模型路由及本对话授权控制。 */
import { computed, ref, watch } from "vue";
import { CAPABILITIES, type Capability } from "../agentConfig";
import { useAiProviders } from "../stores/aiProviders";
import AppSelect from "./AppSelect.vue";
import Icon from "./Icon.vue";

const props = defineProps<{ ready: boolean; busy: boolean; stopping: boolean; sendable: boolean; capabilities: Capability[]; used: number; autoApprove: boolean }>();
const draft = defineModel<string>({ required: true });
const emit = defineEmits<{ send: []; stop: []; setup: []; capabilities: [value: Capability[]]; autoApprove: [value: boolean] }>();
const providers = useAiProviders();
const selected = computed(() => providers.selected);
const providerOptions = computed(() => providers.providers.map(p => ({ value: p.id, label: p.name })));
const models = computed(() => providers.choices.filter(c => c.route.providerId === selected.value?.route.providerId).map(c => ({ value: c.value, label: c.route.modelName })));
const levels = computed(() => selected.value?.route.thinkingLevels.map(level => ({ value: level, label: level })) ?? []);
const canOperate = computed(() => props.capabilities.includes("operateCurrent") || props.capabilities.includes("operateOther"));
const menu = ref<HTMLElement>();
const open = ref(false);
const area = ref<HTMLTextAreaElement>();
const height = ref(76);
let drag: { y: number; height: number } | null = null;
const limit = computed(() => selected.value?.route.contextLimit ?? 0);
const percent = computed(() => limit.value ? Math.min(100, Math.round(100 * props.used / limit.value)) : 0);
const usageLabel = computed(() => `上下文估算 ${props.used.toLocaleString()} / ${limit.value.toLocaleString()} token（${percent.value}%）`);

/** 切换提供商后选中它的第一个模型。 */
function chooseProvider(id: string): void {
  const first = providers.choices.find(c => c.route.providerId === id);
  if (first) void providers.choose(first.value);
}

/** 点击单个复选框不关闭菜单，可连续调整本对话的多个授权。 */
function toggle(cap: Capability): void {
  emit("capabilities", props.capabilities.includes(cap) ? props.capabilities.filter(c => c !== cap) : [...props.capabilities, cap]);
}

/** 捕获顶部手柄，以输入框实际可见高度为起点。 */
function startResize(event: PointerEvent): void {
  if (event.button !== 0 || !area.value) return;
  drag = { y: event.clientY, height: area.value.offsetHeight };
  (event.currentTarget as HTMLElement).setPointerCapture(event.pointerId);
}

/** 限制拖动范围，窗口较矮时仍为消息列表留出空间。 */
function resize(value: number): void { height.value = Math.max(52, Math.min(window.innerHeight * .45, value)); }

/** 中文输入法确认候选词时保留回车，Shift+Enter 插入换行。 */
function onKeydown(event: KeyboardEvent): void {
  if (event.key !== "Enter" || event.shiftKey || event.isComposing || event.keyCode === 229) return;
  event.preventDefault();
  if (props.sendable) emit("send");
}
watch(open, (shown, _, cleanup) => {
  if (!shown) return;
  /** 点击或聚焦到菜单外时关闭能力列表。 */
  const outside = (event: Event) => { if (!menu.value?.contains(event.target as Node)) open.value = false; };
  document.addEventListener("pointerdown", outside, true);
  document.addEventListener("focusin", outside, true);
  cleanup(() => { document.removeEventListener("pointerdown", outside, true); document.removeEventListener("focusin", outside, true); });
});
</script>
<template>
  <footer class="composer-area">
    <div class="composer"><div class="composer-resize" role="separator" aria-label="调整输入框高度" aria-orientation="horizontal" tabindex="0" :aria-valuenow="Math.round(height)" @pointerdown="startResize" @pointermove="drag && resize(drag.height + drag.y - $event.clientY)" @lostpointercapture="drag = null" @keydown.up.prevent="resize(height + 12)" @keydown.down.prevent="resize(height - 12)"></div>
      <textarea ref="area" v-model="draft" :style="{ height: `${height}px` }" maxlength="8000" aria-label="聊天输入框" :placeholder="selected ? '输入问题，Shift + Enter 换行' : '配置提供商后开始聊天'" :disabled="!selected || !ready" @keydown="onKeydown" />
      <div class="composer-tools"><template v-if="selected">
        <span id="agent-provider-label" class="sr-only">提供商</span><AppSelect id="agent-provider" labelledby="agent-provider-label" :model-value="selected.route.providerId" :options="providerOptions" :disabled="busy || providers.busy" @update:model-value="chooseProvider" />
        <span id="agent-model-label" class="sr-only">模型</span><AppSelect id="agent-model" labelledby="agent-model-label" :model-value="selected.value" :options="models" :disabled="busy || providers.busy" @update:model-value="providers.choose" />
        <span id="agent-thinking-label" class="sr-only">思考级别</span><AppSelect v-if="providers.thinking" id="agent-thinking" labelledby="agent-thinking-label" :model-value="providers.thinking" :options="levels" :disabled="busy || providers.busy" @update:model-value="providers.chooseThinking" />
        <AppSelect v-else id="agent-thinking" labelledby="agent-thinking-label" model-value="default" :options="[{ value: 'default', label: '默认' }]" disabled />
      </template><button v-else class="setup-link" @click="emit('setup')">选择模型</button>
        <button v-if="busy" class="send" title="停止生成" aria-label="停止生成" :disabled="stopping" @click="emit('stop')"><Icon name="stop" :size="14" /></button>
        <button v-else class="send" title="发送消息" aria-label="发送消息" :disabled="!sendable" @click="emit('send')"><Icon name="arrowUp" :size="16" /></button>
      </div>
    </div>
    <div class="agent-footer-row">
      <div class="footer-controls">
        <div ref="menu" class="cap-picker" @keydown.esc.stop="open = false">
          <button class="cap-trigger" type="button" :aria-expanded="open" :disabled="!ready || !selected || busy" @click="open = !open">能力 · {{ capabilities.length }}<Icon name="chevronRight" :size="12" /></button>
          <div v-if="open" class="cap-menu" role="group" aria-label="本对话能力"><label v-for="cap in CAPABILITIES" :key="cap.id" class="cap-option" tabindex="0" :title="cap.detail" @click.prevent="toggle(cap.id)" @keydown.enter.prevent="toggle(cap.id)" @keydown.space.prevent="toggle(cap.id)"><input type="checkbox" :checked="capabilities.includes(cap.id)" tabindex="-1" aria-hidden="true" />{{ cap.label }}</label></div>
        </div>
        <label v-if="canOperate" class="auto-approve" title="关闭时每条命令都需要确认；开启后，本对话中已启用的命令工具直接执行。">
          <input type="checkbox" :checked="autoApprove" :disabled="!ready || !selected || busy" @change="emit('autoApprove', ($event.target as HTMLInputElement).checked)" />执行命令无需审批
        </label>
      </div>
      <div v-if="limit" class="context-capsule" role="progressbar" :aria-label="usageLabel" :aria-valuetext="usageLabel" :aria-valuenow="percent" aria-valuemin="0" aria-valuemax="100" :title="usageLabel"><i><b :style="{ width: `${percent}%` }" /></i><span>{{ percent }}%</span></div>
    </div>
  </footer>
</template>
<style src="../styles/agent-composer.css" scoped></style>
