<script setup lang="ts">
/** 使用与流式更新共用的 Markdown 解析器展示回复。 */
import { computed, h } from "vue";
import { isTauri } from "@tauri-apps/api/core";
import { openExternalUrl } from "../api";
import { renderAnswer } from "../answerMarkdown";
import AiCodeBlock from "./AiCodeBlock.vue";

const props = defineProps<{ text: string }>();
const nodes = computed(() => renderAnswer(props.text, (source, language) => h(AiCodeBlock, { source, language })));
/** 由 Vue 更新原有节点，保持用户正在阅读的代码块滚动位置。 */
const Body = () => nodes.value;
/** 通过系统浏览器打开解析器已验证的外部链接。 */
function openLink(event: MouseEvent): void {
  const anchor = event.target instanceof Element && event.target.closest<HTMLAnchorElement>("a[href]");
  if (!anchor || !isTauri()) return;
  event.preventDefault();
  void openExternalUrl(anchor.href).catch(() => console.warn("打开回答中的链接失败"));
}
</script>
<template><div class="ai-answer" @click="openLink"><Body /></div></template>
<style scoped>
.ai-answer { min-width: 0; font-size: 13px; line-height: 1.75; overflow-wrap: anywhere; }
.ai-answer :deep(p), .ai-answer :deep(ul), .ai-answer :deep(ol), .ai-answer :deep(blockquote) { margin: .55em 0; }
.ai-answer :deep(ul), .ai-answer :deep(ol) { padding-left: 1.7em; }
.ai-answer :deep(blockquote) { border-left: 3px solid var(--border); padding-left: .8em; color: var(--text-secondary); }
.ai-answer :deep(:is(h1,h2,h3,h4,h5,h6)) { margin: .8em 0 .35em; line-height: 1.45; }
.ai-answer :deep(:not(pre) > code) { padding: .1em .3em; background: var(--bg-panel-alt); border-radius: 4px; font: .94em/1.5 "Cascadia Mono", Consolas, monospace; }
.ai-answer :deep(a) { color: var(--accent); text-decoration: underline; }
.ai-answer :deep(.answer-table) { max-width: 100%; overflow-x: auto; margin: .65em 0; }
.ai-answer :deep(table) { border-collapse: collapse; min-width: min(100%, 18em); }
.ai-answer :deep(th), .ai-answer :deep(td) { padding: .35em .65em; border: 1px solid var(--border); text-align: left; vertical-align: top; }
.ai-answer :deep(th) { background: var(--bg-panel-alt); }
.ai-answer :deep(> :first-child) { margin-top: 0; }
.ai-answer :deep(> :last-child) { margin-bottom: 0; }
</style>
