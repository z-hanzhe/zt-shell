<script setup lang="ts" generic="T extends { id: string; name: string }">
/** 提供商、KEY 与模型共用的紧凑列表，指针释放时才提交顺序。 */
import { ref } from "vue";

const props = defineProps<{ items: T[]; sortable?: boolean; disabled?: boolean }>();
const emit = defineEmits<{ move: [from: string, to: string] }>();
const list = ref<HTMLElement>();
const source = ref("");
const target = ref("");

/** 将拖动绑定到当前手柄，避免原生文件拖放抢占指针。 */
function start(event: PointerEvent, id: string): void {
  if (props.disabled || event.button !== 0) return;
  (event.currentTarget as HTMLElement).setPointerCapture(event.pointerId);
  source.value = target.value = id;
}

/** 只允许在当前列表的行之间移动。 */
function move(event: PointerEvent): void {
  if (!source.value) return;
  const row = document.elementFromPoint(event.clientX, event.clientY)?.closest<HTMLElement>("[data-agent-row]");
  if (row && list.value?.contains(row)) target.value = row.dataset.agentRow ?? source.value;
}

/** 松手提交，丢失捕获或指针取消时丢弃未完成拖动。 */
function finish(commit: boolean): void {
  if (commit && !props.disabled && target.value && source.value && target.value !== source.value) emit("move", source.value, target.value);
  source.value = target.value = "";
}

/** 支持键盘逐行移动手柄焦点所在项目。 */
function step(index: number, offset: number): void {
  const next = props.items[index + offset];
  if (next && !props.disabled) emit("move", props.items[index].id, next.id);
}
</script>
<template>
  <div ref="list" class="agent-rows">
    <div v-for="(item, i) in items" :key="item.id" :data-agent-row="item.id" class="agent-row" :class="{ 'drop-target': source !== target && target === item.id }">
      <button v-if="sortable" class="row-grip" type="button" :disabled="disabled" :aria-label="`调整 ${item.name} 顺序`" title="拖动排序，也可使用上下方向键" @pointerdown="start($event, item.id)" @pointermove="move" @pointerup="finish(true)" @pointercancel="finish(false)" @lostpointercapture="finish(false)" @keydown.up.prevent="step(i, -1)" @keydown.down.prevent="step(i, 1)">⠿</button>
      <div class="agent-row-text">
        <strong :title="item.name">{{ item.name }}</strong>
        <span class="agent-row-detail"><slot :item="item" /></span>
      </div>
      <div class="agent-row-actions"><slot name="actions" :item="item" /></div>
    </div>
  </div>
</template>
<style scoped>
.agent-row { display: flex; align-items: center; gap: 9px; padding: 9px var(--settings-card-inset, 14px); border-bottom: 1px solid var(--border-light); }
.agent-row:last-child { border-bottom: 0; }
.agent-row-text { display: flex; flex: 1; align-items: baseline; gap: 8px; min-width: 0; }
.agent-row strong, .agent-row-detail { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.agent-row strong { max-width: 45%; font-size: 13px; font-weight: 500; }
.agent-row-detail { flex: 1; color: var(--text-muted); font-size: 11px; }
.agent-row-actions { display: flex; flex: none; gap: 5px; }
.row-grip { flex: none; touch-action: none; border: 0; background: transparent; color: var(--text-muted); cursor: grab; font: inherit; font-size: 17px; }
.row-grip:active { cursor: grabbing; }
.drop-target { box-shadow: inset 0 2px var(--accent); background: var(--row-hover); }
@container (max-width: 650px) {
  .agent-row-text { display: grid; grid-template-columns: minmax(0, 1fr); gap: 2px; }
  .agent-row strong { max-width: 100%; }
}
</style>
