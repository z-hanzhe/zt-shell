<script setup lang="ts">
/** 右侧工具宿主，工具只需注册标签和组件，各视图独立保活。 */
import { computed, ref } from "vue";
import AiChatPanel from "./AiChatPanel.vue";
import Icon from "./Icon.vue";

defineProps<{ visible: boolean }>();
const views = [{ id: "ai", label: "AI Agent", icon: "aiChat", component: AiChatPanel }] as const;
const selected = ref(views[0].id);
const current = computed(() => views.find(view => view.id === selected.value) ?? views[0]);

/** 方向键移动工具标签，同时将焦点交给新标签。 */
function moveTab(event: KeyboardEvent, index: number): void {
  const offset = event.key === "ArrowRight" ? 1 : event.key === "ArrowLeft" ? -1 : 0;
  if (!offset) return;
  event.preventDefault();
  const next = views[(index + offset + views.length) % views.length];
  selected.value = next.id;
  document.getElementById(`aux-tab-${next.id}`)?.focus();
}
</script>

<template>
  <header class="aux-header">
    <div class="aux-tabs" role="tablist" aria-label="右侧工具">
      <button v-for="(view, index) in views" :id="`aux-tab-${view.id}`" :key="view.id" role="tab" :tabindex="view.id === selected ? 0 : -1" :aria-selected="view.id === selected" aria-controls="aux-content" @click="selected = view.id" @keydown="moveTab($event, index)"><Icon :name="view.icon" :size="14" />{{ view.label }}</button>
    </div>
  </header>
  <div id="aux-content" class="aux-content" role="tabpanel" :aria-labelledby="`aux-tab-${current.id}`">
    <KeepAlive><component :is="current.component" v-if="visible" :key="current.id" /></KeepAlive>
  </div>
</template>

<style scoped>
.aux-header, .aux-tabs { display: flex; align-items: stretch; }
.aux-header { flex: 0 0 var(--tab-height); justify-content: space-between; padding: 0 6px; border-bottom: 1px solid var(--border); background: var(--bg-panel-alt); }
.aux-header button { display: inline-flex; align-items: center; gap: 6px; border: 0; background: transparent; color: var(--text-secondary); font: inherit; cursor: pointer; }
.aux-tabs button { padding: 0 9px; border-bottom: 2px solid transparent; }
.aux-tabs button[aria-selected="true"] { border-color: var(--accent); color: var(--accent); font-weight: 600; }
.aux-header button:hover { background: var(--row-hover); }
.aux-content { display: flex; flex-direction: column; flex: 1; min-height: 0; }
</style>
