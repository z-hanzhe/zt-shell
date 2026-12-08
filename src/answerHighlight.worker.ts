/** 在后台线程按围栏声明的语言着色，支持高亮库自带的语言及别名。 */
import hljs from "highlight.js";

self.onmessage = (event: MessageEvent<{ id: number; language: string; source: string }>) => {
  const { id, language, source } = event.data;
  let html: string | null = null;
  try {
    if (hljs.getLanguage(language)) html = hljs.highlight(source, { language, ignoreIllegals: true }).value;
  } catch { /* 无法着色时保留可选择和复制的原文。 */ }
  self.postMessage({ id, html });
};
