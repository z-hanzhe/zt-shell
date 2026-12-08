<script setup lang="ts">
/** 独立代码视图，按原文复制，行号和工具栏不参与选择。 */
import { computed, onBeforeUnmount, shallowRef, watch } from "vue";
import { highlightAnswer } from "../answerHighlight";
import "highlight.js/styles/github.css";
import AiCopyButton from "./AiCopyButton.vue";

const props = defineProps<{ source: string; language: string }>();
const color = shallowRef<{ language: string; source: string; html: string }>();
const display = computed(() => props.source.replace(/\n$/, ""));
const numbers = computed(() => display.value.split("\n").map((_, index) => index + 1).join("\n"));
const colored = computed(() => color.value?.language === props.language && display.value.startsWith(color.value.source) ? color.value : undefined);
let mounted = true;
let coloring = false;

/** 着色期间到达的新文本立即显示，下次计算直接使用最新内容。 */
async function recolor(): Promise<void> {
  if (coloring) return;
  coloring = true;
  try {
    while (mounted) {
      const source = display.value;
      const language = props.language;
      const html = await highlightAnswer(source, language.toLowerCase());
      if (!mounted) return;
      color.value = html === null ? undefined : { language, source, html };
      if (source === display.value && language === props.language) return;
    }
  } finally { coloring = false; }
}
watch([display, () => props.language], recolor, { immediate: true });

onBeforeUnmount(() => { mounted = false; });
</script>

<template>
  <section class="answer-code" aria-label="代码块">
    <header><span>{{ language || '纯文本' }}</span><AiCopyButton :text="source" label="复制代码" /></header>
    <div class="code-scroll" tabindex="0" role="region" aria-label="代码滚动区域">
      <div class="code-lines"><pre class="line-numbers" aria-hidden="true">{{ numbers }}</pre><pre class="source"><code v-if="colored"><span v-html="colored.html"></span>{{ display.slice(colored.source.length) }}</code><code v-else>{{ display }}</code></pre></div>
    </div>
  </section>
</template>

<style scoped>
.answer-code { --code-line: 1.65em; min-width: 0; margin: .7em 0; overflow: hidden; border: 1px solid var(--border-light); border-radius: 6px; background: var(--bg-panel); }
.answer-code header { display: flex; align-items: center; justify-content: space-between; gap: 9px; padding: 4px 8px; border-bottom: 1px solid var(--border-light); color: var(--text-secondary); font-size: 11px; line-height: 1.4; user-select: none; }
.answer-code header > span { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.code-scroll { direction: ltr; overflow: auto; overscroll-behavior: contain; max-height: calc(10 * var(--code-line) + 10px); padding: 5px 0; font: 12px/var(--code-line) "Cascadia Mono", Consolas, monospace; }
.code-lines { display: flex; width: max-content; min-width: 100%; text-align: left; }
.code-lines pre, .code-lines code { margin: 0; font: inherit; line-height: inherit; white-space: pre; overflow-wrap: normal; word-break: normal; tab-size: 4; }
.line-numbers { flex: none; padding: 0 7px; text-align: right; border-right: 1px solid var(--border-light); color: var(--text-muted); user-select: none; }
.source { flex: 1; padding: 0 10px; user-select: text; }
</style>
