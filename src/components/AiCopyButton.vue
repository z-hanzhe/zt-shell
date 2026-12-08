<script setup lang="ts">
/** 代码和整条回复共用原文复制、桌面剪贴板及短暂的操作反馈。 */
import { onBeforeUnmount, ref } from "vue";
import { isTauri } from "@tauri-apps/api/core";
import { writeText } from "@tauri-apps/plugin-clipboard-manager";
import Icon from "./Icon.vue";

const props = defineProps<{ text: string; label: string; compact?: boolean }>();
const feedback = ref("");
let timer: ReturnType<typeof setTimeout> | undefined;
let mounted = true;

/** 直接复制源文本，保留 Markdown 或代码中的换行和缩进。 */
async function copy(): Promise<void> {
  let status = "已复制";
  try {
    if (isTauri()) await writeText(props.text);
    else await navigator.clipboard.writeText(props.text);
  } catch { status = "复制失败"; }
  if (!mounted) return;
  feedback.value = status;
  clearTimeout(timer);
  timer = setTimeout(() => { feedback.value = ""; }, 1800);
}
onBeforeUnmount(() => { mounted = false; clearTimeout(timer); });
</script>
<template>
  <button type="button" class="ai-copy" :title="feedback || label" :aria-label="feedback || label" @click="copy">
    <Icon :name="feedback === '已复制' ? 'check' : feedback ? 'close' : 'copy'" :size="compact ? 14 : 12" />
    <span v-if="!compact" aria-live="polite">{{ feedback || '复制' }}</span>
  </button>
</template>
<style scoped>
.ai-copy { display: inline-flex; align-items: center; justify-content: center; gap: 4px; min-height: 22px; padding: 2px 5px; border: 0; border-radius: 4px; color: var(--text-secondary); background: transparent; font: inherit; cursor: pointer; }
.ai-copy:hover, .ai-copy:focus-visible { color: var(--accent); background: var(--row-hover); }
</style>
