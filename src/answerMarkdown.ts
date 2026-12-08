/** 将 Markdown 解析结果映射为 Vue 节点，模型提供的 HTML 和图片仅展示为文本。 */
import MarkdownIt from "markdown-it";
import type Token from "markdown-it/lib/token.mjs";
import { h, type VNodeChild } from "vue";

const parser = new MarkdownIt({ html: false, breaks: true, linkify: true });
const tags = new Set("p h1 h2 h3 h4 h5 h6 strong em s blockquote ul ol li table thead tbody tr th td a".split(" "));
type CodeRenderer = (source: string, language: string) => VNodeChild;

/** 普通链接交给浏览器或系统打开，文件、脚本以及 WebView 私有协议按文本处理。 */
function linkAttributes(token: Token): { href?: string; target?: string; rel?: string } {
  const href = token.attrGet("href") ?? "";
  try {
    const url = new URL(href);
    if (["http:", "https:"].includes(url.protocol)) return { href: url.href, target: "_blank", rel: "noopener noreferrer" };
  } catch { /* 相对路径没有外部接收方。 */ }
  return {};
}

/** 按解析器提供的嵌套关系生成节点，代码块作为独立组件保留滚动和复制状态。 */
function renderTokens(tokens: Token[], code: CodeRenderer): VNodeChild[] {
  const root: VNodeChild[] = [];
  const stack = [root];
  for (const token of tokens) {
    if (token.hidden) continue;
    const children = stack[stack.length - 1];
    if (token.nesting === -1) { stack.pop(); continue; }
    if (token.nesting === 1) {
      const nested: VNodeChild[] = [];
      const attrs = token.tag === "a" ? linkAttributes(token) : token.tag === "ol" ? { start: token.attrGet("start") } :
        token.tag === "th" || token.tag === "td" ? { style: token.attrGet("style") } : {};
      const tag = tags.has(token.tag) && (token.tag !== "a" || "href" in attrs) ? token.tag : "span";
      const node = h(tag, attrs, nested);
      children.push(tag === "table" ? h("div", { class: "answer-table" }, [node]) : node);
      stack.push(nested);
      continue;
    }
    switch (token.type) {
      case "inline":
        for (const child of renderTokens(token.children ?? [], code)) children.push(child);
        break;
      case "fence": case "code_block": children.push(code(token.content, token.info.trim().split(/\s+/, 1)[0])); break;
      case "code_inline": children.push(h("code", token.content)); break;
      case "hr": children.push(h("hr")); break;
      case "softbreak": case "hardbreak": children.push(h("br")); break;
      default: children.push(token.content);
    }
  }
  return root;
}

/** 每次按完整文本解析，增量到达后可补全尚未闭合的行内标记、表格和围栏。 */
export function renderAnswer(source: string, code: CodeRenderer): VNodeChild[] {
  return renderTokens(parser.parse(source, {}), code);
}
