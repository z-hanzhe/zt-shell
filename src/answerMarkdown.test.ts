// @ts-nocheck
import assert from "node:assert/strict";
import test from "node:test";
import { h } from "vue";
import { renderToString } from "vue/server-renderer";
import { renderAnswer } from "./answerMarkdown.ts";

/** 通过真实 Vue 文本转义验证 Markdown 节点树，代码视图使用可断言的占位节点。 */
function html(source) {
  return renderToString(h("article", renderAnswer(source, (code, language) => h("pre", { "data-language": language }, code))));
}

test("回答按 Markdown 展示中文行内样式、嵌套列表和含行内代码的表格", async () => {
  const result = await html("**当前架构**是 `arm64`。\n\n> **观测**\n\n3. 项目\n   - 子项\n\n| 容器名称 | 状态 |\n| :--- | ---: |\n| `demo` | *运行* |\n");
  for (const part of ["<strong>当前架构</strong>", "<code>arm64</code>", "<blockquote>", '<ol start="3">', "<ul>", "<table>", "<th", "<td", "<code>demo</code>", "<em>运行</em>"]) assert.ok(result.includes(part), part);
});

test("流式输入保留未闭合的代码块，结束后复制的代码没有围栏、工具栏及行号", async () => {
  const code = "  <section>内容</section>\n\n";
  for (const suffix of ["", "~~~\n\n正文"]) {
    const blocks = [];
    renderAnswer(`~~~html\n${code}${suffix}`, (text, language) => { blocks.push({ text, language }); return h("pre", text); });
    assert.deepEqual(blocks, [{ text: code, language: "html" }]);
  }
  assert.ok((await html("**粗")).includes("**粗"));
  assert.ok((await html("**粗体**")).includes("<strong>粗体</strong>"));
});

test("模型的 HTML 按文本展示，远端图片和私有协议不会激活", async () => {
  const result = await html('<img src="https://invalid.test/tracker">\n\n![示意图](https://invalid.test/image) [文件](file:///tmp) [帮助](https://example.org)');
  assert.ok(result.includes("&lt;img"));
  assert.ok(!result.includes("<img"));
  assert.ok(!result.includes('href="file:'));
  assert.ok(result.includes('href="https://example.org/"'));
});
